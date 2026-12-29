mod reconcile;

use super::*;
use openagent_protocol::{
    AgentExecutionState, CheckpointId, EffortLevel, ExecutionEnv, MessageId, MessageRole,
    PermissionMode, Session, SessionCheckpoint, SessionId, SessionUsage,
};

pub(super) struct TempDirGuard(PathBuf);

impl TempDirGuard {
    pub(super) fn new(label: &str) -> Result<Self, String> {
        let dir = std::env::temp_dir().join(format!(
            "openagent_store_test_{}_{}_{label}",
            std::process::id(),
            new_id("tmp")
        ));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(Self(dir))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn sample_session(id: &str, title: &str) -> Session {
    Session {
        id: SessionId::new(id),
        title: title.to_owned(),
        workspace_id: None,
        workspace_path: None,
        branch: None,
        env: ExecutionEnv::Local,
        model: "test-model".to_owned(),
        provider_id: None,
        permission_mode: PermissionMode::Ask,
        effort: EffortLevel::Medium,
        pinned: false,
        archived: false,
        updated_at: 1,
        total_tokens: 0,
        total_cost_usd: 0.0,
        plan: Vec::new(),
        last_state: AgentExecutionState::Idle,
        usage: SessionUsage::default(),
        runs: Vec::new(),
        applied_run_ids: Vec::new(),
        subagents: Vec::new(),
    }
}

#[test]
fn validate_session_id_rejects_unsafe_and_accepts_valid() {
    for bad in [
        "",
        "   ",
        "../x",
        "..",
        "a/b",
        "a\\b",
        "C:\\foo",
        "a\0b",
        "a\nb",
        "a\tb",
        ".hidden",
        "trailing.",
        " leading",
        "trailing ",
    ] {
        assert!(
            validate_session_id(bad).is_err(),
            "expected invalid session ID to be rejected: {bad:?}"
        );
    }

    for good in ["sess_abc123", "session-1.2", "s1"] {
        assert!(
            validate_session_id(good).is_ok(),
            "expected valid session ID to be accepted: {good:?}"
        );
    }
}

// `atomic_write_file` always emits lowercase `.tmp` suffixes, so the
// case-sensitive suffix check below is intentional.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
#[test]
fn atomic_write_file_writes_valid_json_without_leftover_tmp() -> Result<(), String> {
    let dir = TempDirGuard::new("atomic")?;
    let target = dir.path().join("store.json");
    let payload =
        serde_json::to_vec_pretty(&PersistedData::default()).map_err(|e| e.to_string())?;

    atomic_write_file(&target, &payload)?;

    let written = std::fs::read_to_string(&target).map_err(|e| e.to_string())?;
    let _parsed: PersistedData = serde_json::from_str(&written).map_err(|e| e.to_string())?;

    let entries = std::fs::read_dir(dir.path()).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".tmp"), "leftover temp file found: {name}");
    }
    Ok(())
}

#[test]
fn legacy_store_without_extension_fields_deserializes_and_roundtrips() -> Result<(), String> {
    use openagent_protocol::{
        CredentialSpec, InstalledPlugin, PluginPermissionPolicy, PluginSource, ToolApprovalDefault,
    };
    let legacy = r#"{
        "mcpServers": [
            {
                "id": "mcp_old",
                "name": "Legacy MCP",
                "transport": "stdio",
                "command": "node",
                "args": ["srv.js"],
                "enabled": true
            }
        ],
        "disabledSkills": ["old-skill"],
        "activeSkills": [],
        "hooks": [
            {
                "id": "h_old",
                "name": "Old Hook",
                "trigger": "post_tool_use",
                "command": "echo hi",
                "enabled": true
            }
        ]
    }"#;
    let mut parsed: PersistedData = serde_json::from_str(legacy).map_err(|e| e.to_string())?;
    assert_eq!(parsed.mcp_servers.len(), 1);
    assert_eq!(
        parsed.mcp_servers[0].default_policy,
        ToolApprovalDefault::Ask
    );
    assert!(parsed.mcp_servers[0].plugin_id.is_none());
    assert_eq!(
        parsed.installed_plugins,
        [] as [openagent_protocol::InstalledPlugin; 0]
    );
    assert!(parsed.plugin_permissions.is_empty());
    assert!(parsed.hooks[0].plugin_id.is_none());

    parsed.installed_plugins.push(InstalledPlugin {
        id: "github".to_owned(),
        name: "GitHub".to_owned(),
        version: "1.0.0".to_owned(),
        description: "GitHub integration".to_owned(),
        category: "GitHub".to_owned(),
        author: "OpenAgent".to_owned(),
        license: "MIT".to_owned(),
        repository: String::new(),
        source: PluginSource::Catalog {
            catalog_id: "github".to_owned(),
        },
        install_path: "/plugins/github".to_owned(),
        enabled: true,
        installed_at: 100,
        updated_at: 100,
        mcp_server_ids: vec!["github__api".to_owned()],
        skill_ids: Vec::new(),
        hook_ids: Vec::new(),
        credentials: vec![CredentialSpec {
            env_var: "GITHUB_PERSONAL_ACCESS_TOKEN".to_owned(),
            label: "GitHub Token".to_owned(),
            description: "PAT".to_owned(),
            required: true,
            secret: true,
        }],
    });
    parsed.plugin_permissions.insert(
        "github".to_owned(),
        PluginPermissionPolicy {
            default_mcp_policy: ToolApprovalDefault::Ask,
            allowed_tools: vec!["list_issues".to_owned()],
            denied_tools: Vec::new(),
            allow_network: true,
            allow_shell_hooks: false,
        },
    );
    let encoded = serde_json::to_string(&parsed).map_err(|e| e.to_string())?;
    let redecoded: PersistedData = serde_json::from_str(&encoded).map_err(|e| e.to_string())?;
    assert_eq!(redecoded.installed_plugins.len(), 1);
    assert_eq!(redecoded.installed_plugins[0].id, "github");
    assert_eq!(
        redecoded.plugin_permissions["github"].allowed_tools,
        vec!["list_issues".to_owned()]
    );
    Ok(())
}

#[test]
fn delete_session_with_files_removes_dir_and_blocks_traversal() -> Result<(), String> {
    let root = TempDirGuard::new("delete")?;
    let data_dir = root.path().join("data");
    let outside_dir = root.path().join("outside_keep");
    std::fs::create_dir_all(&outside_dir).map_err(|e| e.to_string())?;
    let keep_file = outside_dir.join("keep.txt");
    std::fs::write(&keep_file, "safe").map_err(|e| e.to_string())?;

    let mut store = LocalStore::open(data_dir.clone());
    store
        .data_mut()
        .sessions
        .push(sample_session("sess_ok", "OK"));
    store.set_messages(
        "sess_ok",
        vec![ChatMessage {
            id: MessageId::new("msg_1"),
            session_id: SessionId::new("sess_ok"),
            role: MessageRole::User,
            content: "hello".to_owned(),
            reasoning: None,
            tool_calls: Vec::new(),
            plan: Vec::new(),
            created_at: 1,
            model: None,
            error: None,
            is_streaming: false,
        }],
    )?;
    store.add_checkpoint_with_snapshot(
        SessionCheckpoint {
            id: CheckpointId::new("cp_1"),
            session_id: SessionId::new("sess_ok"),
            label: "snap".to_owned(),
            created_at: 1,
            git_head: None,
            dirty_files: 0,
            messages: Vec::new(),
            plan: Vec::new(),
            transcript_snapshot: None,
            session_usage: SessionUsage::default(),
        },
        Some("[]".to_owned()),
        SessionUsage::default(),
    )?;

    let sess_dir = data_dir.join("freehand").join("sess_ok");
    std::fs::create_dir_all(&sess_dir).map_err(|e| e.to_string())?;
    std::fs::write(sess_dir.join("transcript.json"), "[]").map_err(|e| e.to_string())?;

    assert!(store.delete_session_with_files("../outside_keep").is_err());
    assert!(store.delete_session_with_files("a/b").is_err());
    assert!(store.delete_session_with_files("a\\b").is_err());
    assert!(keep_file.exists());

    let removed = store.delete_session_with_files("sess_ok")?;
    assert!(removed);
    assert!(!sess_dir.exists());
    assert_eq!(
        store.data().sessions,
        [] as [openagent_protocol::Session; 0]
    );
    assert_eq!(
        store.messages_for("sess_ok"),
        [] as [openagent_protocol::ChatMessage; 0]
    );
    assert_eq!(
        store.checkpoints_for("sess_ok"),
        [] as [openagent_protocol::SessionCheckpoint; 0]
    );
    assert!(keep_file.exists());
    Ok(())
}

#[allow(clippy::case_sensitive_file_extension_comparisons)]
#[cfg(windows)]
#[test]
fn atomic_write_retries_transient_sharing_violation_without_unlinking_tmp() -> Result<(), String> {
    use std::time::Duration;

    let dir = TempDirGuard::new("retry_rename")?;
    let target = dir.path().join("store.json");
    let payload = br#"{"ok":true}"#;

    // Fails twice with Windows ERROR_SHARING_VIOLATION (32), succeeds on attempt 3.
    let mut attempts = 0usize;
    let mut sleeps: Vec<Duration> = Vec::new();
    let mut tmp_seen = Vec::new();
    files::atomic_write_file_with_rename(
        &target,
        payload,
        |src, dst| {
            attempts += 1;
            tmp_seen.push(src.exists());
            if attempts <= 2 {
                return Err(std::io::Error::from_raw_os_error(32));
            }
            std::fs::rename(src, dst)
        },
        |d| sleeps.push(d),
    )?;
    assert_eq!(attempts, 3, "expected 2 retries after error 32");
    assert_eq!(
        tmp_seen,
        vec![true, true, true],
        "temp file must stay on disk across transient retries"
    );
    assert_eq!(sleeps.len(), 2);
    assert!(
        (5..=9).contains(&sleeps[0].as_millis()),
        "first backoff out of range: {:?}",
        sleeps[0]
    );
    assert!(
        (15..=19).contains(&sleeps[1].as_millis()),
        "second backoff out of range: {:?}",
        sleeps[1]
    );
    assert_eq!(std::fs::read(&target).map_err(|e| e.to_string())?, payload);

    // ERROR_ACCESS_DENIED (5) and ERROR_LOCK_VIOLATION (33) must also retry.
    for code in [5, 33] {
        let mut tries = 0usize;
        let mut code_sleeps = Vec::new();
        files::atomic_write_file_with_rename(
            &target,
            payload,
            |src, dst| {
                tries += 1;
                assert!(
                    src.exists(),
                    "temp file missing before retry for error {code}"
                );
                if tries == 1 {
                    return Err(std::io::Error::from_raw_os_error(code));
                }
                std::fs::rename(src, dst)
            },
            |d| code_sleeps.push(d),
        )?;
        assert_eq!(tries, 2, "expected retry for Windows OS error {code}");
        assert_eq!(code_sleeps.len(), 1);
    }

    // Exhausted retries must execute 6 attempts (5 backoff sleeps: 5/15/30/60/120 ms + jitter)
    // and unlink temp file only after the final failure.
    let mut exhausted_tries = 0usize;
    let mut exhausted_sleeps: Vec<Duration> = Vec::new();
    let mut exhausted_tmp_seen = Vec::new();
    let exhausted_res = files::atomic_write_file_with_rename(
        &target,
        b"exhausted",
        |src, _dst| {
            exhausted_tries += 1;
            exhausted_tmp_seen.push(src.exists());
            Err(std::io::Error::from_raw_os_error(32))
        },
        |d| exhausted_sleeps.push(d),
    );
    assert!(exhausted_res.is_err());
    assert_eq!(exhausted_tries, 6);
    assert_eq!(exhausted_tmp_seen, vec![true; 6]);
    assert_eq!(exhausted_sleeps.len(), 5);
    for (sleep, base) in exhausted_sleeps.iter().zip([5u128, 15, 30, 60, 120]) {
        assert!(
            (base..=base + 4).contains(&sleep.as_millis()),
            "backoff {sleep:?} outside [{base}, {}]",
            base + 4
        );
    }

    // Non-transient errors must fail IMMEDIATELY without sleeping and clean up temp file.
    for err_kind in [
        std::io::ErrorKind::NotFound,
        std::io::ErrorKind::PermissionDenied,
        std::io::ErrorKind::InvalidInput,
    ] {
        let mut tries = 0usize;
        let mut nt_sleeps = Vec::new();
        let res = files::atomic_write_file_with_rename(
            &target,
            b"bad",
            |_src, _dst| {
                tries += 1;
                Err(std::io::Error::new(err_kind, "non-transient"))
            },
            |d| nt_sleeps.push(d),
        );
        assert!(res.is_err(), "expected error for {err_kind:?}");
        assert_eq!(tries, 1, "non-transient {err_kind:?} must not retry");
        assert!(
            nt_sleeps.is_empty(),
            "non-transient {err_kind:?} must not sleep"
        );
    }

    for entry in std::fs::read_dir(dir.path()).map_err(|e| e.to_string())? {
        let name = entry
            .map_err(|e| e.to_string())?
            .file_name()
            .to_string_lossy()
            .into_owned();
        assert!(!name.ends_with(".tmp"), "leftover temp file found: {name}");
    }
    Ok(())
}

#[allow(clippy::case_sensitive_file_extension_comparisons)]
#[test]
fn corrupt_backup_uses_atomic_temp_and_rename() -> Result<(), String> {
    let dir = TempDirGuard::new("corrupt_backup_atomic")?;
    let corrupt_src = dir.path().join(STORE_FILE);
    std::fs::write(&corrupt_src, b"{not-valid-json").map_err(|e| e.to_string())?;

    let mut rename_called = false;
    let err = files::backup_corrupt_store_with_rename(
        dir.path(),
        &corrupt_src,
        |src, _dst| {
            rename_called = true;
            assert!(src.exists(), "expected staged temp file before rename");
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "injected rename failure",
            ))
        },
        |_| {},
    );
    assert!(
        rename_called,
        "backup_corrupt_store must use atomic temp+rename"
    );
    assert!(err.is_err(), "injected rename failure must propagate");
    for entry in std::fs::read_dir(dir.path()).map_err(|e| e.to_string())? {
        let name = entry
            .map_err(|e| e.to_string())?
            .file_name()
            .to_string_lossy()
            .into_owned();
        assert!(
            !name.starts_with("store.corrupt."),
            "partial or un-renamed corrupt backup left behind: {name}"
        );
        assert!(!name.ends_with(".tmp"), "leftover temp file found: {name}");
    }
    assert_eq!(
        std::fs::read(&corrupt_src).map_err(|e| e.to_string())?,
        b"{not-valid-json"
    );
    Ok(())
}

#[test]
fn imp32c_set_messages_rolls_back_on_save_error() -> Result<(), String> {
    let dir = TempDirGuard::new("set-messages-rollback")?;
    let mut store = LocalStore::open(dir.path().to_path_buf());
    let original = vec![openagent_protocol::ChatMessage {
        id: MessageId::new("m-orig"),
        session_id: SessionId::new("s-existing"),
        role: MessageRole::User,
        content: "original".to_owned(),
        reasoning: None,
        tool_calls: Vec::new(),
        plan: Vec::new(),
        created_at: 1,
        model: None,
        error: None,
        is_streaming: false,
    }];
    store.set_messages("s-existing", original.clone())?;

    // Replace store.json with a directory so subsequent save() fails on rename.
    let db_path = store.db_path().to_path_buf();
    std::fs::remove_file(&db_path).map_err(|e| e.to_string())?;
    std::fs::create_dir(&db_path).map_err(|e| e.to_string())?;

    let replacement = vec![openagent_protocol::ChatMessage {
        id: MessageId::new("m-bad"),
        session_id: SessionId::new("s-existing"),
        role: MessageRole::Assistant,
        content: "must rollback".to_owned(),
        reasoning: None,
        tool_calls: Vec::new(),
        plan: Vec::new(),
        created_at: 2,
        model: None,
        error: None,
        is_streaming: false,
    }];
    assert!(store.set_messages("s-existing", replacement).is_err());
    assert_eq!(
        store.messages_for("s-existing"),
        original,
        "set_messages must restore previous messages when save() fails"
    );

    let brand_new = vec![openagent_protocol::ChatMessage {
        id: MessageId::new("m-new"),
        session_id: SessionId::new("s-new"),
        role: MessageRole::User,
        content: "must remove".to_owned(),
        reasoning: None,
        tool_calls: Vec::new(),
        plan: Vec::new(),
        created_at: 3,
        model: None,
        error: None,
        is_streaming: false,
    }];
    assert!(store.set_messages("s-new", brand_new).is_err());
    assert!(
        !store.data().messages.contains_key("s-new"),
        "set_messages must remove newly inserted key when save() fails"
    );
    Ok(())
}

#[test]
fn add_checkpoint_rolls_back_in_memory_state_on_save_error() -> Result<(), String> {
    let dir = TempDirGuard::new("add-cp-rollback")?;
    let mut store = LocalStore::open(dir.path().to_path_buf());
    let orig_cp = SessionCheckpoint {
        id: CheckpointId::new("cp-orig"),
        session_id: SessionId::new("s-cp"),
        label: "orig".to_owned(),
        created_at: 1,
        git_head: None,
        dirty_files: 0,
        messages: Vec::new(),
        plan: Vec::new(),
        transcript_snapshot: None,
        session_usage: SessionUsage::default(),
    };
    store.add_checkpoint(orig_cp.clone())?;

    // Replace store.json with a directory so subsequent save() fails on rename.
    let db_path = store.db_path().to_path_buf();
    std::fs::remove_file(&db_path).map_err(|e| e.to_string())?;
    std::fs::create_dir(&db_path).map_err(|e| e.to_string())?;

    let bad_cp = SessionCheckpoint {
        id: CheckpointId::new("cp-bad"),
        ..orig_cp.clone()
    };
    assert!(store.add_checkpoint(bad_cp).is_err());
    assert_eq!(
        store.checkpoints_for("s-cp"),
        vec![orig_cp],
        "add_checkpoint must restore previous checkpoints when save() fails"
    );
    Ok(())
}
