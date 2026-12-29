//! Unit tests for provider catalog merging, pruning, and model routing.

mod phase4_lifecycle;
mod r7_lifecycle;
mod run_state;

use super::catalog::{
    merge_provider_models, prune_models_for_deleted_provider, resolve_model_with_fallback,
    resolve_provider_for_model,
};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AgentExecutionState, AuthHeaderMode, CredentialSource, EffortLevel, ExecutionEnv,
    ModelCapabilities, ModelConfig, PermissionMode, ProviderConnection, ProviderId, Session,
    SessionId, SessionUsage,
};

fn test_provider(id: &str, name: &str, base_url: &str) -> ProviderConnection {
    ProviderConnection {
        id: ProviderId::new(id),
        connection_id: Some(id.to_owned()),
        name: name.to_owned(),
        base_url: base_url.to_owned(),
        api_kind: ApiKind::OpenAiChatCompletions,
        provider_preset: None,
        source_kind: openagent_protocol::ProviderSourceKind::Byok,
        auth_header_mode: AuthHeaderMode::Bearer,
        enabled: true,
        has_api_key: false,
        masked_api_key: None,
        credential_source: CredentialSource::None,
    }
}

fn test_model(id: &str, provider: &str) -> ModelConfig {
    ModelConfig {
        id: id.to_owned(),
        name: id.to_owned(),
        provider: provider.to_owned(),
        provider_id: ProviderId::new(provider),
        context_length: Some(128_000),
        max_output_tokens: None,
        context_limit_override: None,
        capabilities: ModelCapabilities::default(),
        pricing: None,
        is_favorite: false,
    }
}

fn test_session(id: &str, model: &str) -> Session {
    Session {
        id: SessionId::new(id),
        title: id.to_owned(),
        workspace_id: None,
        workspace_path: None,
        branch: None,
        env: ExecutionEnv::Local,
        model: model.to_owned(),
        provider_id: None,
        permission_mode: PermissionMode::default(),
        effort: EffortLevel::default(),
        pinned: false,
        archived: false,
        updated_at: 0,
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
fn merge_provider_models_preserves_other_providers() {
    let openrouter = test_provider("prov-or", "OpenRouter", "https://openrouter.ai/api/v1");
    let bifrost = test_provider("prov-bf", "Bifrost", "http://localhost:8080/v1");
    let mut catalog = vec![
        test_model("deepseek/r1", "OpenRouter"),
        test_model("old-model", "OpenRouter"),
        test_model("gpt-4o", "Bifrost"),
    ];

    let loaded = merge_provider_models(
        &mut catalog,
        &openrouter,
        false,
        vec![test_model("deepseek/v3", "OpenRouter")],
    );

    assert_eq!(loaded, 1);
    assert_eq!(catalog.len(), 2);
    assert!(
        catalog
            .iter()
            .any(|m| m.id == "gpt-4o" && m.provider == bifrost.name)
    );
    assert!(
        catalog
            .iter()
            .any(|m| m.id == "deepseek/v3" && m.provider == openrouter.name)
    );
    assert!(!catalog.iter().any(|m| m.id == "old-model"));
}

#[test]
fn merge_provider_models_same_name_preserves_distinct_ids() {
    let p1 = test_provider("prov-1", "Gateway", "https://one.example/v1");
    let mut catalog = vec![
        test_model("model-a", "Gateway"),
        test_model("model-b", "Gateway"),
    ];

    merge_provider_models(
        &mut catalog,
        &p1,
        true,
        vec![test_model("model-a", "Gateway")],
    );

    assert_eq!(catalog.len(), 2);
    assert!(catalog.iter().any(|m| m.id == "model-a"));
    assert!(catalog.iter().any(|m| m.id == "model-b"));
}

#[test]
fn prune_models_removes_deleted_provider_and_counts_affected_sessions() {
    let openrouter = test_provider("prov-or", "OpenRouter", "https://openrouter.ai/api/v1");
    let mut catalog = vec![
        test_model("deepseek/r1", "OpenRouter"),
        test_model("shared-model", "OpenRouter"),
        test_model("shared-model", "Bifrost"),
        test_model("gpt-4o", "Bifrost"),
    ];
    let sessions = vec![
        test_session("s1", "deepseek/r1"),
        test_session("s2", "shared-model"),
        test_session("s3", ""),
        test_session("s4", "gpt-4o"),
    ];

    let summary = prune_models_for_deleted_provider(
        &mut catalog,
        &openrouter,
        false,
        &sessions,
        "deepseek/r1",
    );

    assert_eq!(summary.removed_models, 2);
    assert!(summary.default_orphaned);
    assert_eq!(summary.affected_sessions, 2);
    assert_eq!(catalog.len(), 2);
    assert!(catalog.iter().all(|m| m.provider == "Bifrost"));
}

#[test]
fn prune_models_keeps_same_name_provider_entries() {
    let p1 = test_provider("prov-1", "Gateway", "https://one.example/v1");
    let mut catalog = vec![
        test_model("id-keyed", "prov-1"),
        test_model("shared-name-model", "Gateway"),
    ];
    let sessions = vec![test_session("s1", "id-keyed")];

    let summary =
        prune_models_for_deleted_provider(&mut catalog, &p1, true, &sessions, "shared-name-model");

    assert_eq!(summary.removed_models, 1);
    assert!(!summary.default_orphaned);
    assert_eq!(summary.affected_sessions, 1);
    assert_eq!(catalog.len(), 1);
    assert_eq!(catalog[0].id, "shared-name-model");
}

#[test]
fn resolve_model_falls_back_when_removed_from_catalog() {
    let catalog = vec![test_model("gpt-4o", "Bifrost")];

    assert_eq!(
        resolve_model_with_fallback(&catalog, "deepseek/r1", "gpt-4o"),
        "gpt-4o"
    );
    assert_eq!(
        resolve_model_with_fallback(&catalog, "deepseek/r1", "removed-default"),
        "gpt-4o"
    );
    assert_eq!(
        resolve_model_with_fallback(&[], "manual-model", "default-model"),
        "manual-model"
    );
    assert_eq!(
        resolve_model_with_fallback(&catalog, "gpt-4o", "other"),
        "gpt-4o"
    );
}

#[test]
fn resolve_provider_matches_model_owner_not_first_provider() {
    let providers = vec![
        test_provider("prov-bf", "Bifrost", "http://localhost:8080/v1"),
        test_provider("prov-or", "OpenRouter", "https://openrouter.ai/api/v1"),
    ];
    let catalog = vec![
        test_model("gpt-4o", "Bifrost"),
        test_model("deepseek/r1", "OpenRouter"),
    ];

    let resolved = resolve_provider_for_model(&providers, &catalog, "deepseek/r1", None);
    assert!(resolved.is_some());
    if let Some(resolved) = resolved {
        assert_eq!(resolved.provider.id.as_str(), "prov-or");
        assert!(resolved.fallback_notice.is_none());
    }
}

#[test]
fn resolve_provider_prefers_session_binding_and_skips_disabled() {
    let mut disabled = test_provider("prov-dis", "Disabled", "http://127.0.0.1:9999/v1");
    disabled.enabled = false;
    let bf = test_provider("prov-bf", "Bifrost", "http://127.0.0.1:8080/v1");
    let or = test_provider("prov-or", "OpenRouter", "https://openrouter.ai/api/v1");
    let providers = vec![disabled, bf, or];
    let mut m_bf = test_model("shared", "Bifrost");
    m_bf.provider_id = ProviderId::new("prov-bf");
    let mut m_or = test_model("shared", "OpenRouter");
    m_or.provider_id = ProviderId::new("prov-or");
    let catalog = vec![m_bf, m_or];

    let pinned = resolve_provider_for_model(
        &providers,
        &catalog,
        "shared",
        Some(&ProviderId::new("prov-or")),
    );
    assert_eq!(
        pinned.as_ref().map(|r| r.provider.id.as_str()),
        Some("prov-or")
    );
    assert!(pinned.is_some_and(|r| r.fallback_notice.is_none()));

    let fallback = resolve_provider_for_model(
        &providers,
        &catalog,
        "unknown-model",
        Some(&ProviderId::new("prov-dis")),
    );
    assert_eq!(
        fallback.as_ref().map(|r| r.provider.id.as_str()),
        Some("prov-bf")
    );
}

#[test]
fn resolve_provider_falls_back_with_notice_when_owner_missing() {
    let providers = vec![test_provider(
        "prov-bf",
        "Bifrost",
        "http://localhost:8080/v1",
    )];
    let catalog = vec![test_model("deepseek/r1", "OpenRouter")];

    let resolved = resolve_provider_for_model(&providers, &catalog, "deepseek/r1", None);
    assert!(resolved.is_some());
    if let Some(resolved) = resolved {
        assert_eq!(resolved.provider.id.as_str(), "prov-bf");
        assert!(resolved.fallback_notice.is_some());
        if let Some(notice) = resolved.fallback_notice {
            assert!(notice.contains("OpenRouter"));
            assert!(notice.contains("deepseek/r1"));
            assert!(notice.contains("Bifrost"));
        }
    }
}

#[test]
fn resolve_provider_prefers_valid_entry_over_stale_duplicate() {
    let providers = vec![test_provider(
        "prov-bf",
        "Bifrost",
        "http://localhost:8080/v1",
    )];
    let catalog = vec![
        test_model("shared-model", "DeletedProvider"),
        test_model("shared-model", "Bifrost"),
    ];

    let resolved = resolve_provider_for_model(&providers, &catalog, "shared-model", None);
    assert!(resolved.is_some());
    if let Some(resolved) = resolved {
        assert_eq!(resolved.provider.id.as_str(), "prov-bf");
        assert!(resolved.fallback_notice.is_none());
    }
}

#[test]
fn self_hosted_bifrost_is_preserved_and_managed_sync_is_opt_in() {
    use super::providers::{
        is_managed_provider, managed_provider_connection, resolve_save_auth_mode,
        should_auto_sync_managed_backend,
    };
    use openagent_protocol::ProviderSourceKind;

    let managed = managed_provider_connection("http://127.0.0.1:8787/v1");
    assert!(is_managed_provider(&managed));
    assert_eq!(managed.id.as_str(), "managed");
    assert_eq!(managed.source_kind, ProviderSourceKind::ManagedBackend);
    assert_eq!(managed.auth_header_mode, AuthHeaderMode::Bearer);

    // Managed backend stays opt-in even if a stale "managed" record exists in store.json.
    assert!(!should_auto_sync_managed_backend(None));
    assert!(should_auto_sync_managed_backend(Some(
        "http://127.0.0.1:8787/v1"
    )));

    // SelfHostedGateway preserves BifrostVirtualKey auth mode; BYOK infers from ApiKind.
    assert_eq!(
        resolve_save_auth_mode(
            ProviderSourceKind::SelfHostedGateway,
            ApiKind::OpenAiChatCompletions,
            AuthHeaderMode::BifrostVirtualKey,
        ),
        AuthHeaderMode::BifrostVirtualKey
    );
    assert_eq!(
        resolve_save_auth_mode(
            ProviderSourceKind::Byok,
            ApiKind::AnthropicMessages,
            AuthHeaderMode::BifrostVirtualKey,
        ),
        AuthHeaderMode::ApiKeyHeader
    );
    assert_eq!(
        resolve_save_auth_mode(
            ProviderSourceKind::Byok,
            ApiKind::GeminiGenerateContent,
            AuthHeaderMode::Bearer,
        ),
        AuthHeaderMode::GoogleApiKeyHeader
    );
    assert_eq!(
        resolve_save_auth_mode(
            ProviderSourceKind::Byok,
            ApiKind::OpenAiChatCompletions,
            AuthHeaderMode::Bearer,
        ),
        AuthHeaderMode::Bearer
    );
}

#[test]
fn save_source_promotion_and_provider_warning_preservation() {
    use super::providers::{compose_provider_status, resolve_save_source_and_auth};
    use openagent_protocol::{ProviderSaveRequest, ProviderSourceKind};

    // Promote source_kind from preset BEFORE resolving auth_header_mode.
    let req = ProviderSaveRequest::new(
        "Bifrost (Local)",
        "http://127.0.0.1:8080/v1",
        ApiKind::OpenAiChatCompletions,
        AuthHeaderMode::BifrostVirtualKey,
    )
    .with_source_kind(ProviderSourceKind::Byok)
    .with_provider_preset("Self-hosted Bifrost");
    let (kind, mode) = resolve_save_source_and_auth(&req);
    assert_eq!(kind, ProviderSourceKind::SelfHostedGateway);
    assert_eq!(mode, AuthHeaderMode::BifrostVirtualKey);

    // Keychain warnings must remain visible synchronously and across async outcomes.
    let warn = Some("Key encryption warning: OS keychain locked");
    let fetching = compose_provider_status(warn, "Fetching models from Bifrost...");
    let ok = compose_provider_status(warn, "Loaded 187 models from Bifrost (187 total).");
    let ignored = compose_provider_status(warn, "Ignored 3 models for removed provider Bifrost.");
    let err = compose_provider_status(warn, "Failed to fetch models: HTTP 401");
    for msg in [&fetching, &ok, &ignored, &err] {
        assert!(msg.contains("Key encryption warning: OS keychain locked"));
    }
    assert!(fetching.contains("Fetching models from Bifrost..."));
    assert!(ok.contains("Loaded 187 models"));
    assert!(ignored.contains("Ignored 3 models"));
    assert!(err.contains("Failed to fetch models: HTTP 401"));
    assert_eq!(
        compose_provider_status(None, "Fetching models from Bifrost..."),
        "Fetching models from Bifrost..."
    );
}

#[test]
fn desktop_active_model_cfg_never_matches_wrong_provider() {
    use super::turn::lookup_model_for_provider;

    let mut model_a = test_model("shared-model", "Provider A");
    model_a.provider_id = ProviderId::new("prov-a");
    model_a.capabilities.reasoning = true;
    let models = vec![model_a];

    assert!(
        lookup_model_for_provider(&models, &ProviderId::new("prov-a"), "shared-model").is_some()
    );
    assert!(
        lookup_model_for_provider(&models, &ProviderId::new("prov-b"), "shared-model").is_none()
    );
}

#[test]
fn workspace_transition_updates_fields_before_bumping_policy_generation() {
    use super::workspace::apply_workspace_transition;
    use openagent_protocol::WorkspaceId;

    struct TransitionProbe {
        events: Vec<String>,
        active_ws: Option<String>,
        active_branch: Option<String>,
        changed_files: usize,
    }

    let mut probe = TransitionProbe {
        events: Vec::new(),
        active_ws: None,
        active_branch: None,
        changed_files: 0,
    };

    apply_workspace_transition(
        &mut probe,
        WorkspaceId::new("ws_2"),
        "repo-two".to_owned(),
        true,
        "feature/x".to_owned(),
        7,
        Some("main".to_owned()),
        |state, fields| {
            state.active_ws = fields.active_workspace_id.map(|id| id.as_str().to_owned());
            state.active_branch = fields.active_branch;
            state.changed_files = fields.changed_files;
            state.events.push("fields".to_owned());
        },
        |state| {
            assert_eq!(state.active_ws.as_deref(), Some("ws_2"));
            assert_eq!(state.active_branch.as_deref(), Some("feature/x"));
            assert_eq!(state.changed_files, 7);
            state.events.push("bump".to_owned());
        },
    );

    assert_eq!(probe.events, vec!["fields", "bump"]);
}

#[test]
fn stream_reasoning_toggle_preserves_wire_signatures_and_reasoning_mode() {
    use super::turn::resolve_reasoning_effort;

    let mut caps = ModelCapabilities {
        reasoning: true,
        ..ModelCapabilities::default()
    };
    // UI stream_reasoning toggle is not an input to wire reasoning enablement.
    assert_eq!(
        resolve_reasoning_effort(&caps, EffortLevel::High),
        Some(EffortLevel::High)
    );

    caps.reasoning = false;
    assert_eq!(resolve_reasoning_effort(&caps, EffortLevel::High), None);
}

#[test]
fn g4_desktop_bootstrap_blocks_mutating_runs_on_corrupt_sqlite() -> std::io::Result<()> {
    use super::startup::open_sqlite_authority;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "openagent-desktop-corrupt-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)?;
    let db_path = dir.join("openagent.sqlite");
    let garbage = b"corrupt-sqlite-header-payload-for-desktop-bootstrap-test";
    std::fs::write(&db_path, garbage)?;

    let mut warnings = Vec::new();
    let (handle, blocked_reason, integrity_failed) = open_sqlite_authority(&db_path, &mut warnings);
    assert!(handle.is_none());
    assert!(integrity_failed);
    assert!(
        blocked_reason
            .as_deref()
            .is_some_and(|msg| msg.contains("mutating runs are blocked")),
        "expected mutating-run block reason, got {blocked_reason:?}"
    );
    assert_ne!(warnings, Vec::<String>::new());
    assert_eq!(std::fs::read(&db_path)?, garbage);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn imp3_resolve_provider_connection_id_never_falls_back_to_provider_id() {
    use super::turn::resolve_provider_connection_id;

    let mut provider = test_provider("prov-id-1", "Gateway", "https://example.invalid/v1");
    provider.connection_id = Some("conn-explicit-461".to_owned());
    assert_eq!(
        resolve_provider_connection_id(&provider).as_deref(),
        Some("conn-explicit-461")
    );

    provider.connection_id = Some("  conn-trimmed  ".to_owned());
    assert_eq!(
        resolve_provider_connection_id(&provider).as_deref(),
        Some("conn-trimmed")
    );

    provider.connection_id = Some("   ".to_owned());
    assert_eq!(
        resolve_provider_connection_id(&provider),
        None,
        "whitespace-only connection_id must resolve to None"
    );

    provider.connection_id = None;
    assert_eq!(
        resolve_provider_connection_id(&provider),
        None,
        "IMP-3: legacy record with connection_id: None must never fall back to provider.id"
    );
}

#[test]
fn imp11_desktop_startup_reconciliation_emits_artifact_missing() -> std::io::Result<()> {
    use super::startup::open_sqlite_authority;
    use openagent_runtime::db::{AttemptExecutionKey, RetryClass, SqliteStore};

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "openagent-desktop-imp11-{}-{stamp}",
        std::process::id()
    ));
    let main_tx_dir = dir.join("freehand").join("ses_main");
    let sub_tx_dir = main_tx_dir.join("subagents").join("sub_child");
    std::fs::create_dir_all(&sub_tx_dir)?;

    let db_path = dir.join("openagent.sqlite");
    let missing_main = "a".repeat(64);
    let missing_sub = "b".repeat(64);
    {
        let mut db =
            SqliteStore::open(&db_path).map_err(|e| std::io::Error::other(e.to_string()))?;
        db.claim_and_dispatch_fresh_attempt(
            &AttemptExecutionKey {
                run_id: "run-1".to_owned(),
                agent_scope: "main".to_owned(),
                logical_turn_id: 1,
                tool_call_id: "tc-main".to_owned(),
            },
            "att-main-1",
            "wrk-1",
            "bash",
            RetryClass::NonIdempotent,
            None,
            100,
        )
        .map_err(|e| std::io::Error::other(e.to_string()))?;
        db.claim_and_dispatch_fresh_attempt(
            &AttemptExecutionKey {
                run_id: "run-1".to_owned(),
                agent_scope: "sub_child".to_owned(),
                logical_turn_id: 1,
                tool_call_id: "tc-sub".to_owned(),
            },
            "att-sub-1",
            "wrk-2",
            "bash",
            RetryClass::NonIdempotent,
            None,
            101,
        )
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    }

    let main_tx = serde_json::json!([
        {
            "role": "tool",
            "tool_call_id": "tc-main",
            "attempt_id": "att-main-1",
            "outcome": "confirmed",
            "content": format!("[artifact truncated: original_bytes=99999, truncated=true, artifact_id={missing_main}]")
        }
    ]);
    std::fs::write(
        main_tx_dir.join("transcript.json"),
        serde_json::to_vec(&main_tx).map_err(std::io::Error::other)?,
    )?;

    let sub_tx = serde_json::json!([
        {
            "role": "tool",
            "tool_call_id": "tc-sub",
            "attempt_id": "att-sub-1",
            "outcome": "confirmed",
            "content": format!("{{\"artifact_id\":\"{missing_sub}\"}}")
        }
    ]);
    std::fs::write(
        sub_tx_dir.join("transcript.json"),
        serde_json::to_vec(&sub_tx).map_err(std::io::Error::other)?,
    )?;

    let mut warnings = Vec::new();
    let (handle, blocked, integrity_failed) = open_sqlite_authority(&db_path, &mut warnings);
    assert!(handle.is_some());
    assert!(blocked.is_none());
    assert!(!integrity_failed);
    assert!(
        warnings.iter().any(|w| w.contains(&missing_main)
            && w.contains("att-main-1")
            && w.contains("missing artifact")),
        "expected ArtifactMissing warning for main transcript, got: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains(&missing_sub)
            && w.contains("att-sub-1")
            && w.contains("missing artifact")),
        "expected ArtifactMissing warning for subagent transcript, got: {warnings:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
