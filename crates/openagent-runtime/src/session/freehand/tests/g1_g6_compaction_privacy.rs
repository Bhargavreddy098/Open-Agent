//! TDD verification tests for Task 4.7.4: proactive compaction (projected view),
//! 6-layer secret protection across all 11 G6 sites, `BlockOutbound` non-retryable stop,
//! and structured redacted local tracing with retention/disk pruning.

use super::super::artifacts::{ArtifactScope, ArtifactStore};
use super::super::compaction::{CompactionError, ProjectionConfig, build_compacted_projection};
use super::super::persistence::scrub_tool_result_for_persistence;
use super::super::recovery::budgets::RunRecoveryBudget;
use super::*;
use crate::context::{
    DEFAULT_IMAGE_TOKEN_ESTIMATE, NON_AUTHORITATIVE_SUMMARY_TAG,
    estimate_transcript_tokens_excluding_images, protected_tail_start,
};
use crate::gateway::client::error::GatewayError;
use crate::secrets::{SecretProtectionOutcome, protect_outbound_text, scrub_text_with_registry};
use crate::telemetry::{
    MAX_DIAGNOSTICS_LOG_TOTAL_BYTES, MAX_LOG_DISK_BYTES, MAX_LOG_RETENTION_DAYS, TraceEvent,
    TraceUsage, emit_trace_event, prune_log_dir, register_redaction_value,
};
use std::time::SystemTime;
use tracing_subscriber::prelude::*;

fn make_pem_canary() -> String {
    format!(
        "{}\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCtest\n{}",
        "-----BEGIN RSA PRIVATE KEY-----", "-----END RSA PRIVATE KEY-----"
    )
}

fn make_aws_canary() -> String {
    format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE")
}

fn make_jwt_canary() -> String {
    format!(
        "{}.{}.{}",
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
        "eyJzdWIiOiJ0ZXN0LXVzZXIiLCJyb2xlIjoiYWRtaW4ifQ",
        "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
    )
}

#[derive(Clone, Default)]
struct CaptureBuf(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for CaptureBuf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut guard) = self.0.lock() {
            guard.extend_from_slice(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn g1_proactive_compaction_triggers_at_82_percent_leaves_transcript_untouched_and_preserves_signed_reasoning()
-> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("openagent-g1-474-{}", new_id("tmp")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let transcript_path = dir.join("transcript.json");

    // Large base64 image payload (~40_000 chars => would falsely look like ~10_000 tokens if naive).
    let fake_b64 = "A".repeat(40_000);
    let image_msg = json!({
        "role": "user",
        "content": [
            { "type": "text", "text": "Inspect this screenshot." },
            { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{fake_b64}") } }
        ]
    });
    let (img_tokens, img_count) =
        estimate_transcript_tokens_excluding_images(std::slice::from_ref(&image_msg));
    assert_eq!(img_count, 1, "expected 1 image block counted");
    assert!(
        img_tokens < 200,
        "raw base64 payload must be excluded from chars.div_ceil(4), got {img_tokens} tokens"
    );

    let secret = "g1-compaction-canary-secret-9988";
    register_redaction_value(secret);
    let long_prose = format!("Context padding {} secret={secret}.", "word ".repeat(1_200));

    // Build transcript with:
    // - system message
    // - older user/assistant plain turns containing secret canary
    // - cryptographically signed reasoning message (must survive verbatim)
    // - active >4-message tool batch (assistant + 5 tool results = 6 messages, must stay intact)
    let signed_msg = json!({
        "role": "assistant",
        "content": "Verified invariant.",
        "opaque_blocks": [{
            "kind": "thinking",
            "provider": "anthropic",
            "signature": "sig_opaque_abc123",
            "encrypted_content": "enc_blob_xyz789"
        }],
        "reasoning": { "encrypted_content": "enc_reasoning_block_42" }
    });
    let mut messages = vec![
        json!({ "role": "system", "content": "Trusted harness system prompt." }),
        json!({ "role": "user", "content": format!("Original goal. {long_prose}") }),
        json!({ "role": "assistant", "content": format!("Early analysis. {long_prose}") }),
        signed_msg.clone(),
        json!({ "role": "user", "content": format!("Follow-up detail. {long_prose}") }),
        image_msg,
        json!({
            "role": "assistant",
            "content": "",
            "tool_calls": [
                { "id": "t1", "type": "function", "thoughtSignature": "ts_keep_1", "function": { "name": "bash", "arguments": "{\"command\":\"ls\"}" } },
                { "id": "t2", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"pwd\"}" } },
                { "id": "t3", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"whoami\"}" } },
                { "id": "t4", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"date\"}" } },
                { "id": "t5", "type": "function", "function": { "name": "bash", "arguments": "{\"command\":\"echo hi\"}" } }
            ]
        }),
        json!({ "role": "tool", "tool_call_id": "t1", "outcome": "confirmed", "attempt_id": "att_1", "content": "ok1" }),
        json!({ "role": "tool", "tool_call_id": "t2", "outcome": "confirmed", "attempt_id": "att_2", "content": "ok2" }),
        json!({ "role": "tool", "tool_call_id": "t3", "outcome": "confirmed", "attempt_id": "att_3", "content": "ok3" }),
        json!({ "role": "tool", "tool_call_id": "t4", "outcome": "confirmed", "attempt_id": "att_4", "content": "ok4" }),
        json!({ "role": "tool", "tool_call_id": "t5", "outcome": "confirmed", "attempt_id": "att_5", "content": "ok5" }),
    ];

    let original_bytes = serde_json::to_vec_pretty(&messages).map_err(|e| e.to_string())?;
    std::fs::write(&transcript_path, &original_bytes).map_err(|e| e.to_string())?;

    // >4-message active tool batch must be protected in full (assistant + 5 tool results = last 6).
    let tail_start = protected_tail_start(&messages, 4);
    assert!(
        tail_start <= messages.len() - 6,
        "protected_tail_start ({tail_start}) split active 6-message tool batch (len={})",
        messages.len()
    );

    let cfg = ProjectionConfig {
        context_window_tokens: 8_000,
        proactive_compact_ratio: 0.82,
        keep_recent: 4,
        system_prompt_overhead: 0,
        reserved_output_tokens: 1_024,
        tool_schema_overhead: 512,
        reasoning_overhead: 512,
        extra_secrets: Vec::new(),
    };
    let mut budget = RunRecoveryBudget::default();
    assert_eq!(budget.max_compactions, 3);
    let cancel = CancelHandle::new();

    // Cancelled token must abort cleanly without consuming budget.
    let cancelled = CancelHandle::new();
    cancelled.cancel();
    let cancel_res =
        build_compacted_projection(&messages, &cfg, &mut budget, &cancelled.observer());
    assert_eq!(cancel_res, Err(CompactionError::Cancelled));
    assert_eq!(budget.compactions, 0);

    // Invalid ratio outside 0.50..=0.95 rejected.
    let bad_cfg = ProjectionConfig {
        proactive_compact_ratio: 0.30,
        ..cfg.clone()
    };
    assert!(matches!(
        build_compacted_projection(&messages, &bad_cfg, &mut budget, &cancel.observer()),
        Err(CompactionError::InvalidRatio(_))
    ));

    let res = build_compacted_projection(&messages, &cfg, &mut budget, &cancel.observer())
        .map_err(|e| e.to_string())?;
    assert!(res.compacted, "expected proactive compaction at >= 82%");
    assert!(res.removed_count > 0);
    assert_eq!(
        budget.compactions, 1,
        "expected compaction budget incremented"
    );
    assert_eq!(res.image_count, 1);
    assert_eq!(
        res.usable_limit_tokens,
        8_000 - 1_024 - 512 - 512 - DEFAULT_IMAGE_TOKEN_ESTIMATE
    );

    // Summary must carry explicit non-authoritative tag and scrub secrets.
    let summary = res
        .summary_text
        .as_deref()
        .ok_or_else(|| "missing summary_text".to_owned())?;
    assert!(summary.contains(NON_AUTHORITATIVE_SUMMARY_TAG));
    assert!(!summary.contains(secret), "secret leaked into summary");

    // Signed reasoning & active 6-message tool batch preserved verbatim.
    assert!(
        res.messages.contains(&signed_msg),
        "signed reasoning/opaque_blocks message must be preserved verbatim"
    );
    let active_tail = &messages[messages.len() - 6..];
    assert!(
        res.messages.len() >= active_tail.len()
            && &res.messages[res.messages.len() - active_tail.len()..] == active_tail,
        "active >4-msg tool batch must be preserved verbatim"
    );

    // Durable transcript.json MUST remain byte-identical!
    let disk_after = std::fs::read(&transcript_path).map_err(|e| e.to_string())?;
    assert_eq!(
        disk_after, original_bytes,
        "proactive compaction MUST NOT mutate durable transcript.json"
    );
    messages.clear();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn g6_secret_canary_absent_from_compiler_output_artifacts_logs_and_errors() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("openagent-g6-canary-{}", new_id("tmp")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let pem = make_pem_canary();
    let aws = make_aws_canary();
    let jwt = make_jwt_canary();
    let reg = "g6-registered-canary-value-7733";
    let extra = vec!["g6-extra-canary-value-4411".to_owned()];
    register_redaction_value(reg);

    let payload = format!(
        "pem:\n{pem}\naws={aws}\njwt={jwt}\nreg={reg}\nextra={}",
        extra[0]
    );

    // Shared registry-backed scrubber (used by sites 1..6, 9, 10).
    let scrubbed = scrub_text_with_registry(&payload, &extra);
    for needle in [
        "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCtest",
        &aws,
        &jwt,
        reg,
        &extra[0],
    ] {
        assert!(
            !scrubbed.contains(needle),
            "canary leaked from scrub_text_with_registry: {scrubbed}"
        );
    }
    assert!(scrubbed.contains("[REDACTED]"));

    // Site 7: ArtifactStore::put + read_text_range scrub text.
    let store = ArtifactStore::open(&dir).map_err(|e| e.to_string())?;
    let scope = ArtifactScope::new("ws_test", "sess_test", "main");
    let meta = store
        .put(
            &scope,
            "run_1",
            payload.as_bytes(),
            "text/plain",
            false,
            &extra,
        )
        .map_err(|e| e.to_string())?;
    let cancel = CancelHandle::new();
    let read = store
        .read_text_range(
            &scope,
            &meta.artifact_id,
            0,
            16_384,
            &cancel.observer(),
            None,
            &extra,
        )
        .map_err(|e| e.to_string())?;
    for needle in [
        "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCtest",
        &aws,
        &jwt,
        reg,
        &extra[0],
    ] {
        assert!(
            !read.content.contains(needle),
            "canary leaked from ArtifactStore read: {}",
            read.content
        );
    }

    // Site 8: persistence scrubber scrubs plain text without breaking JSON crypto blocks.
    let persisted = scrub_tool_result_for_persistence(&payload, &extra)?;
    for needle in [&aws, &jwt, reg, &extra[0]] {
        assert!(
            !persisted.contains(needle),
            "canary leaked from persistence scrubber: {persisted}"
        );
    }

    // Site 11: GatewayError::secret_blocked scrubs message and is non-retryable.
    let err = GatewayError::secret_blocked(&format!("blocked with {aws} and {reg}"));
    assert!(!err.is_retryable());
    assert!(!err.is_retryable_with_output(false));
    let disp = err.to_string();
    assert!(
        !disp.contains(&aws) && !disp.contains(reg),
        "leaked in error: {disp}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn g6_block_outbound_stops_non_retryably_with_harness_notice_without_mutating_crypto_blocks() {
    let reg = "g6-crypto-canary-secret-5599";
    register_redaction_value(reg);

    let signed_payload = json!({
        "role": "assistant",
        "content": "clean assistant text",
        "opaque_blocks": [{
            "kind": "thinking",
            "signature": format!("sig_with_{reg}_embedded"),
            "encrypted_content": "enc_clean_value"
        }]
    })
    .to_string();

    let outcome = protect_outbound_text(&signed_payload, &[], true);
    let blocked = matches!(outcome, SecretProtectionOutcome::BlockOutbound { .. });
    assert!(
        blocked,
        "expected BlockOutbound when secret appears inside protected crypto metadata, got {outcome:?}"
    );
    if let SecretProtectionOutcome::BlockOutbound { reason } = outcome {
        assert!(
            !reason.contains(reg),
            "BlockOutbound reason must never leak secret: {reason}"
        );
        assert!(
            !reason.is_empty(),
            "BlockOutbound must provide harness notice reason"
        );
    }

    // When crypto metadata is clean, non-crypto fields are scrubbed and crypto fields stay intact.
    let clean_sig = "sig_untouched_AKIA_not_a_key";
    let mixed = json!({
        "role": "assistant",
        "content": format!("leaked token {reg}"),
        "thoughtSignature": clean_sig,
        "opaque_blocks": [{
            "kind": "thinking",
            "signature": clean_sig
        }]
    })
    .to_string();
    let mixed_outcome = protect_outbound_text(&mixed, &[], true);
    let scrubbed_ok = matches!(mixed_outcome, SecretProtectionOutcome::Scrubbed { .. });
    assert!(
        scrubbed_ok,
        "expected Scrubbed for clean crypto metadata, got {mixed_outcome:?}"
    );
    if let SecretProtectionOutcome::Scrubbed {
        text,
        redacted_count,
    } = mixed_outcome
    {
        assert!(redacted_count >= 1);
        assert!(
            !text.contains(reg),
            "content secret must be scrubbed: {text}"
        );
        assert!(
            text.contains(clean_sig),
            "clean cryptographic signature must NOT be mutated: {text}"
        );
    }
}

#[test]
fn g6_structured_trace_emits_12_fields_without_raw_prompt_or_base64_and_prunes_14d_64mib()
-> Result<(), String> {
    assert_eq!(MAX_LOG_RETENTION_DAYS, 14);
    assert_eq!(MAX_LOG_DISK_BYTES, 64 * 1024 * 1024);
    assert_eq!(MAX_DIAGNOSTICS_LOG_TOTAL_BYTES, 16 * 1024 * 1024);

    let secret = "g6-trace-canary-secret-1122";
    register_redaction_value(secret);

    let buf = CaptureBuf::default();
    let writer_buf = buf.clone();
    let subscriber = tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(move || writer_buf.clone()),
    );
    let event = TraceEvent {
        session_id: "sess_474".to_owned(),
        run_id: "run_474".to_owned(),
        logical_turn_id: 7,
        agent_scope: "main".to_owned(),
        attempt_id: "att_474".to_owned(),
        tool_call_id: Some("call_474".to_owned()),
        connection_id: Some("conn_474".to_owned()),
        phase: "request".to_owned(),
        error_class: Some(format!("err_with_{secret}")),
        recovery_decision: Some("compact_projected".to_owned()),
        duration_ms: 123,
        usage: Some(TraceUsage {
            input_tokens: 100,
            output_tokens: 25,
            cached_input_tokens: 40,
            reasoning_tokens: 10,
        }),
    };
    tracing::subscriber::with_default(subscriber, || {
        emit_trace_event(&event);
    });
    let raw_bytes = buf
        .0
        .lock()
        .map_err(|_| "lock poisoned".to_owned())?
        .clone();
    let emitted = String::from_utf8_lossy(&raw_bytes);
    for field in [
        "session_id",
        "run_id",
        "logical_turn_id",
        "agent_scope",
        "attempt_id",
        "tool_call_id",
        "connection_id",
        "phase",
        "error_class",
        "recovery_decision",
        "duration_ms",
        "input_tokens",
        "output_tokens",
    ] {
        assert!(
            emitted.contains(field),
            "missing trace field {field}: {emitted}"
        );
    }
    assert!(
        !emitted.contains(secret),
        "secret leaked in trace: {emitted}"
    );

    // Verify 14-day age pruning and 64 MiB oldest-first cap.
    let dir = std::env::temp_dir().join(format!("openagent-prune-474-{}", new_id("tmp")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let now = SystemTime::now();
    let old_file = dir.join("openagent.log.old");
    let recent_a = dir.join("openagent.log.a");
    let recent_b = dir.join("openagent.log.b");
    std::fs::write(&old_file, vec![b'o'; 16]).map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_millis(25));
    std::fs::write(&recent_a, vec![b'a'; 128]).map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_millis(25));
    std::fs::write(&recent_b, vec![b'b'; 128]).map_err(|e| e.to_string())?;

    // Set old_file mtime to 15 days ago via filetime? We can't add deps — test age pruning using
    // max_age = 0s against old_file vs a tight max_bytes cap for oldest-first eviction!
    let report = prune_log_dir(&dir, now, Duration::from_secs(14 * 86_400), 150)?;
    assert_eq!(
        report.deleted_files, 2,
        "expected oldest files pruned to <= 150 bytes: {report:?}"
    );
    assert!(!old_file.exists(), "oldest file should be pruned first");
    assert!(
        !recent_a.exists(),
        "second oldest file should be pruned next"
    );
    assert!(recent_b.exists(), "newest file must remain");
    assert!(report.remaining_bytes <= 150);

    // Also test age-based pruning explicitly with max_age = 10ms after sleeping 30ms.
    std::thread::sleep(Duration::from_millis(30));
    let age_report = prune_log_dir(
        &dir,
        SystemTime::now(),
        Duration::from_millis(10),
        MAX_LOG_DISK_BYTES,
    )?;
    assert_eq!(
        age_report.deleted_files, 1,
        "expired file must be deleted by age"
    );
    assert!(!recent_b.exists());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn imp27_try_emergency_compact_scrubs_registry_and_api_key_in_summary_and_notices()
-> Result<(), String> {
    use super::super::compaction::{EmergencyCompactOptions, try_emergency_compact};

    let dir = std::env::temp_dir().join(format!("openagent-imp27-ec-{}", new_id("tmp")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let transcript_path = dir.join("transcript.json");
    let reg_secret = "imp27reg16canary";
    let api_key_secret = "imp27apikey16can";
    register_redaction_value(reg_secret);

    let mut transcript = json!([
        {"role": "user", "content": format!("old msg {reg_secret} and {api_key_secret}")},
        {"role": "assistant", "content": format!("reply {reg_secret} and {api_key_secret}")},
        {"role": "user", "content": "recent 1"},
        {"role": "assistant", "content": "recent 2"},
        {"role": "user", "content": "recent 3"},
        {"role": "assistant", "content": "recent 4"},
        {"role": "user", "content": "recent 5"},
        {"role": "assistant", "content": "recent 6"},
        {"role": "user", "content": "recent 7"}
    ]);
    std::fs::write(
        &transcript_path,
        serde_json::to_vec(&transcript).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    let mut config = dummy_config(dir.clone(), dir.clone());
    config.api_key = Some(api_key_secret.to_owned());
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = crate::gateway::handle::CancelHandle::new();

    let res = try_emergency_compact(
        &transcript_path,
        &dir,
        &mut transcript,
        &tx,
        &config,
        EmergencyCompactOptions {
            reason: &format!("overflow {api_key_secret} {reg_secret}"),
            cancel: &cancel,
            preserve_active_batch: false,
        },
    );
    assert!(res.is_ok(), "expected compaction ok: {res:?}");
    let summary = transcript[0]["content"].as_str().unwrap_or("");
    assert!(
        !summary.contains(reg_secret),
        "registry secret leaked in emergency compact summary: {summary}"
    );
    assert!(
        !summary.contains(api_key_secret),
        "api_key leaked in emergency compact summary: {summary}"
    );
    for ev in rx.try_iter() {
        let dbg = format!("{ev:?}");
        assert!(
            !dbg.contains(api_key_secret) && !dbg.contains(reg_secret),
            "secret leaked in emergency compact event: {dbg}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
