//! Deterministic fixture synthesis and review-diff helper for the baseline bench.

use openagent_protocol::{
    ChatMessage, MessageId, MessageRole, Session, SessionId, ToolCallCategory, ToolCallRecord,
    ToolStatus,
};
use openagent_runtime::{
    PersistedData,
    review::{ApplyReport, ChangeOrigin, FileChange, UnifiedDiffFile, parse_git_diff, sha256_hex},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;

const MESSAGE_COUNT: usize = 1_000; // messages in the transcript fixtures
const STORE_SESSIONS: usize = 20; // sessions written by the store case
const STORE_MESSAGES_PER_SESSION: usize = 25; // messages per session in the store case
const DIFF_FILE_LINES: usize = 400; // lines in the diff-hunk fixture file
const DIFF_HUNKS: usize = 12; // hunks in the diff-hunk fixture patch

/// Fixed words used to synthesize deterministic prose.
const WORDS: &str = "cache policy runner store hunk token stream lease sandbox diff \
                     transcript provider tool session workspace summary";

/// Deterministic 64-bit linear congruential generator (fixed seed, no OS entropy).
struct Lcg {
    state: u64,
}

impl Lcg {
    /// Advances the generator and returns the next value.
    fn next_u64(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.state
    }

    /// Returns an index in `0..len`, or `0` when `len` is zero.
    fn pick(&mut self, len: usize) -> usize {
        if len == 0 {
            return 0;
        }
        usize::try_from(self.next_u64() % (len as u64)).unwrap_or(0)
    }
}

/// Every deterministic fixture the cases share, built once before timing starts.
pub(crate) struct Fixtures {
    pub(crate) transcript_json: String,
    pub(crate) transcript_value: Vec<Value>,
    pub(crate) chat_messages: Vec<ChatMessage>,
    pub(crate) chat_messages_json: String,
    pub(crate) sse_stream: String,
    pub(crate) persisted: PersistedData,
    pub(crate) diff_original: String,
    pub(crate) diff_patch: String,
    pub(crate) diff_base_hash: String,
    pub(crate) diff_observed_hash: String,
    pub(crate) session_id: SessionId,
}

pub(crate) fn build_fixtures() -> Result<Fixtures, String> {
    let mut lcg = Lcg {
        state: 0x5EED_0BAD_C0FF_EE01,
    };
    let session_id = SessionId::new("bench-session-0001");
    let transcript_value = build_transcript(&mut lcg);
    let chat_messages = build_chat_messages(&mut lcg, &session_id);
    let persisted = build_persisted(&chat_messages)?;
    let (diff_original, diff_expected, diff_patch) = build_diff_fixture();
    let diff_base_hash = sha256_hex(diff_original.as_bytes());
    let diff_observed_hash = sha256_hex(diff_expected.as_bytes());

    let report = apply_review_diff(
        &diff_original,
        &diff_patch,
        &diff_base_hash,
        &diff_observed_hash,
    )?;
    if !report.complete || report.applied_hunks.len() != DIFF_HUNKS || !report.conflicts.is_empty()
    {
        return Err(format!(
            "diff fixture self-check failed: complete={}, applied={}, conflicts={}",
            report.complete,
            report.applied_hunks.len(),
            report.conflicts.len()
        ));
    }
    let applied = report
        .bytes
        .as_deref()
        .ok_or_else(|| "diff fixture self-check produced no bytes".to_owned())?;
    if applied != diff_expected.as_bytes() {
        return Err("diff fixture self-check output differed from expected bytes".to_owned());
    }
    let applied_text = std::str::from_utf8(applied)
        .map_err(|err| format!("diff fixture output was not UTF-8: {err}"))?;
    let expected_lines = DIFF_FILE_LINES - DIFF_HUNKS + DIFF_HUNKS * 2;
    if applied_text.lines().count() != expected_lines {
        return Err(format!(
            "diff fixture self-check failed: {} lines, expected {expected_lines}",
            applied_text.lines().count()
        ));
    }

    let transcript_json = serde_json::to_string(&Value::Array(transcript_value.clone()))
        .map_err(|err| format!("serialize transcript fixture failed: {err}"))?;
    let chat_messages_json = serde_json::to_string(&chat_messages)
        .map_err(|err| format!("serialize chat fixture failed: {err}"))?;

    Ok(Fixtures {
        transcript_json,
        transcript_value,
        chat_messages,
        chat_messages_json,
        sse_stream: build_sse_stream(),
        persisted,
        diff_original,
        diff_patch,
        diff_base_hash,
        diff_observed_hash,
        session_id,
    })
}

/// Returns the `index`-th fixture word (wrapping past the list).
fn word_at(index: usize) -> &'static str {
    WORDS.split_whitespace().nth(index).unwrap_or("token")
}

/// Generates a deterministic sentence of `words` words.
fn sentence(lcg: &mut Lcg, words: usize) -> String {
    let word_count = WORDS.split_whitespace().count();
    let mut out = String::with_capacity(words * 8);
    for index in 0..words {
        let word = word_at(lcg.pick(word_count));
        if index == 0 {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                out.push(first.to_ascii_uppercase());
                out.push_str(chars.as_str());
            }
        } else {
            out.push(' ');
            out.push_str(word);
        }
    }
    out.push('.');
    out
}

fn system_prompt() -> String {
    let paragraph = "You are a deterministic benchmark fixture. Preserve tool-call pairs, keep \
                     trusted instructions separate from the transcript, and never invent latency \
                     targets. ";
    let mut prompt = String::with_capacity(paragraph.len() * 15);
    for _ in 0..15 {
        prompt.push_str(paragraph);
    }
    prompt
}

/// Builds the provider-native transcript: 1 system message, 199 five-message cycles,
/// and a 4-message tail, for exactly [`MESSAGE_COUNT`] messages.
fn build_transcript(lcg: &mut Lcg) -> Vec<Value> {
    let mut messages = Vec::with_capacity(MESSAGE_COUNT);
    messages.push(json!({"role": "system", "content": system_prompt()}));

    for call_index in 0..199_u64 {
        push_text(&mut messages, "user", lcg, 24);
        push_text(&mut messages, "assistant", lcg, 40);
        push_text(&mut messages, "user", lcg, 24);
        push_tool_call(&mut messages, call_index);
        messages.push(json!({
            "role": "tool",
            "tool_call_id": format!("call-{call_index:04}"),
            "content": format!("exit 0: {} checks passed", 10 + (call_index % 7)),
        }));
    }

    push_text(&mut messages, "user", lcg, 24);
    push_text(&mut messages, "assistant", lcg, 40);
    push_text(&mut messages, "user", lcg, 24);
    push_text(&mut messages, "assistant", lcg, 40);
    // 1 system + 199 cycles x 5 + 4 tail messages = MESSAGE_COUNT.
    messages
}

fn push_text(messages: &mut Vec<Value>, role: &str, lcg: &mut Lcg, words: usize) {
    messages.push(json!({"role": role, "content": sentence(lcg, words)}));
}

fn push_tool_call(messages: &mut Vec<Value>, call_index: u64) {
    let arguments = json!({"command": "cargo test -p openagent-runtime --bench baseline"});
    let arguments = serde_json::to_string(&arguments).unwrap_or_else(|_| "{}".to_owned());
    messages.push(json!({
        "role": "assistant",
        "content": Value::Null,
        "tool_calls": [{
            "id": format!("call-{call_index:04}"),
            "type": "function",
            "function": {
                "name": "bash",
                "arguments": arguments,
            },
        }],
    }));
}

/// Builds the typed store fixture with the same message count.
fn build_chat_messages(lcg: &mut Lcg, session_id: &SessionId) -> Vec<ChatMessage> {
    let mut messages = Vec::with_capacity(MESSAGE_COUNT);
    for index in 0..MESSAGE_COUNT {
        let role = if index == 0 {
            MessageRole::System
        } else if index % 2 == 0 {
            MessageRole::Assistant
        } else {
            MessageRole::User
        };
        let content = if index == 0 {
            system_prompt()
        } else if role == MessageRole::Assistant {
            sentence(lcg, 40)
        } else {
            sentence(lcg, 24)
        };
        let tool_calls = if role == MessageRole::Assistant && index % 10 == 0 {
            vec![ToolCallRecord {
                id: openagent_protocol::ToolCallId::new(format!("call-{index:04}")),
                name: "bash".to_owned(),
                category: ToolCallCategory::Verification,
                args: BTreeMap::from([(
                    "command".to_owned(),
                    json!("cargo test -p openagent-runtime"),
                )]),
                status: ToolStatus::Completed,
                result: Some(sentence(lcg, 8)),
                error: None,
                duration_ms: Some(12),
                exit_code: Some(0),
                diff: None,
                additions: 0,
                deletions: 0,
                server_name: None,
                retry_count: 0,
            }]
        } else {
            Vec::new()
        };
        messages.push(ChatMessage {
            id: MessageId::new(format!("bench-msg-{index:04}")),
            session_id: session_id.clone(),
            role,
            content,
            reasoning: None,
            tool_calls,
            plan: Vec::new(),
            created_at: index as u64 * 1_000,
            model: Some("bench-model".to_owned()),
            error: None,
            is_streaming: false,
        });
    }
    messages
}

fn build_persisted(chat: &[ChatMessage]) -> Result<PersistedData, String> {
    let mut data = PersistedData::default();
    for index in 0..STORE_SESSIONS {
        let id = format!("bench-session-{index:04}");
        let session: Session = serde_json::from_value(json!({
            "id": id,
            "title": format!("Bench session {index}"),
            "model": "bench-model",
            "totalTokens": 4_096,
        }))
        .map_err(|err| format!("session fixture failed: {err}"))?;
        data.sessions.push(session);

        let mut messages = chat[..STORE_MESSAGES_PER_SESSION].to_vec();
        for (message_index, message) in messages.iter_mut().enumerate() {
            message.id = MessageId::new(format!("{id}-msg-{message_index:04}"));
            message.session_id = SessionId::new(id.clone());
        }
        data.messages.insert(id, messages);
    }
    data.allow_rules = vec!["bash:cargo*".to_owned(), "bash:git status".to_owned()];
    Ok(data)
}

/// Static SSE tail chunks: tool-call start, tool-call arguments, finish, and usage.
const SSE_TAIL_CHUNKS: [&str; 4] = [
    r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_bench_0001","type":"function","function":{"name":"bash","arguments":"{\"command\":\""}}]},"finish_reason":null}]}"#,
    r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"cargo test\"}"}}]},"finish_reason":null}]}"#,
    r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
    r#"{"choices":[],"usage":{"prompt_tokens":1234,"completion_tokens":567,"prompt_tokens_details":{"cached_tokens":890}}}"#,
];

fn build_sse_stream() -> String {
    let mut stream = String::with_capacity(160 * 600);
    stream.push_str(": keep-alive\n\n");
    for index in 0..600 {
        if index % 50 == 0 {
            stream.push_str(": keep-alive\n\n");
        }
        let chunk = json!({
            "id": "chatcmpl-bench",
            "object": "chat.completion.chunk",
            "model": "bench-model",
            "choices": [{
                "index": 0,
                "delta": {"content": format!("token_{index} ")},
                "finish_reason": Value::Null,
            }],
        });
        let _ = writeln!(stream, "data: {chunk}\n");
    }
    for chunk in SSE_TAIL_CHUNKS {
        let _ = writeln!(stream, "data: {chunk}\n");
    }
    stream.push_str("data: [DONE]\n\n");
    stream
}

/// Builds a 400-line source file, its expected post-patch content, and a 12-hunk unified diff.
fn build_diff_fixture() -> (String, String, String) {
    let mut original = String::with_capacity(DIFF_FILE_LINES * 32);
    let mut expected = String::with_capacity((DIFF_FILE_LINES + DIFF_HUNKS) * 32);
    for index in 0..DIFF_FILE_LINES {
        let _ = writeln!(original, "let value_{index} = compute({index});");
        let is_replaced = index >= 12 && (index - 12) % 30 == 0 && (index - 12) / 30 < DIFF_HUNKS;
        if is_replaced {
            let _ = writeln!(expected, "let value_{index} = compute_v2({index});");
            let _ = writeln!(expected, "let checksum_{index} = checksum({index});");
        } else {
            let _ = writeln!(expected, "let value_{index} = compute({index});");
        }
    }

    let mut patch = String::from("--- a/bench.rs\n+++ b/bench.rs\n");
    let mut shift = 0_usize;
    for hunk in 0..DIFF_HUNKS {
        let start = 10 + hunk * 30;
        let old_len = 7_usize;
        let new_len = 8_usize;
        let new_start = start + shift;
        let _ = writeln!(patch, "@@ -{start},{old_len} +{new_start},{new_len} @@");
        for offset in 0..3 {
            let _ = writeln!(
                patch,
                " let value_{} = compute({});",
                start - 1 + offset,
                start - 1 + offset
            );
        }
        let removed = start + 2;
        let _ = writeln!(patch, "-let value_{removed} = compute({removed});");
        let _ = writeln!(patch, "+let value_{removed} = compute_v2({removed});");
        let _ = writeln!(patch, "+let checksum_{removed} = checksum({removed});");
        for offset in 4..7 {
            let _ = writeln!(
                patch,
                " let value_{} = compute({});",
                start - 1 + offset,
                start - 1 + offset
            );
        }
        shift += new_len - old_len;
    }
    (original, expected, patch)
}

/// Parses a single-file unified diff via [`openagent_runtime::review`] and applies its hunks
/// against `original` with precomputed base and observed SHA-256 guards.
pub(crate) fn apply_review_diff(
    original: &str,
    patch: &str,
    base_hash: &str,
    observed_hash: &str,
) -> Result<ApplyReport, String> {
    let mut files: Vec<UnifiedDiffFile> = parse_git_diff(patch.as_bytes())
        .map_err(|err| format!("parse unified diff failed: {err}"))?;
    if files.len() != 1 {
        return Err(format!(
            "expected a single-file diff, found {} files",
            files.len()
        ));
    }
    let file = files
        .pop()
        .ok_or_else(|| "unified diff contained no file entries".to_owned())?;
    let change = FileChange {
        path: file.path,
        kind: file.kind,
        base_hash: Some(base_hash.to_owned()),
        observed_hash: Some(observed_hash.to_owned()),
        origin: ChangeOrigin::AgentTool {
            run_id: "bench-run".to_owned(),
            tool_call_id: "bench-call".to_owned(),
        },
        hunks: file.hunks,
    };
    change
        .apply_hunks(Some(original.as_bytes()))
        .map_err(|err| format!("apply hunks failed: {err}"))
}
