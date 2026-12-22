//! Deterministic benchmark baselines for the Phase 0.4 harness.
//!
//! Run with `cargo bench -p openagent-runtime --bench baseline`. The harness
//! prints one JSON document with per-case sample statistics so CI can compare a
//! run against the recorded baseline without inventing latency targets.
//!
//! Fixtures come from fixed constants and a fixed-seed LCG (no wall clock, OS
//! randomness, network, or host state). Timing uses `std::time::Instant` only;
//! no benchmark crates. Output goes to `<workspace>/target/bench/baseline.json`
//! (override with `OPENAGENT_BENCH_OUT`) and is echoed once to stdout.

#![allow(clippy::cast_precision_loss)] // millisecond statistics are reported as f64

use openagent_protocol::{
    ChatMessage, MessageId, MessageRole, Session, SessionId, ToolCallCategory, ToolCallRecord,
    ToolStatus,
};
use openagent_runtime::{
    LocalStore, PersistedData, compact_messages, compact_transcript, estimate_tokens,
    parse_openai_sse_data, validate_transcript,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SAMPLES: usize = 21; // timed samples per case
const WARMUP: usize = 2; // untimed repetitions before sampling
const SAMPLE_TARGET: Duration = Duration::from_millis(5); // iterations calibrated to this
const MAX_ITERATIONS: u64 = 20_000; // cap so a sub-microsecond case cannot spin forever
const MESSAGE_COUNT: usize = 1_000; // messages in the transcript fixtures
const KEEP_RECENT: usize = 200; // recent messages preserved by compaction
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
    /// Creates a generator from a fixed seed.
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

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

/// One benchmark case with sample statistics, all times in milliseconds per iteration.
struct CaseResult {
    name: &'static str,
    fixture: &'static str,
    iterations: u64,
    samples_ms: Vec<f64>,
    median_ms: f64,
    mean_ms: f64,
    min_ms: f64,
    max_ms: f64,
    stddev_ms: f64,
}

/// Every deterministic fixture the cases share, built once before timing starts.
struct Fixtures {
    transcript_json: String,
    transcript_value: Vec<Value>,
    chat_messages: Vec<ChatMessage>,
    chat_messages_json: String,
    sse_stream: String,
    persisted: PersistedData,
    diff_original: String,
    diff_patch: String,
    session_id: SessionId,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("bench baseline failed: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let fixtures = build_fixtures()?;
    let cases = [
        transcript_case(&fixtures)?,
        token_case(&fixtures)?,
        compaction_case(&fixtures)?,
        sse_case(&fixtures)?,
        store_case(&fixtures)?,
        diff_case(&fixtures)?,
    ];
    let document = render_json(&cases)?;
    let out_path = output_path();
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
    }
    std::fs::write(&out_path, format!("{document}\n"))
        .map_err(|err| format!("write {} failed: {err}", out_path.display()))?;
    println!("{document}");
    eprintln!("baseline written to {}", out_path.display());
    Ok(())
}

/// Resolves the output path: `OPENAGENT_BENCH_OUT` when set, else the workspace
/// `target/bench/baseline.json` (independent of the process working directory).
fn output_path() -> PathBuf {
    if let Ok(custom) = std::env::var("OPENAGENT_BENCH_OUT") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.pop();
    path.pop();
    path.push("target");
    path.push("bench");
    path.push("baseline.json");
    path
}

/// Runs one case: calibrate iterations, warm up, collect `SAMPLES` timed samples.
fn measure(
    name: &'static str,
    fixture: &'static str,
    mut op: impl FnMut() -> Result<u64, String>,
) -> Result<CaseResult, String> {
    let iterations = calibrate_iterations(&mut op)?;
    for _ in 0..WARMUP {
        black_box(op()?);
    }

    let mut samples_ms = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let mut checksum = 0_u64;
        let start = Instant::now();
        for _ in 0..iterations {
            checksum = checksum.wrapping_add(op()?);
        }
        let elapsed = start.elapsed();
        black_box(checksum);
        samples_ms.push(elapsed.as_secs_f64() * 1000.0 / iterations as f64);
    }

    let median_ms = median(&samples_ms);
    let mean_ms = mean(&samples_ms);
    Ok(CaseResult {
        name,
        fixture,
        iterations,
        min_ms: min(&samples_ms),
        max_ms: max(&samples_ms),
        stddev_ms: stddev(&samples_ms, mean_ms),
        samples_ms,
        median_ms,
        mean_ms,
    })
}

/// Chooses an iteration count that lands a sample near [`SAMPLE_TARGET`].
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn calibrate_iterations(op: &mut impl FnMut() -> Result<u64, String>) -> Result<u64, String> {
    let mut probe_iterations = 1_u64;
    let mut probe_elapsed = {
        let start = Instant::now();
        black_box(op()?);
        start.elapsed()
    };
    if probe_elapsed < Duration::from_micros(500) {
        probe_iterations = 10;
        let start = Instant::now();
        for _ in 0..probe_iterations {
            black_box(op()?);
        }
        probe_elapsed = start.elapsed();
    }

    let per_iteration = probe_elapsed.as_secs_f64() / probe_iterations as f64;
    if !per_iteration.is_finite() || per_iteration <= 0.0 {
        return Ok(1);
    }
    let wanted = (SAMPLE_TARGET.as_secs_f64() / per_iteration).ceil();
    let bounded = wanted.clamp(1.0, MAX_ITERATIONS as f64);
    Ok(bounded as u64)
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

fn min(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::INFINITY, f64::min)
}

fn max(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}
/// Sample standard deviation (`n - 1` denominator); zero for fewer than two samples.
fn stddev(values: &[f64], average: f64) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let sum: f64 = values.iter().map(|value| (value - average).powi(2)).sum();
    (sum / (values.len() - 1) as f64).sqrt()
}

fn round_ms(value: f64) -> f64 {
    if value.is_finite() {
        (value * 1_000_000.0).round() / 1_000_000.0
    } else {
        0.0
    }
}

fn render_json(cases: &[CaseResult]) -> Result<String, String> {
    let case_values: Vec<Value> = cases.iter().map(case_json).collect();
    let document = json!({
        "schema": 1,
        "note": "Timings are machine-dependent and this bench asserts no absolute latency \
                 threshold. Each case reports per-iteration milliseconds over 21 timed samples \
                 after 2 warm-up passes; iterations are auto-calibrated to a ~5 ms sample target. \
                 Compare runs with scripts/bench/gate.mjs, which flags a case for review only when \
                 the current median exceeds the recorded baseline median by more than k combined \
                 standard deviations (k = 3). diff_hunk_apply currently measures a bench-local \
                 reference hunk applier because no public hunk-apply API exists in the workspace \
                 yet (Phase 7 deliverable); see docs/development/benchmarks.md.",
        "machine": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "logical_cpus": std::thread::available_parallelism()
                .map_or(0, std::num::NonZeroUsize::get),
            "profile": "cargo bench (release profile, no debug assertions)",
        },
        "cases": case_values,
    });
    serde_json::to_string_pretty(&document).map_err(|err| format!("serialize baseline: {err}"))
}

fn case_json(case: &CaseResult) -> Value {
    json!({
        "name": case.name,
        "fixture": case.fixture,
        "iterations": case.iterations,
        "warmup_iterations": WARMUP,
        "samples": case.samples_ms.len(),
        "samples_ms": case.samples_ms.iter().copied().map(round_ms).collect::<Vec<f64>>(),
        "median_ms": round_ms(case.median_ms),
        "mean_ms": round_ms(case.mean_ms),
        "min_ms": round_ms(case.min_ms),
        "max_ms": round_ms(case.max_ms),
        "stddev_ms": round_ms(case.stddev_ms),
    })
}

fn transcript_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
    measure(
        "transcript_parse_validate",
        "1,000-message conversation parsed twice (provider-native transcript JSON for \
         validate_transcript, typed ChatMessage JSON for the store path)",
        || {
            let value: Value = serde_json::from_str(&fixtures.transcript_json)
                .map_err(|err| format!("transcript JSON parse failed: {err}"))?;
            validate_transcript(&value, None)?;
            let typed: Vec<ChatMessage> = serde_json::from_str(&fixtures.chat_messages_json)
                .map_err(|err| format!("chat message JSON parse failed: {err}"))?;
            let native = value.as_array().map_or(0, Vec::len);
            Ok((native as u64).wrapping_add(typed.len() as u64))
        },
    )
}

fn token_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
    measure(
        "token_estimate",
        "estimate_tokens over every content body of the 1,000-message typed fixture",
        || {
            let mut total = 0_u64;
            for message in &fixtures.chat_messages {
                total = total.wrapping_add(estimate_tokens(&message.content));
            }
            Ok(total)
        },
    )
}

fn compaction_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
    measure(
        "compaction_summary",
        "compact_transcript (provider-native) plus compact_messages (typed) over the same \
         1,000-message fixture, keeping the most recent 200 messages",
        || {
            let (compacted, removed) = compact_transcript(&fixtures.transcript_value, KEEP_RECENT)?;
            let (typed_compacted, typed_removed) =
                compact_messages(&fixtures.session_id, &fixtures.chat_messages, KEEP_RECENT);
            Ok((compacted.len() as u64)
                .wrapping_add(removed as u64)
                .wrapping_add(typed_compacted.len() as u64)
                .wrapping_add(typed_removed as u64))
        },
    )
}

fn sse_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
    measure(
        "sse_parse",
        "OpenAI-compatible SSE fixture: 600 content deltas, 2 tool-call deltas, a finish chunk, \
         a usage chunk, keep-alive comments and [DONE]",
        || {
            let mut text_len = 0_u64;
            let mut parsed = 0_u64;
            for line in fixtures.sse_stream.lines() {
                if let Some(chunk) = parse_openai_sse_data(line) {
                    parsed = parsed.wrapping_add(1);
                    if let Some(text) = chunk["choices"][0]["delta"]["content"].as_str() {
                        text_len = text_len.wrapping_add(text.len() as u64);
                    }
                }
            }
            Ok(text_len.wrapping_add(parsed))
        },
    )
}

fn store_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
    let dir = TempDir::create()?;
    let result = measure(
        "store_transaction",
        "LocalStore open + replace + atomic save + reopen over 20 sessions x 25 messages \
         (500 messages) in an OS temp directory",
        || {
            let mut store = LocalStore::open(dir.path.clone());
            *store.data_mut() = fixtures.persisted.clone();
            store.save()?;
            let reloaded = LocalStore::open(dir.path.clone());
            let sessions = reloaded.data().sessions.len() as u64;
            let messages: usize = reloaded.data().messages.values().map(Vec::len).sum();
            Ok(sessions.wrapping_add(messages as u64))
        },
    );
    drop(dir);
    result
}

fn diff_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
    measure(
        "diff_hunk_apply",
        "unified diff parse + hunk apply over a 400-line file with 12 hunks \
         (bench-local reference implementation; no production hunk-apply API exists yet)",
        || {
            let applied = apply_hunks(&fixtures.diff_original, &fixtures.diff_patch)?;
            Ok(applied.len() as u64)
        },
    )
}

/// Removes a scratch directory on drop, including error paths.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn create() -> Result<Self, String> {
        let path =
            std::env::temp_dir().join(format!("openagent-bench-store-{}", std::process::id()));
        if path.exists() {
            std::fs::remove_dir_all(&path)
                .map_err(|err| format!("clear {} failed: {err}", path.display()))?;
        }
        std::fs::create_dir_all(&path)
            .map_err(|err| format!("create {} failed: {err}", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn build_fixtures() -> Result<Fixtures, String> {
    let mut lcg = Lcg::new(0x5EED_0BAD_C0FF_EE01);
    let session_id = SessionId::new("bench-session-0001");
    let transcript_value = build_transcript(&mut lcg);
    let chat_messages = build_chat_messages(&mut lcg, &session_id);
    let persisted = build_persisted(&chat_messages)?;
    let (diff_original, diff_patch) = build_diff_fixture();

    let applied = apply_hunks(&diff_original, &diff_patch)?;
    let expected_lines = DIFF_FILE_LINES - DIFF_HUNKS + DIFF_HUNKS * 2;
    if applied.lines().count() != expected_lines {
        return Err(format!(
            "diff fixture self-check failed: {} lines, expected {expected_lines}",
            applied.lines().count()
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

    let mut call_index = 0_u64;
    for _ in 0..199 {
        push_text(&mut messages, "user", lcg, 24);
        push_text(&mut messages, "assistant", lcg, 40);
        push_text(&mut messages, "user", lcg, 24);
        push_tool_call(&mut messages, call_index);
        messages.push(json!({
            "role": "tool",
            "tool_call_id": format!("call-{call_index:04}"),
            "content": format!("exit 0: {} checks passed", 10 + (call_index % 7)),
        }));
        call_index += 1;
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

/// Builds a 400-line source file and a 12-hunk unified diff that applies cleanly to it.
fn build_diff_fixture() -> (String, String) {
    let mut original = String::with_capacity(DIFF_FILE_LINES * 32);
    for index in 0..DIFF_FILE_LINES {
        let _ = writeln!(original, "let value_{index} = compute({index});");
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
    (original, patch)
}

/// One parsed unified-diff hunk: 1-based old start line plus tagged body lines.
struct Hunk {
    old_start: usize,
    lines: Vec<(char, String)>,
}

fn parse_patch(patch: &str) -> Result<Vec<Hunk>, String> {
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut current: Option<Hunk> = None;
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            if let Some(hunk) = current.take() {
                hunks.push(hunk);
            }
            current = Some(Hunk {
                old_start: parse_hunk_old_start(rest)?,
                lines: Vec::new(),
            });
        } else if line.starts_with("--- ") || line.starts_with("+++ ") {
            continue;
        } else if let Some(hunk) = current.as_mut() {
            let mut chars = line.chars();
            let tag = chars.next().unwrap_or(' ');
            let body = chars.as_str().to_owned();
            match tag {
                ' ' | '-' | '+' => hunk.lines.push((tag, body)),
                '\\' => {}
                other => return Err(format!("unsupported patch line prefix `{other}`")),
            }
        } else if !line.trim().is_empty() {
            return Err(format!("unexpected patch line before first hunk: `{line}`"));
        }
    }
    if let Some(hunk) = current.take() {
        hunks.push(hunk);
    }
    if hunks.is_empty() {
        return Err("patch contains no hunks".to_owned());
    }
    Ok(hunks)
}

fn parse_hunk_old_start(rest: &str) -> Result<usize, String> {
    let spec = rest
        .split_whitespace()
        .next()
        .ok_or("hunk header missing range")?;
    let old = spec
        .strip_prefix('-')
        .ok_or_else(|| format!("hunk header missing old range: `{spec}`"))?;
    let start = old.split(',').next().ok_or("hunk header missing old start")?;
    start
        .parse::<usize>()
        .map_err(|err| format!("invalid hunk old start `{start}`: {err}"))
}

/// Applies a unified diff by exact context match. This is a bench-local reference
/// implementation: the workspace has no public hunk-apply API yet.
fn apply_hunks(original: &str, patch: &str) -> Result<String, String> {
    let original_lines: Vec<&str> = original.lines().collect();
    let hunks = parse_patch(patch)?;
    let mut out: Vec<String> = Vec::with_capacity(original_lines.len() + hunks.len() * 2);
    let mut cursor = 0_usize;

    for hunk in &hunks {
        let start = hunk.old_start.saturating_sub(1);
        if start < cursor || start > original_lines.len() {
            return Err(format!(
                "hunk start {} is out of order or out of range",
                hunk.old_start
            ));
        }
        for line in &original_lines[cursor..start] {
            out.push((*line).to_owned());
        }
        cursor = start;
        for (tag, body) in &hunk.lines {
            match tag {
                ' ' => {
                    let expected = original_lines
                        .get(cursor)
                        .ok_or_else(|| "hunk context past end of file".to_owned())?;
                    if expected != &body.as_str() {
                        return Err(format!("hunk context mismatch at line {}", cursor + 1));
                    }
                    out.push(body.clone());
                    cursor += 1;
                }
                '-' => {
                    let expected = original_lines
                        .get(cursor)
                        .ok_or_else(|| "hunk removal past end of file".to_owned())?;
                    if expected != &body.as_str() {
                        return Err(format!("hunk removal mismatch at line {}", cursor + 1));
                    }
                    cursor += 1;
                }
                '+' => out.push(body.clone()),
                other => return Err(format!("unsupported hunk tag `{other}`")),
            }
        }
    }

    for line in &original_lines[cursor..] {
        out.push((*line).to_owned());
    }
    let mut result = out.join("\n");
    result.push('\n');
    Ok(result)
}
