use super::super::{LocalStore, PersistedData, STORE_FILE};
use super::{TempDirGuard, sample_session};
use openagent_protocol::policy::WorkspaceTrust;
use openagent_protocol::{
    AgentExecutionState, RunUsage, SessionId, SubagentId, SubagentRecord, SubagentStatus,
};

#[test]
fn reconcile_on_startup_marks_interrupted_cancels_subagents_syncs_totals_and_warns_orphans()
-> Result<(), String> {
    let root = TempDirGuard::new("reconcile")?;
    let data_dir = root.path().join("data");
    let orphan_dir = data_dir.join("freehand").join("orphan_sess");
    std::fs::create_dir_all(&orphan_dir).map_err(|e| e.to_string())?;

    let mut store = LocalStore::open(data_dir);

    let mut active = sample_session("sess_active", "Active");
    active.last_state = AgentExecutionState::Streaming;
    active.usage.apply_run(&RunUsage {
        run_id: "run_1".to_owned(),
        turns: 2,
        input_tokens: 100,
        cached_tokens: 20,
        output_tokens: 50,
        last_context_tokens: 120,
        cost_usd: 0.75,
        elapsed_secs: 5,
        estimated: false,
        subagent_input_tokens: 0,
        subagent_cached_tokens: 0,
        subagent_output_tokens: 0,
        subagent_cost_usd: 0.0,
    });
    active.total_tokens = 1;
    active.total_cost_usd = 0.01;
    active.subagents.push(SubagentRecord {
        id: SubagentId::new("sub_run"),
        session_id: SessionId::new("sess_active"),
        role: "Runner".to_owned(),
        task: "work".to_owned(),
        status: SubagentStatus::Running,
        activity: "thinking".to_owned(),
        output: None,
        error: None,
        started_at: 1,
        duration_ms: None,
        tokens_used: 0,
        tool_calls_count: 0,
    });
    active.subagents.push(SubagentRecord {
        id: SubagentId::new("sub_done"),
        session_id: SessionId::new("sess_active"),
        role: "Done".to_owned(),
        task: "finished".to_owned(),
        status: SubagentStatus::Completed,
        activity: "done".to_owned(),
        output: Some("ok".to_owned()),
        error: None,
        started_at: 1,
        duration_ms: Some(10),
        tokens_used: 5,
        tool_calls_count: 1,
    });

    let mut legacy = sample_session("sess_legacy", "Legacy");
    legacy.total_tokens = 420;
    legacy.total_cost_usd = 0.25;

    store.data_mut().sessions.push(active);
    store.data_mut().sessions.push(legacy);
    store.save()?;

    let warnings = store.reconcile_on_startup();
    assert!(
        warnings.iter().any(|w| w.contains("orphan_sess")),
        "expected orphan warning in {warnings:?}"
    );
    assert!(orphan_dir.exists());

    let s_active = store
        .data()
        .sessions
        .iter()
        .find(|s| s.id.as_str() == "sess_active")
        .ok_or_else(|| "missing sess_active".to_owned())?;
    assert_eq!(s_active.last_state, AgentExecutionState::Interrupted);
    assert_eq!(s_active.total_tokens, 150);
    assert!((s_active.total_cost_usd - 0.75).abs() < f64::EPSILON);
    assert_eq!(s_active.subagents[0].status, SubagentStatus::Cancelled);
    assert_eq!(
        s_active.subagents[0].error.as_deref(),
        Some("Interrupted by restart")
    );
    assert_eq!(s_active.subagents[1].status, SubagentStatus::Completed);

    let s_legacy = store
        .data()
        .sessions
        .iter()
        .find(|s| s.id.as_str() == "sess_legacy")
        .ok_or_else(|| "missing sess_legacy".to_owned())?;
    assert_eq!(s_legacy.usage.total_tokens, 420);
    assert!((s_legacy.usage.total_cost_usd - 0.25).abs() < f64::EPSILON);
    assert!(store.data().usage.total_sessions >= 2);
    Ok(())
}

// The corrupt-store backup writer always emits lowercase `.json`
// suffixes, so the case-sensitive suffix check below is intentional.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
#[test]
fn open_backs_up_corrupt_store_and_records_warning() -> Result<(), String> {
    let root = TempDirGuard::new("corrupt")?;
    let store_path = root.path().join(STORE_FILE);
    std::fs::write(&store_path, "{ not valid json").map_err(|e| e.to_string())?;

    let mut store = LocalStore::open(root.path().to_path_buf());
    let warnings = store.take_startup_warnings();
    assert_eq!(warnings.len(), 1);
    assert_eq!(
        store.take_startup_warnings(),
        [] as [std::string::String; 0]
    );

    let mut found_backup = false;
    let entries = std::fs::read_dir(root.path()).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("store.corrupt.") && name.ends_with(".json") {
            found_backup = true;
        }
    }
    assert!(found_backup, "expected store.corrupt.*.json backup file");
    Ok(())
}

#[test]
fn session_crud_updates_and_rejects_empty_title() -> Result<(), String> {
    let root = TempDirGuard::new("crud")?;
    let mut store = LocalStore::open(root.path().to_path_buf());
    store
        .data_mut()
        .sessions
        .push(sample_session("sess_crud", "Initial"));
    store.save()?;

    assert!(store.rename_session("sess_crud", "   ").is_err());
    assert!(store.rename_session("sess_crud", "  Renamed  ")?);
    assert!(store.toggle_pin_session("sess_crud")?);
    assert!(store.toggle_archive_session("sess_crud")?);
    assert!(!store.rename_session("sess_missing", "Nope")?);

    let reopened = LocalStore::open(root.path().to_path_buf());
    let sess = reopened
        .data()
        .sessions
        .first()
        .ok_or_else(|| "missing session after reopen".to_owned())?;
    assert_eq!(sess.title, "Renamed");
    assert!(sess.pinned);
    assert!(sess.archived);
    Ok(())
}

#[test]
fn workspace_trust_round_trips_through_local_store() -> Result<(), String> {
    let root = TempDirGuard::new("trust_roundtrip")?;
    let data_dir = root.path().to_path_buf();
    let mut store = LocalStore::open(data_dir.clone());
    let path = std::env::temp_dir()
        .join("openagent_trust_store_test")
        .join(format!("ws_{}", std::process::id()));
    let workspace_root = openagent_protocol::policy::WorkspaceRoot::new(&path)?;
    let key = workspace_root.as_str().to_owned();
    store.data_mut().workspace_trust.insert(
        key.clone(),
        WorkspaceTrust::trusted_with_note(1234, "manual grant"),
    );
    store.save()?;

    let saved = std::fs::read_to_string(root.path().join(STORE_FILE)).map_err(|e| e.to_string())?;
    assert!(
        saved.contains("\"workspaceTrust\""),
        "expected camelCase workspaceTrust field on disk"
    );

    let reopened = LocalStore::open(data_dir);
    assert_eq!(reopened.startup_warnings(), [] as [std::string::String; 0]);
    let record = reopened
        .data()
        .workspace_trust
        .get(&key)
        .ok_or_else(|| "missing trust record after reopen".to_owned())?;
    assert!(record.is_trusted());
    match record {
        WorkspaceTrust::Trusted {
            granted_at_ms,
            note,
        } => {
            assert_eq!(*granted_at_ms, 1234);
            assert_eq!(note.as_deref(), Some("manual grant"));
        }
        WorkspaceTrust::Untrusted => return Err("expected a trusted record".to_owned()),
    }
    Ok(())
}

#[test]
fn legacy_store_without_workspace_trust_loads_empty() -> Result<(), String> {
    let legacy = r#"{"allowRules": ["bash:cargo*"], "sessions": []}"#;
    let parsed: PersistedData = serde_json::from_str(legacy).map_err(|e| e.to_string())?;
    assert!(parsed.workspace_trust.is_empty());

    let root = TempDirGuard::new("legacy_trust")?;
    std::fs::write(root.path().join(STORE_FILE), legacy).map_err(|e| e.to_string())?;
    let store = LocalStore::open(root.path().to_path_buf());
    assert_eq!(store.startup_warnings(), [] as [std::string::String; 0]);
    assert!(store.data().workspace_trust.is_empty());
    Ok(())
}

#[test]
fn corrupt_workspace_trust_entry_fails_closed() -> Result<(), String> {
    let root = TempDirGuard::new("corrupt_trust")?;
    let corrupt = r#"{"workspaceTrust": {"C:\\repo": {"level": "not-a-level"}}}"#;
    std::fs::write(root.path().join(STORE_FILE), corrupt).map_err(|e| e.to_string())?;

    let store = LocalStore::open(root.path().to_path_buf());
    assert!(
        !store.startup_warnings().is_empty(),
        "corrupt trust entry must record a startup warning"
    );
    assert!(
        store.data().workspace_trust.is_empty(),
        "corrupt trust entries must not load any record"
    );
    Ok(())
}
