//! TDD tests for Task 4.6.4: content-addressed artifact store, ownership binding,
//! head/tail excerpts, reference-aware GC, Audit C publication order, GRA-6 JSON safety,
//! and GRC-7 cancel/policy-epoch checks.

use super::formatting::cap_tool_result_content;
use crate::db::ArtifactExists;
use crate::gateway::handle::CancelHandle;
use crate::session::freehand::artifacts::{
    ArtifactError, ArtifactQuotas, ArtifactScope, ArtifactStore, EXCERPT_HEAD_BYTES,
    EXCERPT_TAIL_BYTES, EXCERPT_TOTAL_BYTES, MAX_READ_ARTIFACT_BYTES, READ_ARTIFACT_LIVE_ENABLED,
    build_head_tail_excerpt, is_valid_artifact_id, persist_artifact_then_commit,
};
use crate::session::freehand::policy_gate::PolicyEpochGate;
use openagent_protocol::policy::PolicyGeneration;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use std::path::{Path, PathBuf};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Result<Self, String> {
        let dir = std::env::temp_dir().join(format!(
            "oa_art_{}_{}_{label}",
            std::process::id(),
            crate::store::new_id("t")
        ));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn create_dir_link(target: &Path, link: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return Ok(());
        }
        let status = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &link.to_string_lossy(),
                &target.to_string_lossy(),
            ])
            .status()
            .map_err(|e| format!("mklink /J failed to launch: {e}"))?;
        if status.success() {
            return Ok(());
        }
        Err(format!("mklink /J exited with {status}"))
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).map_err(|e| e.to_string())
    }
}

#[test]
fn g3_artifact_store_dedups_verifies_sha256_enforces_quotas_and_rejects_traversal_and_symlinks()
-> Result<(), String> {
    let tmp = TempDirGuard::new("store_core")?;
    let outside = TempDirGuard::new("outside")?;
    let data_dir = tmp.path().join("data");
    let data_dir_str = data_dir.to_string_lossy().into_owned();

    let quotas = ArtifactQuotas {
        artifact_bytes: 100,
        run_bytes: 150,
        session_bytes: 200,
        app_bytes: 250,
    };
    let store = ArtifactStore::with_quotas(&data_dir, quotas).map_err(|e| e.to_string())?;
    let scope = ArtifactScope::new("ws-a", "sess-1", "main");

    // 1. Store + dedup returns identical artifact_id and passes ArtifactExists.
    let payload = b"0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnop"; // 62 bytes
    let expected_id = sha256_hex(payload);
    assert!(is_valid_artifact_id(&expected_id));
    let m1 = store
        .put(&scope, "run-1", payload, "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let m2 = store
        .put(&scope, "run-1", payload, "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    assert_eq!(m1.artifact_id, expected_id);
    assert_eq!(m2.artifact_id, expected_id);
    assert!(store.exists(&expected_id));

    let blob_path = data_dir
        .join("artifacts")
        .join(&expected_id[..2])
        .join(&expected_id);
    assert!(blob_path.exists());

    // 2. Reject invalid / traversal IDs without leaking data_dir.
    let cancel = CancelHandle::new();
    for bad_id in [
        "../etc/passwd",
        "../../secret",
        "aa/bb",
        "aa\\bb",
        &expected_id.to_uppercase(),
        "deadbeef",
    ] {
        assert!(!is_valid_artifact_id(bad_id), "should reject {bad_id:?}");
        assert!(!store.exists(bad_id));
        let err = store
            .read_text_range(&scope, bad_id, 0, 1024, &cancel.observer(), None, &[])
            .err()
            .ok_or("bad id must fail")?;
        assert_eq!(err, ArtifactError::InvalidId);
        assert!(!err.to_string().contains(&data_dir_str));
    }

    // 3. Enforce per-artifact and per-run quotas (fail closed).
    let too_big = vec![b'x'; 101];
    let err = store
        .put(&scope, "run-1", &too_big, "text/plain", false, &[])
        .err()
        .ok_or("per-artifact quota must fail")?;
    assert!(matches!(
        err,
        ArtifactError::QuotaExceeded {
            scope: "artifact",
            ..
        }
    ));

    let second = vec![b'y'; 95]; // 62 + 95 = 157 > 150 run quota
    let err = store
        .put(&scope, "run-1", &second, "text/plain", false, &[])
        .err()
        .ok_or("per-run quota must fail")?;
    assert!(matches!(
        err,
        ArtifactError::QuotaExceeded { scope: "run", .. }
    ));

    // Existing artifact remains intact after quota rejection.
    assert!(store.exists(&expected_id));

    // 4. Enforce per-session and per-app quotas.
    let run2_blob = vec![b'z'; 90]; // run-2=90<=150, session=62+90=152<=200, app=152<=250
    store
        .put(&scope, "run-2", &run2_blob, "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let sess_over = vec![b'w'; 60]; // session=152+60=212>200
    let err = store
        .put(&scope, "run-3", &sess_over, "text/plain", false, &[])
        .err()
        .ok_or("per-session quota must fail")?;
    assert!(matches!(
        err,
        ArtifactError::QuotaExceeded {
            scope: "session",
            ..
        }
    ));
    let scope_b = ArtifactScope::new("ws-a", "sess-2", "main");
    let app_ok = vec![b'a'; 80]; // app=152+80=232<=250
    store
        .put(&scope_b, "run-4", &app_ok, "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let app_over = vec![b'b'; 30]; // app=232+30=262>250
    let err = store
        .put(&scope_b, "run-5", &app_over, "text/plain", false, &[])
        .err()
        .ok_or("per-app quota must fail")?;
    assert!(matches!(
        err,
        ArtifactError::QuotaExceeded { scope: "app", .. }
    ));

    // 5. Reject symlinked shard directory.
    let link_payload = b"symlink-test-payload";
    let link_id = sha256_hex(link_payload);
    let shard = data_dir.join("artifacts").join(&link_id[..2]);
    if shard.exists() {
        std::fs::remove_dir_all(&shard).map_err(|e| e.to_string())?;
    }
    create_dir_link(outside.path(), &shard)?;
    let sym_err = store
        .put(&scope, "run-sym", link_payload, "text/plain", false, &[])
        .err()
        .ok_or("symlinked shard must be rejected")?;
    assert_eq!(sym_err, ArtifactError::SymlinkRejected);
    assert!(!sym_err.to_string().contains(&data_dir_str));
    assert!(!store.exists(&link_id));

    // 6. Corrupt existing blob fails closed on both exists(), put() dedup, and read.
    std::fs::write(&blob_path, b"CORRUPTED").map_err(|e| e.to_string())?;
    assert!(!store.exists(&expected_id));
    let dedup_err = store
        .put(&scope, "run-1", payload, "text/plain", false, &[])
        .err()
        .ok_or("corrupt existing blob must fail closed on dedup")?;
    assert_eq!(dedup_err, ArtifactError::CorruptIntegrity);
    let read_err = store
        .read_text_range(&scope, &expected_id, 0, 1024, &cancel.observer(), None, &[])
        .err()
        .ok_or("corrupt blob must fail closed on read")?;
    assert_eq!(read_err, ArtifactError::CorruptIntegrity);
    assert!(!read_err.to_string().contains(&data_dir_str));
    Ok(())
}

#[test]
fn g3_artifact_gc_never_deletes_artifact_referenced_by_any_scan_root_and_cleans_orphans()
-> Result<(), String> {
    let tmp = TempDirGuard::new("gc_roots")?;
    let data_dir = tmp.path();
    let store = ArtifactStore::open(data_dir).map_err(|e| e.to_string())?;
    let scope = ArtifactScope::new("ws", "sess", "main");

    let r_freehand = store
        .put(&scope, "r1", b"root-freehand", "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let r_subagent = store
        .put(&scope, "r1", b"root-subagent", "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let r_bak = store
        .put(&scope, "r1", b"root-bak", "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let r_precompact = store
        .put(&scope, "r1", b"root-precompact", "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let r_quarantine = store
        .put(&scope, "r1", b"root-quarantine", "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let orphan = store
        .put(
            &scope,
            "r1",
            b"unreferenced-orphan",
            "text/plain",
            false,
            &[],
        )
        .map_err(|e| e.to_string())?;

    let sess_dir = data_dir.join("freehand").join("sess-1");
    let sub_dir = data_dir.join("subagents").join("sub-1");
    std::fs::create_dir_all(&sess_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&sub_dir).map_err(|e| e.to_string())?;

    // All 5 required transcript scan roots:
    std::fs::write(
        sess_dir.join("transcript.json"),
        serde_json::to_vec(&json!([{"artifact_id": r_freehand.artifact_id}]))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        sub_dir.join("transcript.json"),
        serde_json::to_vec(&json!([{"artifact_id": r_subagent.artifact_id}]))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        sess_dir.join("transcript.json.bak"),
        serde_json::to_vec(&json!([{"artifact_id": r_bak.artifact_id}]))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        sess_dir.join("transcript.pre-compact.123.json"),
        serde_json::to_vec(&json!([{"artifact_id": r_precompact.artifact_id}]))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        sess_dir.join("transcript.quarantine.456.json"),
        serde_json::to_vec(&json!([{"artifact_id": r_quarantine.artifact_id}]))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    let report = store
        .gc_unreferenced_artifacts()
        .map_err(|e| e.to_string())?;
    assert!(report.scanned_roots >= 5, "report={report:?}");
    assert_eq!(report.deleted_blobs, 1, "only orphan should be deleted");
    assert_eq!(report.pruned_index_entries, 1);

    for kept in [
        &r_freehand,
        &r_subagent,
        &r_bak,
        &r_precompact,
        &r_quarantine,
    ] {
        assert!(
            store.exists(&kept.artifact_id),
            "referenced artifact {} must survive GC",
            kept.artifact_id
        );
    }
    assert!(
        !store.exists(&orphan.artifact_id),
        "orphan artifact must be deleted by GC"
    );
    Ok(())
}

#[test]
fn audit_c_crash_between_artifact_publish_and_t4_leaves_safe_orphan_not_dangling_ref()
-> Result<(), String> {
    let tmp = TempDirGuard::new("audit_c")?;
    let data_dir = tmp.path();
    let store = ArtifactStore::open(data_dir).map_err(|e| e.to_string())?;
    let scope = ArtifactScope::new("ws", "sess-c", "main");
    let tx_path = data_dir
        .join("freehand")
        .join("sess-c")
        .join("transcript.json");
    std::fs::create_dir_all(tx_path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
    std::fs::write(&tx_path, b"[]").map_err(|e| e.to_string())?;

    let payload = b"cargo output before simulated crash";
    let expected_id = sha256_hex(payload);

    // Simulate crash inside T4 commit after artifact publish succeeded.
    let err = persist_artifact_then_commit(
        &store,
        &scope,
        "run-crash",
        payload,
        "text/plain",
        false,
        &[],
        |meta| {
            // Invariant: blob is ALREADY durable when T4 runs.
            assert!(store.exists(&meta.artifact_id));
            Err("simulated crash before T4 rename".to_owned())
        },
    )
    .err()
    .ok_or("simulated crash must propagate")?;
    assert!(err.to_string().contains("simulated crash"));

    // Transcript must NOT contain a dangling reference.
    let tx_text = std::fs::read_to_string(&tx_path).map_err(|e| e.to_string())?;
    assert!(!tx_text.contains(&expected_id));

    // Artifact exists right after crash as a safe orphan, then GC cleans it cleanly.
    assert!(store.exists(&expected_id));
    let report = store
        .gc_unreferenced_artifacts()
        .map_err(|e| e.to_string())?;
    assert_eq!(report.deleted_blobs, 1);
    assert!(!store.exists(&expected_id));
    Ok(())
}

#[test]
fn g1_large_cargo_output_produces_16k_head_tail_excerpt_and_authorized_read_artifact_retrieves_range()
-> Result<(), String> {
    let tmp = TempDirGuard::new("excerpt_read")?;
    let data_dir = tmp.path();
    let data_dir_str = data_dir.to_string_lossy().into_owned();
    let store = ArtifactStore::open(data_dir).map_err(|e| e.to_string())?;
    let scope = ArtifactScope::new("ws-1", "sess-1", "main");

    // ~80 KiB multi-byte UTF-8 cargo output with distinct head, middle, and tail markers.
    let mut output = String::from("HEAD_MARKER: cargo test started\n");
    for i in 0..1_200 {
        use std::fmt::Write as _;
        let _ = writeln!(output, "line {i:04}: ok ✓ compiling crate_{i}");
    }
    output.push_str("MIDDLE_SENTINEL_12345\n");
    for i in 1_200..2_200 {
        use std::fmt::Write as _;
        let _ = writeln!(output, "line {i:04}: ok ✓ testing crate_{i}");
    }
    output.push_str("TAIL_MARKER: test result: ok.\n");
    assert!(output.len() > 64 * 1024);

    let meta = store
        .put(&scope, "run-1", output.as_bytes(), "text/plain", false, &[])
        .map_err(|e| e.to_string())?;
    let excerpt = build_head_tail_excerpt(&meta.artifact_id, &output);
    assert!(excerpt.truncated);
    assert_eq!(
        excerpt.original_bytes,
        u64::try_from(output.len()).unwrap_or(u64::MAX)
    );
    assert!(excerpt.content.len() <= EXCERPT_TOTAL_BYTES);
    assert!(excerpt.content.contains("HEAD_MARKER"));
    assert!(excerpt.content.contains("TAIL_MARKER"));
    assert!(excerpt.content.contains(&meta.artifact_id));
    assert!(excerpt.content.contains(&output.len().to_string()));
    assert!(!excerpt.content.contains(&data_dir_str));
    const {
        assert!(READ_ARTIFACT_LIVE_ENABLED);
    }

    // Authorized read retrieves middle sentinel safely and caps max_bytes at 64 KiB.
    let cancel = CancelHandle::new();
    let mid_offset = u64::try_from(output.find("MIDDLE_SENTINEL_12345").ok_or("missing mid")?)
        .map_err(|e| e.to_string())?;
    let slice = store
        .read_text_range(
            &scope,
            &meta.artifact_id,
            mid_offset,
            128,
            &cancel.observer(),
            None,
            &[],
        )
        .map_err(|e| e.to_string())?;
    assert!(slice.content.starts_with("MIDDLE_SENTINEL_12345"));
    assert!(slice.has_more);
    assert_eq!(slice.offset, mid_offset);

    let capped = store
        .read_text_range(
            &scope,
            &meta.artifact_id,
            0,
            MAX_READ_ARTIFACT_BYTES * 2,
            &cancel.observer(),
            None,
            &[],
        )
        .map_err(|e| e.to_string())?;
    assert!(capped.content.len() <= MAX_READ_ARTIFACT_BYTES);
    assert!(capped.has_more);
    Ok(())
}

#[test]
fn g1_artifact_access_denied_for_wrong_session_agent_scope_or_binary_text_read()
-> Result<(), String> {
    let tmp = TempDirGuard::new("access_control")?;
    let data_dir = tmp.path();
    let data_dir_str = data_dir.to_string_lossy().into_owned();
    let store = ArtifactStore::open(data_dir).map_err(|e| e.to_string())?;
    let owner = ArtifactScope::new("ws-1", "sess-owner", "main");
    let cancel = CancelHandle::new();

    let text_meta = store
        .put(
            &owner,
            "run-1",
            b"secret session output",
            "text/plain",
            false,
            &[],
        )
        .map_err(|e| e.to_string())?;
    let bin_meta = store
        .put(
            &owner,
            "run-1",
            &[0x00, 0xff, 0x10, 0x80],
            "application/octet-stream",
            true,
            &[],
        )
        .map_err(|e| e.to_string())?;

    for bad_scope in [
        ArtifactScope::new("ws-other", "sess-owner", "main"),
        ArtifactScope::new("ws-1", "sess-other", "main"),
        ArtifactScope::new("ws-1", "sess-owner", "sub-1"),
    ] {
        let err = store
            .read_text_range(
                &bad_scope,
                &text_meta.artifact_id,
                0,
                1024,
                &cancel.observer(),
                None,
                &[],
            )
            .err()
            .ok_or("wrong scope must be denied")?;
        assert_eq!(err, ArtifactError::AccessDenied);
        assert!(!err.to_string().contains(&data_dir_str));
    }

    let bin_err = store
        .read_text_range(
            &owner,
            &bin_meta.artifact_id,
            0,
            1024,
            &cancel.observer(),
            None,
            &[],
        )
        .err()
        .ok_or("binary artifact must reject text read")?;
    assert_eq!(bin_err, ArtifactError::BinaryArtifact);
    assert!(!bin_err.to_string().contains(&data_dir_str));
    Ok(())
}

#[test]
fn g1_structured_json_never_silently_truncated_into_invalid_json() -> Result<(), String> {
    let payload = json!({
        "status": "ok",
        "items": (0..200).map(|i| json!({"id": i, "text": "structured-value"})).collect::<Vec<_>>()
    })
    .to_string();
    assert!(payload.len() > 500);

    let capped = cap_tool_result_content(&payload, 300);
    let parsed: serde_json::Value = serde_json::from_str(&capped)
        .map_err(|e| format!("capped structured JSON became invalid JSON: {e}; got: {capped}"))?;
    assert_eq!(
        parsed.get("truncated").and_then(serde_json::Value::as_bool),
        Some(true)
    );
    assert!(parsed.get("original_bytes").is_some());

    // Plain text still truncates normally with harness marker.
    let plain = "a".repeat(1_000);
    let plain_capped = cap_tool_result_content(&plain, 300);
    assert!(plain_capped.chars().count() <= 300);
    assert!(plain_capped.contains("tool output truncated"));
    Ok(())
}

#[test]
fn grc7_read_artifact_checks_cancel_and_policy_epoch_gate() -> Result<(), String> {
    let tmp = TempDirGuard::new("cancel_epoch")?;
    let store = ArtifactStore::open(tmp.path()).map_err(|e| e.to_string())?;
    let scope = ArtifactScope::new("ws-1", "sess-1", "main");
    let meta = store
        .put(
            &scope,
            "run-1",
            b"authorized text body",
            "text/plain",
            false,
            &[],
        )
        .map_err(|e| e.to_string())?;

    let gate = PolicyEpochGate::new(PolicyGeneration::new(1));
    let pinned = PolicyGeneration::new(1);
    let cancel = CancelHandle::new();

    // Live generation + uncancelled succeeds.
    let ok = store
        .read_text_range(
            &scope,
            &meta.artifact_id,
            0,
            64,
            &cancel.observer(),
            Some((&gate, pinned)),
            &[],
        )
        .map_err(|e| e.to_string())?;
    assert_eq!(ok.content, "authorized text body");

    // Bumping policy generation causes immediate PolicyRevoked error.
    let _ = gate.bump_policy_generation();
    let revoked_err = store
        .read_text_range(
            &scope,
            &meta.artifact_id,
            0,
            64,
            &cancel.observer(),
            Some((&gate, pinned)),
            &[],
        )
        .err()
        .ok_or("revoked policy epoch must reject read")?;
    assert_eq!(revoked_err, ArtifactError::PolicyRevoked);

    // Cancelled handle causes immediate Cancelled error.
    let live_now = gate.live_generation();
    let cancel2 = CancelHandle::new();
    cancel2.cancel();
    let cancel_err = store
        .read_text_range(
            &scope,
            &meta.artifact_id,
            0,
            64,
            &cancel2.observer(),
            Some((&gate, live_now)),
            &[],
        )
        .err()
        .ok_or("cancelled read must fail")?;
    assert_eq!(cancel_err, ArtifactError::Cancelled);
    Ok(())
}

#[test]
fn imp1_excerpt_limits_are_16kib_head_and_16kib_tail() -> Result<(), String> {
    assert_eq!(EXCERPT_HEAD_BYTES, 16 * 1024);
    assert_eq!(EXCERPT_TAIL_BYTES, 16 * 1024);
    assert_eq!(EXCERPT_TOTAL_BYTES, 32 * 1024);
    const {
        assert!(READ_ARTIFACT_LIVE_ENABLED);
    }

    let payload = format!(
        "HEAD_START\n{}\nMID_SENTINEL\n{}\nTAIL_END",
        "H".repeat(20 * 1024),
        "T".repeat(20 * 1024)
    );
    let id = sha256_hex(payload.as_bytes());
    let excerpt = build_head_tail_excerpt(&id, &payload);
    assert!(excerpt.truncated);
    assert_eq!(
        excerpt.original_bytes,
        u64::try_from(payload.len()).unwrap_or(u64::MAX)
    );
    assert!(excerpt.content.len() <= EXCERPT_TOTAL_BYTES);
    assert!(excerpt.content.len() > 24 * 1024);
    let marker = format!(
        "[artifact truncated: original_bytes={}, truncated=true, artifact_id={id}]",
        payload.len()
    );
    let marker_pos = excerpt
        .content
        .find(&marker)
        .ok_or_else(|| "missing truncation marker".to_owned())?;
    let head_len = marker_pos;
    let tail_len = excerpt.content.len() - (marker_pos + marker.len());
    assert!(head_len <= EXCERPT_HEAD_BYTES && head_len > 12 * 1024);
    assert!(tail_len <= EXCERPT_TAIL_BYTES && tail_len > 12 * 1024);
    assert!(excerpt.content.contains("HEAD_START"));
    assert!(excerpt.content.contains("TAIL_END"));
    assert!(!excerpt.content.contains("MID_SENTINEL"));
    Ok(())
}

#[test]
fn imp18_artifact_store_put_and_read_scrub_extra_secrets() -> Result<(), String> {
    let tmp = TempDirGuard::new("imp18_extra")?;
    let data_dir = tmp.path();
    let store = ArtifactStore::open(data_dir).map_err(|e| e.to_string())?;
    let scope = ArtifactScope::new("ws-18", "sess-18", "main");
    let unregistered = "unregistered-session-token-9f8e7d6c5b";
    let extra = vec![unregistered.to_owned()];
    let raw = format!("before {unregistered} after");
    let expected_scrubbed = crate::secrets::scrub_text_with_registry(&raw, &extra);
    assert!(!expected_scrubbed.contains(unregistered));

    let meta = store
        .put(
            &scope,
            "run-18",
            raw.as_bytes(),
            "text/plain",
            false,
            &extra,
        )
        .map_err(|e| e.to_string())?;
    assert_eq!(meta.artifact_id, sha256_hex(expected_scrubbed.as_bytes()));

    let blob_path = data_dir
        .join("artifacts")
        .join(&meta.artifact_id[..2])
        .join(&meta.artifact_id);
    let on_disk = std::fs::read_to_string(&blob_path).map_err(|e| e.to_string())?;
    assert!(!on_disk.contains(unregistered));

    // Also verify read_text_range scrubs an unregistered secret passed via extra_secrets even if
    // the secret was somehow present in raw bytes stored directly on disk.
    let raw_id = sha256_hex(raw.as_bytes());
    let raw_shard = data_dir.join("artifacts").join(&raw_id[..2]);
    std::fs::create_dir_all(&raw_shard).map_err(|e| e.to_string())?;
    std::fs::write(raw_shard.join(&raw_id), raw.as_bytes()).map_err(|e| e.to_string())?;
    let index_path = data_dir.join("artifacts").join("index.json");
    let mut index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&index_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut cloned = index["entries"][&meta.artifact_id][0].clone();
    cloned["artifact_id"] = serde_json::Value::String(raw_id.clone());
    cloned["byte_len"] = serde_json::json!(raw.len());
    index["entries"][&raw_id] = serde_json::json!([cloned]);
    std::fs::write(
        &index_path,
        serde_json::to_vec(&index).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    let cancel = CancelHandle::new();
    let res = store
        .read_text_range(&scope, &raw_id, 0, 1024, &cancel.observer(), None, &extra)
        .map_err(|e| e.to_string())?;
    assert!(!res.content.contains(unregistered));
    assert!(res.content.contains("[REDACTED]"));
    Ok(())
}
