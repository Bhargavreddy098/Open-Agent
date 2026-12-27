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
