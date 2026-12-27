//! Individual benchmark cases measured by the baseline runner.

use crate::fixtures::{Fixtures, apply_review_diff};
use crate::stats::{CaseResult, measure};
use openagent_protocol::ChatMessage;
use openagent_runtime::{
    LocalStore, compact_messages, compact_transcript, estimate_tokens, parse_openai_sse_data,
    validate_transcript,
};
use serde_json::Value;
use std::path::PathBuf;

const KEEP_RECENT: usize = 200; // recent messages preserved by compaction

pub(crate) fn transcript_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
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

pub(crate) fn token_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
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

pub(crate) fn compaction_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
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

pub(crate) fn sse_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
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

pub(crate) fn store_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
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

pub(crate) fn diff_case(fixtures: &Fixtures) -> Result<CaseResult, String> {
    measure(
        "diff_hunk_apply",
        "unified diff parse + hash-guarded hunk apply over a 400-line file with 12 hunks \
         via openagent_runtime::review (parse_git_diff + FileChange::apply_hunks)",
        || {
            let report = apply_review_diff(
                &fixtures.diff_original,
                &fixtures.diff_patch,
                &fixtures.diff_base_hash,
                &fixtures.diff_observed_hash,
            )?;
            if !report.complete {
                return Err(format!(
                    "diff apply incomplete: {} applied, {} conflicts",
                    report.applied_hunks.len(),
                    report.conflicts.len()
                ));
            }
            let len = report.bytes.as_ref().map_or(0, Vec::len);
            Ok(len as u64)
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
