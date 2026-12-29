//! Tests for Task 4.7.1: strict recovery classifiers, post-tool rollback retirement,
//! cancel-aware active-batch-preserving emergency compaction, and pre-scrub HTTP warning logs.

use super::recovery::{
    PostToolPayloadRejected, ReplayBoundary, is_context_overflow_error, is_reasoning_content_error,
    replay_unsafe_boundary_crossed,
};
use super::*;
use std::io::Write;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);

impl SharedBuf {
    fn contents(&self) -> String {
        let guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        String::from_utf8_lossy(&guard).into_owned()
    }
}

struct SharedBufWriter(Arc<Mutex<Vec<u8>>>);

impl Write for SharedBufWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for SharedBuf {
    type Writer = SharedBufWriter;

    fn make_writer(&'a self) -> Self::Writer {
        SharedBufWriter(Arc::clone(&self.0))
    }
}

#[test]
fn reasoning_classifier_rejects_required_and_bare_invalid_and_thinking() {
    // Reject non-400/422 even when the message matches.
    assert!(!is_reasoning_content_error(
        500,
        "unknown field: reasoning_content"
    ));

    // Reject required / missing / format / bare invalid / unrelated reasoning fields.
    for body in [
        "invalid",
        "reasoning_content is required",
        "Missing reasoning_content in assistant message",
        "invalid reasoning_content format",
        "reasoning_content invalid",
        "reasoning_effort is not supported by this model",
        "reasoning budget exceeded",
        "thinking blocks are unsupported",
        "summary field unknown",
        "unknown parameter reasoning_effort",
    ] {
        assert!(
            !is_reasoning_content_error(400, body),
            "must reject 400 body: {body}"
        );
        assert!(
            !is_reasoning_content_error(422, body),
            "must reject 422 body: {body}"
        );
    }

    // Accept genuine unsupported/unknown-field errors targeting reasoning_content.
    for body in [
        "unknown field: reasoning_content",
        "unknown parameter reasoning_content",
        "Unrecognized request argument supplied: reasoning_content",
        "Unsupported parameter: reasoning_content",
        "Extra inputs are not permitted: reasoning_content",
        "invalid parameter: reasoning_content",
        "Field reasoning_content is not supported",
    ] {
        assert!(
            is_reasoning_content_error(400, body),
            "must accept 400 body: {body}"
        );
        assert!(
            is_reasoning_content_error(422, body),
            "must accept 422 body: {body}"
        );
    }
}

#[test]
fn context_overflow_classifier_rejects_max_tokens_errors() {
    // Reject non-400/422 statuses.
    assert!(!is_context_overflow_error(429, "context_length_exceeded"));
    assert!(!is_context_overflow_error(500, "maximum context length"));

    // Reject output/completion/max_tokens and rate-limit errors.
    for body in [
        "max_tokens too large for this model",
        "output token limit exceeded",
        "max_output_tokens must be <= 4096",
        "completion token limit reached",
        "max_completion_tokens exceeded",
        "rate limit exceeded: token limit per minute",
        "rate_limit_exceeded on context window",
        "invalid api key",
    ] {
        assert!(
            !is_context_overflow_error(400, body),
            "must reject 400 body: {body}"
        );
        assert!(
            !is_context_overflow_error(422, body),
            "must reject 422 body: {body}"
        );
    }

    // Accept genuine input context-window overflow signals (case-insensitive ASCII).
    for body in [
        "CONTEXT_LENGTH_EXCEEDED",
        "context length exceeded",
        "This model's maximum context length is 128000 tokens.",
        "Prompt is too long: 210000 > 200000",
        "input token count exceeds the maximum number of tokens allowed",
        "Input exceeds context window",
        "Request exceeds TOKEN LIMIT for model",
    ] {
        assert!(
            is_context_overflow_error(400, body),
            "must accept 400 body: {body}"
        );
        assert!(
            is_context_overflow_error(422, body),
            "must accept 422 body: {body}"
        );
    }

    // Quick sanity check on pure replay boundary predicate foundation.
    assert!(!replay_unsafe_boundary_crossed(ReplayBoundary::default()));
    assert!(replay_unsafe_boundary_crossed(ReplayBoundary {
        emitted_semantic_output: true,
        ..ReplayBoundary::default()
    }));
    assert!(replay_unsafe_boundary_crossed(ReplayBoundary {
        dispatched_tool: true,
        ..ReplayBoundary::default()
    }));
    assert!(replay_unsafe_boundary_crossed(ReplayBoundary {
        continuation_updated: true,
        ..ReplayBoundary::default()
    }));

    let rejected = PostToolPayloadRejected::new(400, "bad payload".to_owned());
    assert!(rejected.preserve_history);
    assert!(rejected.to_user_message().contains("HTTP 400"));
    assert!(rejected.to_user_message().contains("preserved"));
}

#[test]
fn post_tool_400_preserves_committed_tool_results_without_revert_from_backup() -> std::io::Result<()>
{
    let (workspace, session) = temp_dirs()?;
    let (transcript_path, _backup_path) = transcript_paths(&session);
    let marker = "SAFE_TOOL_COMMITTED_MARKER_471";
    let executor = MockExecutor::new(move |_, _, _| {
        Ok(BashExecResult {
            output: marker.to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let secret = format!("{}{}", "sk-or-v1-", "posttool400secret");
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_safe_471", "echo safe", None, None)),
        MockResponse::status(
            400,
            json!({ "error": { "message": format!("bad schema after tool {secret}") } })
                .to_string(),
        ),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.api_key = Some(secret.clone());
    let events = run_events(&cfg, &executor);
    let requests = server.finish();

    // Must NOT automatically retry after rolling back.
    assert_eq!(
        requests.len(),
        2,
        "must not rollback and replay a 3rd request"
    );

    let (ok, error, _) = finished_outcome(&events);
    assert!(
        !ok,
        "post-tool HTTP 400 must fail the turn instead of silently rolling back"
    );
    let err_text = error.unwrap_or_default();
    assert!(
        err_text.contains("HTTP 400"),
        "unexpected error: {err_text}"
    );
    assert!(
        err_text.contains("preserved"),
        "error should explain history was preserved: {err_text}"
    );
    assert!(
        err_text.contains("[REDACTED]"),
        "error must redact secret: {err_text}"
    );
    assert!(
        !err_text.contains(&secret),
        "error leaked secret: {err_text}"
    );

    // Persisted transcript.json must still contain the committed Safe tool result and NO revert message.
    let transcript = load_transcript(&transcript_path).map_err(std::io::Error::other)?;
    let dumped = transcript.to_string();
    assert!(
        dumped.contains(marker),
        "committed tool result must survive post-tool HTTP 400: {dumped}"
    );
    assert!(
        !dumped.contains("Harness revert"),
        "post-tool HTTP 400 must not emit Harness revert rollback: {dumped}"
    );
    Ok(())
}

#[test]
fn emergency_compact_respects_cancel_and_preserves_active_tool_batch() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let (transcript_path, _) = transcript_paths(&session);
    let cfg = config(
        "http://127.0.0.1:1/v1".to_owned(),
        workspace,
        session.clone(),
    );
    let seed = vec![
        json!({ "role": "user", "content": "old turn 1" }),
        json!({ "role": "assistant", "content": "old reply 1" }),
        json!({ "role": "user", "content": "old turn 2" }),
        json!({ "role": "assistant", "content": "old reply 2" }),
        json!({
            "role": "assistant",
            "content": "",
            "tool_calls": [
                { "id": "call_b1", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"echo 1\"}" } },
                { "id": "call_b2", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"echo 2\"}" } },
                { "id": "call_b3", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"echo 3\"}" } },
                { "id": "call_b4", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"echo 4\"}" } },
                { "id": "call_b5", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"echo 5\"}" } }
            ]
        }),
        json!({ "role": "tool", "tool_call_id": "call_b1", "content": "ACTIVE_RES_1" }),
        json!({ "role": "tool", "tool_call_id": "call_b2", "content": "ACTIVE_RES_2" }),
        json!({ "role": "tool", "tool_call_id": "call_b3", "content": "ACTIVE_RES_3" }),
        json!({ "role": "tool", "tool_call_id": "call_b4", "content": "ACTIVE_RES_4" }),
        json!({ "role": "tool", "tool_call_id": "call_b5", "content": "ACTIVE_RES_5" }),
    ];
    let env = crate::instructions::new_v2_transcript("bundle-471", 1, &seed);
    atomic_write_json(&transcript_path, &env).map_err(std::io::Error::other)?;

    // 1. Pre-cancelled compaction must abort without mutating transcript or writing backup.
    let mut tx_cancel = Value::Array(seed.clone());
    let (events_tx, _events_rx) = std::sync::mpsc::channel();
    let cancelled = CancelHandle::new();
    cancelled.cancel();
    let cancel_res = try_emergency_compact(
        &transcript_path,
        &session,
        &mut tx_cancel,
        &events_tx,
        &cfg,
        compaction::EmergencyCompactOptions {
            reason: "test cancel",
            cancel: &cancelled,
            preserve_active_batch: true,
        },
    );
    assert!(
        cancel_res.is_err(),
        "cancelled emergency compaction must return Err"
    );
    assert_eq!(
        tx_cancel,
        Value::Array(seed.clone()),
        "cancelled compaction must not mutate in-memory transcript"
    );
    assert!(
        !std::fs::read_dir(&session)?
            .filter_map(Result::ok)
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("transcript.pre-compact.")
            }),
        "cancelled compaction must not write pre-compact backup"
    );

    // 2. Uncancelled compaction must preserve the entire active 5-call tool batch verbatim.
    let mut tx_ok = Value::Array(seed.clone());
    let active = CancelHandle::new();
    let ok_res = try_emergency_compact(
        &transcript_path,
        &session,
        &mut tx_ok,
        &events_tx,
        &cfg,
        compaction::EmergencyCompactOptions {
            reason: "test preserve active batch",
            cancel: &active,
            preserve_active_batch: true,
        },
    );
    assert!(ok_res.is_ok(), "compaction should succeed: {ok_res:?}");
    let after = tx_ok
        .as_array()
        .ok_or_else(|| std::io::Error::other("transcript must be array"))?;
    let expected_batch = &seed[4..];
    assert!(
        after.len() >= expected_batch.len()
            && &after[after.len() - expected_batch.len()..] == expected_batch,
        "active tool batch must be preserved verbatim at tail: {after:?}"
    );
    Ok(())
}

#[test]
fn http_warn_scrubs_secret_before_tracing_emit() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    // Bind and drop a local port so connection immediately fails and reqwest formats the URL.
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let closed_port = listener.local_addr()?.port();
    drop(listener);

    let canary = "warn-canary-exact-secret-471987";
    crate::telemetry::register_redaction_value(canary);
    let mut cfg = config(
        format!("http://127.0.0.1:{closed_port}/v1/{canary}"),
        workspace,
        session,
    );
    cfg.api_key = Some(canary.to_owned());
    cfg.max_retries = 0;

    let buf = SharedBuf::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .with_writer(buf.clone())
        .finish();

    let exec = MockExecutor::successful();
    let events = tracing::subscriber::with_default(subscriber, || run_events(&cfg, &exec));
    let (ok, error, _) = finished_outcome(&events);
    assert!(!ok);
    assert!(
        !error.unwrap_or_default().contains(canary),
        "returned error leaked canary"
    );

    let logs = buf.contents();
    assert!(
        logs.contains("provider stream request failed"),
        "expected provider stream request failed warning in captured logs: {logs}"
    );
    assert!(
        !logs.contains(canary),
        "tracing::warn emitted unredacted secret canary before scrubbing: {logs}"
    );
    Ok(())
}
