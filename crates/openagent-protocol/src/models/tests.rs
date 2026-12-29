use super::*;
use crate::ids::SessionId;
use crate::policy::PolicyGeneration;
use crate::settings::{EffortLevel, PermissionMode};
use crate::stream::AgentExecutionState;

fn sample_session() -> Session {
    Session {
        id: SessionId::new("sess_1"),
        title: "Test session".to_owned(),
        workspace_id: None,
        workspace_path: None,
        branch: None,
        env: ExecutionEnv::Local,
        model: "gpt-test".to_owned(),
        provider_id: None,
        permission_mode: PermissionMode::Ask,
        effort: EffortLevel::Medium,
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

fn approx_eq(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn add_child_usage_rolls_up_once() {
    let mut parent = RunUsage {
        run_id: "run_parent".to_owned(),
        turns: 2,
        input_tokens: 1_000,
        cached_tokens: 200,
        output_tokens: 300,
        last_context_tokens: 900,
        cost_usd: 0.10,
        elapsed_secs: 5,
        estimated: false,
        ..RunUsage::default()
    };
    let child = RunUsage {
        run_id: "run_child".to_owned(),
        turns: 1,
        input_tokens: 400,
        cached_tokens: 50,
        output_tokens: 150,
        last_context_tokens: 350,
        cost_usd: 0.04,
        elapsed_secs: 2,
        estimated: true,
        ..RunUsage::default()
    };

    parent.add_child_usage(&child);

    assert!(parent.estimated);
    assert_eq!(parent.input_tokens, 1_400);
    assert_eq!(parent.cached_tokens, 250);
    assert_eq!(parent.output_tokens, 450);
    assert_eq!(parent.total_tokens(), 1_850);
    assert!(approx_eq(parent.cost_usd, 0.14));
    assert_eq!(parent.subagent_input_tokens, 400);
    assert_eq!(parent.subagent_cached_tokens, 50);
    assert_eq!(parent.subagent_output_tokens, 150);
    assert!(approx_eq(parent.subagent_cost_usd, 0.04));
    // Parent turn count, last_context_tokens, and elapsed_secs are untouched by child rollup.
    assert_eq!(parent.turns, 2);
    assert_eq!(parent.last_context_tokens, 900);
    assert_eq!(parent.elapsed_secs, 5);
}

#[test]
fn apply_run_usage_rejects_empty_and_duplicate_run_ids_and_evicts_ring_caps() {
    let mut session = sample_session();
    let mut global = UsageSummary::default();

    // Empty run_id is rejected.
    assert!(!session.apply_run_usage(RunUsage::default(), &mut global));
    assert_eq!(session.usage.total_runs, 0);
    assert_eq!(global.total_requests, 0);

    let run = RunUsage {
        run_id: "run_dup".to_owned(),
        turns: 1,
        input_tokens: 100,
        output_tokens: 50,
        cost_usd: 0.01,
        ..RunUsage::default()
    };
    assert!(session.apply_run_usage(run.clone(), &mut global));
    assert!(!session.apply_run_usage(run, &mut global));
    assert_eq!(session.usage.total_runs, 1);
    assert_eq!(session.runs.len(), 1);
    assert_eq!(session.applied_run_ids.len(), 1);
    assert_eq!(global.total_requests, 1);

    let total_inserted = MAX_APPLIED_RUN_IDS + 10;
    for idx in 0..total_inserted {
        let next = RunUsage {
            run_id: format!("run_{idx}"),
            turns: 1,
            input_tokens: 10,
            output_tokens: 5,
            cost_usd: 0.001,
            ..RunUsage::default()
        };
        assert!(session.apply_run_usage(next, &mut global));
    }

    assert_eq!(session.runs.len(), MAX_SESSION_RUNS);
    assert_eq!(session.applied_run_ids.len(), MAX_APPLIED_RUN_IDS);
    assert_eq!(
        session.applied_run_ids.first().map(String::as_str),
        Some("run_10")
    );
    assert_eq!(
        session.runs.first().map(|r| r.run_id.as_str()),
        Some("run_160")
    );
    assert_eq!(session.usage.total_runs, (total_inserted + 1) as u64);
    assert_eq!(global.total_requests, (total_inserted + 1) as u64);
}

#[test]
fn session_and_global_totals_match_across_three_runs_with_child_usage() {
    let mut session = sample_session();
    let mut global = UsageSummary::default();

    let mut run1 = RunUsage {
        run_id: "r1".to_owned(),
        turns: 2,
        input_tokens: 1_000,
        cached_tokens: 100,
        output_tokens: 200,
        last_context_tokens: 800,
        cost_usd: 0.10,
        elapsed_secs: 4,
        ..RunUsage::default()
    };
    run1.add_child_usage(&RunUsage {
        run_id: "r1_child".to_owned(),
        input_tokens: 500,
        cached_tokens: 50,
        output_tokens: 100,
        cost_usd: 0.05,
        ..RunUsage::default()
    });

    let run2 = RunUsage {
        run_id: "r2".to_owned(),
        turns: 1,
        input_tokens: 600,
        cached_tokens: 200,
        output_tokens: 150,
        last_context_tokens: 0,
        cost_usd: 0.03,
        elapsed_secs: 2,
        ..RunUsage::default()
    };

    let run3 = RunUsage {
        run_id: "r3".to_owned(),
        turns: 3,
        input_tokens: 2_000,
        cached_tokens: 400,
        output_tokens: 500,
        last_context_tokens: 1_900,
        cost_usd: 0.22,
        elapsed_secs: 9,
        ..RunUsage::default()
    };

    let active_preview = RunUsage {
        run_id: "active".to_owned(),
        turns: 1,
        input_tokens: 100,
        cached_tokens: 10,
        output_tokens: 40,
        last_context_tokens: 1_950,
        cost_usd: 0.01,
        elapsed_secs: 1,
        ..RunUsage::default()
    };

    assert!(session.apply_run_usage(run1, &mut global));
    assert!(session.apply_run_usage(run2, &mut global));
    assert!(session.apply_run_usage(run3, &mut global));

    assert_eq!(session.usage.total_runs, 3);
    assert_eq!(session.usage.total_turns, 6);
    assert_eq!(session.usage.total_input_tokens, 4_100);
    assert_eq!(session.usage.total_cached_tokens, 750);
    assert_eq!(session.usage.total_output_tokens, 950);
    assert_eq!(session.usage.total_tokens, 5_050);
    assert!(approx_eq(session.usage.total_cost_usd, 0.40));
    assert_eq!(session.usage.total_elapsed_secs, 15);
    assert_eq!(session.usage.last_context_tokens, 1_900);

    // Legacy fields mirror SessionUsage.
    assert_eq!(session.total_tokens, session.usage.total_tokens);
    assert!(approx_eq(
        session.total_cost_usd,
        session.usage.total_cost_usd
    ));

    // Global summary matches session totals exactly across the 3 runs.
    assert_eq!(global.total_requests, 3);
    assert_eq!(global.total_input_tokens, session.usage.total_input_tokens);
    assert_eq!(
        global.total_cached_tokens,
        session.usage.total_cached_tokens
    );
    assert_eq!(
        global.total_output_tokens,
        session.usage.total_output_tokens
    );
    assert_eq!(global.total_tokens, session.usage.total_tokens);
    assert!(approx_eq(
        global.total_cost_usd,
        session.usage.total_cost_usd
    ));

    // combined_with does not mutate self.
    let combined = session.usage.combined_with(&active_preview);
    assert_eq!(combined.total_runs, 4);
    assert_eq!(combined.total_tokens, 5_190);
    assert_eq!(combined.last_context_tokens, 1_950);
    assert_eq!(session.usage.total_runs, 3);
}

#[test]
fn deserializes_legacy_json_missing_new_fields() {
    let legacy_session = r#"{
        "id": "sess_old",
        "title": "Legacy",
        "totalTokens": 120,
        "totalCostUsd": 0.02
    }"#;
    let session = serde_json::from_str::<Session>(legacy_session).ok();
    assert!(session.is_some());
    if let Some(s) = session {
        assert_eq!(s.total_tokens, 120);
        assert!(approx_eq(s.total_cost_usd, 0.02));
        assert_eq!(s.usage, SessionUsage::default());
        assert_eq!(s.runs, Vec::new());
        assert_eq!(s.applied_run_ids, Vec::<String>::new());
        assert_eq!(s.subagents, Vec::new());
    }

    let legacy_checkpoint = r#"{
        "id": "cp_1",
        "sessionId": "sess_old",
        "label": "Before edit",
        "createdAt": 12345
    }"#;
    let cp = serde_json::from_str::<SessionCheckpoint>(legacy_checkpoint).ok();
    assert!(cp.is_some());
    if let Some(c) = cp {
        assert_eq!(c.transcript_snapshot, None);
        assert_eq!(c.session_usage, SessionUsage::default());
    }

    let legacy_usage = r#"{"totalRequests": 4, "totalTokens": 500, "totalCostUsd": 0.5}"#;
    let usage = serde_json::from_str::<UsageSummary>(legacy_usage).ok();
    assert!(usage.is_some());
    if let Some(u) = usage {
        assert_eq!(u.total_sessions, 0);
        assert_eq!(u.total_requests, 4);
        assert_eq!(u.total_input_tokens, 0);
        assert_eq!(u.total_cached_tokens, 0);
        assert_eq!(u.total_output_tokens, 0);
        assert_eq!(u.total_tokens, 500);
        assert!(approx_eq(u.total_cost_usd, 0.5));
    }

    let legacy_freehand = r#"{"defaultTimeoutSecs": 60}"#;
    let freehand = serde_json::from_str::<crate::settings::FreehandConfig>(legacy_freehand).ok();
    assert!(freehand.is_some());
    if let Some(f) = freehand {
        assert_eq!(f.default_timeout_secs, 60);
        assert!(f.context_management.emergency_compact_enabled);
        assert!((f.context_management.emergency_compact_threshold - 0.95).abs() < 1e-6);
    }

    let interrupted = serde_json::from_str::<AgentExecutionState>(r#""interrupted""#).ok();
    assert_eq!(interrupted, Some(AgentExecutionState::Interrupted));
    assert_eq!(AgentExecutionState::Interrupted.label(), "Interrupted");
    assert!(!AgentExecutionState::Interrupted.is_active());
}

#[test]
fn permission_response_defaults_missing_fields() -> Result<(), String> {
    let decoded = serde_json::from_str::<PermissionResponse>(r#"{"decision":"deny"}"#)
        .map_err(|err| err.to_string())?;

    assert_eq!(decoded.decision, PermissionDecision::Deny);
    assert_eq!(decoded.policy_generation, None);
    assert!(!decoded.confirmed);
    Ok(())
}

#[test]
fn permission_response_round_trips_confirmed_allow_always() -> Result<(), String> {
    let raw = r#"{"decision":"allow_always","policyGeneration":1,"confirmed":true}"#;
    let decoded = serde_json::from_str::<PermissionResponse>(raw).map_err(|err| err.to_string())?;

    assert_eq!(decoded.decision, PermissionDecision::AllowAlways);
    assert_eq!(decoded.policy_generation, Some(PolicyGeneration::INITIAL));
    assert!(decoded.confirmed);
    assert_eq!(
        decoded,
        PermissionResponse::confirmed(
            PermissionDecision::AllowAlways,
            Some(PolicyGeneration::INITIAL)
        )
    );

    let encoded = serde_json::to_string(&decoded).map_err(|err| err.to_string())?;
    assert_eq!(encoded, raw);
    let redecoded =
        serde_json::from_str::<PermissionResponse>(&encoded).map_err(|err| err.to_string())?;
    assert_eq!(redecoded, decoded);

    let unconfirmed = PermissionResponse::new(PermissionDecision::AllowOnce, None);
    assert!(!unconfirmed.confirmed);
    assert_eq!(
        unconfirmed,
        PermissionResponse::new(PermissionDecision::AllowOnce, None)
    );
    Ok(())
}

#[test]
fn provider_source_kind_infers_legacy_records_and_round_trips() -> Result<(), String> {
    let openrouter = serde_json::from_str::<ProviderConnection>(
        r#"{
            "id": "prov_1",
            "name": "openrouter",
            "baseUrl": "https://openrouter.ai/api/v1",
            "apiKind": "openai_chat_completions",
            "authHeaderMode": "bearer",
            "enabled": true
        }"#,
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(openrouter.source_kind, ProviderSourceKind::Byok);
    assert_eq!(openrouter.effective_source_kind(), ProviderSourceKind::Byok);

    let managed = serde_json::from_str::<ProviderConnection>(
        r#"{
            "id": "managed",
            "name": "OpenAgent Managed",
            "baseUrl": "http://127.0.0.1:8787/v1",
            "apiKind": "openai_chat_completions",
            "providerPreset": "Managed Gateway",
            "authHeaderMode": "bearer",
            "enabled": true
        }"#,
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(
        managed.effective_source_kind(),
        ProviderSourceKind::ManagedBackend
    );

    let legacy_bf = serde_json::from_str::<ProviderConnection>(
        r#"{
            "id": "prov_bf",
            "name": "Bifrost Local",
            "baseUrl": "http://127.0.0.1:8080/v1",
            "apiKind": "openai_chat_completions",
            "providerPreset": "Bifrost Local",
            "authHeaderMode": "bearer",
            "enabled": true
        }"#,
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(
        legacy_bf.effective_source_kind(),
        ProviderSourceKind::SelfHostedGateway
    );

    let vk_bf = serde_json::from_str::<ProviderConnection>(
        r#"{
            "id": "prov_vk",
            "name": "Custom Gateway",
            "baseUrl": "http://127.0.0.1:8080/v1",
            "apiKind": "openai_chat_completions",
            "authHeaderMode": "x-bf-vk",
            "enabled": true
        }"#,
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(
        vk_bf.effective_source_kind(),
        ProviderSourceKind::SelfHostedGateway
    );

    let explicit = serde_json::from_str::<ProviderConnection>(
        r#"{
            "id": "prov_gw",
            "name": "Team Gateway",
            "baseUrl": "https://gateway.example.com/v1",
            "apiKind": "openai_chat_completions",
            "sourceKind": "self_hosted_gateway",
            "authHeaderMode": "bearer",
            "enabled": true
        }"#,
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(explicit.source_kind, ProviderSourceKind::SelfHostedGateway);
    let encoded = serde_json::to_string(&explicit).map_err(|e| e.to_string())?;
    assert!(encoded.contains(r#""sourceKind":"self_hosted_gateway""#));

    let save_req = ProviderSaveRequest::new(
        "Bifrost (Local)",
        "http://127.0.0.1:8080/v1",
        crate::messages::ApiKind::OpenAiChatCompletions,
        AuthHeaderMode::BifrostVirtualKey,
    )
    .with_source_kind(ProviderSourceKind::SelfHostedGateway);
    assert_eq!(
        save_req.source_kind(),
        ProviderSourceKind::SelfHostedGateway
    );
    Ok(())
}

#[test]
fn auth_header_mode_default_matches_api_kind() {
    use crate::messages::ApiKind;
    assert_eq!(
        AuthHeaderMode::default_for_api_kind(ApiKind::AnthropicMessages),
        AuthHeaderMode::ApiKeyHeader
    );
    assert_eq!(
        AuthHeaderMode::default_for_api_kind(ApiKind::GeminiGenerateContent),
        AuthHeaderMode::GoogleApiKeyHeader
    );
    assert_eq!(
        AuthHeaderMode::default_for_api_kind(ApiKind::OpenAiChatCompletions),
        AuthHeaderMode::Bearer
    );
    assert_eq!(
        AuthHeaderMode::default_for_api_kind(ApiKind::OpenAiResponses),
        AuthHeaderMode::Bearer
    );
}

#[test]
fn openai_chat_conservative_capabilities_keeps_stream_usage_for_local_names() {
    let caps = ModelCapabilities::conservative_for(
        crate::messages::ApiKind::OpenAiChatCompletions,
        "127.0.0.1/my-model",
    );
    assert!(caps.stream_usage);
    let caps_lh = ModelCapabilities::conservative_for(
        crate::messages::ApiKind::OpenAiChatCompletions,
        "localhost/my-model",
    );
    assert!(caps_lh.stream_usage);
}
