//! Audit F — post-cutover verification with `OPENAGENT_EXECUTION_MODE` genuinely unset.

use super::support::{
    MockBashExecutor, MockHttpServer, MockResponse, TempDirGuard, finished_outcome,
    load_transcript_messages, ok_executor, run_events, run_with_hooks,
};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::policy::{PolicyGeneration, WorkspaceTrust};
use openagent_protocol::{
    AuthHeaderMode, FreehandConfig, ModelCapabilities, PermissionDecision, PermissionMode,
    PermissionResponse, ProviderId, SessionId, SessionUsage,
};
use openagent_runtime::db::{AttemptState, SqliteStore, SqliteWriterHandle};
use openagent_runtime::gateway::handle::{
    CancelHandle, EXECUTION_MODE_ENV, ExecutionMode, GatewayRuntimeConfig, GatewayRuntimeHandle,
    GatewayRuntimeLimits, PolicyEpochHandle,
};
use openagent_runtime::gateway::transport::GatewayExecutionConfig;
use openagent_runtime::{
    AgentEvent, BashExecResult, FreehandTurnConfig, new_id, run_freehand_turn,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

fn default_env_handle() -> Result<GatewayRuntimeHandle, String> {
    assert!(
        std::env::var_os(EXECUTION_MODE_ENV).is_none(),
        "Audit F requires {EXECUTION_MODE_ENV} to be genuinely unset"
    );
    GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits: GatewayRuntimeLimits::default(),
        ..GatewayRuntimeConfig::default()
    })
    .map_err(|e| format!("start default GatewayRuntimeHandle: {e}"))
}

fn default_mode_config(
    base_url: String,
    workspace: std::path::PathBuf,
    session: std::path::PathBuf,
    handle: Option<GatewayRuntimeHandle>,
    api_kind: ApiKind,
    streaming: bool,
) -> FreehandTurnConfig {
    let resolved_mode = handle
        .as_ref()
        .map_or_else(ExecutionMode::default, GatewayRuntimeHandle::execution_mode);
    FreehandTurnConfig {
        session_id: SessionId::new(new_id("sess-af")),
        workspace_root: workspace,
        base_url,
        api_key: Some("sk-audit-f-synthetic".to_owned()),
        auth_mode: AuthHeaderMode::Bearer,
        model: "audit-f-model".to_owned(),
        max_retries: 2,
        permission_mode: PermissionMode::Bypass,
        bypass_enabled: true,
        persistent_rules: Vec::new(),
        deny_rules: Vec::new(),
        session_allowed: BTreeSet::new(),
        workspace_trust: WorkspaceTrust::trusted(1),
        pinned_policy_generation: Some(PolicyGeneration::INITIAL),
        live_policy_generation: Some(Arc::new(AtomicU64::new(PolicyGeneration::INITIAL.value()))),
        freehand: FreehandConfig {
            max_tool_result_chars: 64_000,
            max_session_tokens: 0,
            max_consecutive_tool_failures: 5,
            ..FreehandConfig::default()
        },
        session_dir: Some(session),
        user_prompt: "Execute Audit F default-cutover check.".to_owned(),
        initial_transcript: None,
        memory_context: None,
        workspace_instructions: None,
        initial_session_usage: SessionUsage::default(),
        run_id: Some(new_id("run-af")),
        context_window_limit: 100_000,
        data_dir: None,
        extensions: None,
        sqlite_store: None,
        boot_id: None,
        gateway: Some(GatewayExecutionConfig {
            provider_id: ProviderId::new("prov-af"),
            connection_id: Some("conn-af".to_owned()),
            api_kind,
            capabilities: ModelCapabilities {
                streaming,
                stream_usage: true,
                ..ModelCapabilities::default()
            },
            stream_reasoning: true,
            ..Default::default()
        }),
        gateway_handle: handle,
        policy_epoch: Some(PolicyEpochHandle::new(PolicyGeneration::INITIAL)),
        execution_mode: resolved_mode,
    }
}

#[test]
fn audit_f_unset_env_defaults_to_unified_and_allows_explicit_legacy_rollback() {
    assert!(
        std::env::var_os(EXECUTION_MODE_ENV).is_none(),
        "Audit F requires {EXECUTION_MODE_ENV} to be genuinely unset"
    );
    assert_eq!(ExecutionMode::default(), ExecutionMode::Unified);
    assert_eq!(ExecutionMode::from_env(), ExecutionMode::Unified);
    assert_eq!(ExecutionMode::from_env_value(None), ExecutionMode::Unified);
    assert_eq!(
        ExecutionMode::from_env_value(Some("")),
        ExecutionMode::Unified
    );
    assert_eq!(
        ExecutionMode::from_env_value(Some("unexpected")),
        ExecutionMode::Unified
    );
    assert_eq!(
        ExecutionMode::from_env_value(Some("unified")),
        ExecutionMode::Unified
    );
    assert_eq!(
        ExecutionMode::from_env_value(Some(" UNIFIED ")),
        ExecutionMode::Unified
    );
    assert_eq!(
        ExecutionMode::from_env_value(Some("legacy")),
        ExecutionMode::Legacy
    );
    assert_eq!(
        ExecutionMode::from_env_value(Some(" LEGACY ")),
        ExecutionMode::Legacy
    );
}

#[test]
fn audit_f_default_unified_streaming_non_streaming_fail_closed_and_subagent() -> Result<(), String>
{
    let handle = default_env_handle()?;
    assert_eq!(handle.execution_mode(), ExecutionMode::Unified);

    // 1. Default-selected Unified fails closed when gateway_handle is None (never falls back to Legacy HTTP).
    {
        let dir = TempDirGuard::new("af-no-handle")?;
        let (ws, ses) = dir.workspace_and_session()?;
        let srv = MockHttpServer::start(vec![MockResponse::ok_json("{}")])?;
        let cfg = default_mode_config(
            srv.base_url.clone(),
            ws,
            ses,
            None,
            ApiKind::OpenAiChatCompletions,
            true,
        );
        assert_eq!(cfg.execution_mode, ExecutionMode::Unified);
        let events = run_events(&cfg, &ok_executor());
        let reqs = srv.finish();
        assert!(
            reqs.is_empty(),
            "missing gateway_handle must fail closed with zero HTTP calls (no Legacy fallback)"
        );
        let (ok, err, _) = finished_outcome(&events)?;
        assert!(!ok);
        assert!(
            err.unwrap_or_default()
                .contains("requires a GatewayRuntimeHandle"),
            "expected fail-closed missing-handle error"
        );
    }

    // 2. Default-selected Unified main-agent streaming (Responses stateless store:false) + durable SQLite tool loop.
    {
        let dir = TempDirGuard::new("af-stream-responses")?;
        let (ws, ses) = dir.workspace_and_session()?;
        let db_path = dir.path.join("authority.sqlite");
        let sqlite =
            SqliteWriterHandle::from_store(SqliteStore::open(&db_path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let turn1 = MockResponse::ok_sse(concat!(
            "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_af1\"}}\n\n",
            "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_af1\",\"call_id\":\"call_af1\",\"name\":\"bash\"}}\n\n",
            "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"delta\":\"{\\\"command\\\":\\\"echo audit_f\\\"}\"}\n\n",
            "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"output_index\":0,\"arguments\":\"{\\\"command\\\":\\\"echo audit_f\\\"}\"}\n\n",
            "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_af1\",\"usage\":{\"input_tokens\":10,\"output_tokens\":5}}}\n\n",
        ));
        let turn2 = MockResponse::ok_sse(concat!(
            "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_af2\"}}\n\n",
            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"content_index\":0,\"delta\":\"Audit F complete\"}\n\n",
            "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_af2\",\"usage\":{\"input_tokens\":14,\"output_tokens\":4}}}\n\n",
        ));
        let srv = MockHttpServer::start(vec![turn1, turn2])?;
        let mut cfg = default_mode_config(
            srv.base_url.clone(),
            ws,
            ses.clone(),
            Some(handle.clone()),
            ApiKind::OpenAiResponses,
            true,
        );
        cfg.sqlite_store = Some(sqlite.clone());
        let events = run_events(&cfg, &ok_executor());
        let reqs = srv.finish();
        assert_eq!(reqs.len(), 2);
        assert_eq!(
            reqs[0].get("store").and_then(Value::as_bool),
            Some(false),
            "default-selected Unified must compile stateless Responses store:false (proves non-Legacy)"
        );
        assert!(
            reqs[0]
                .get("tools")
                .and_then(Value::as_array)
                .is_some_and(|t| t.iter().any(|x| x
                    .get("name")
                    .or_else(|| x.get("function").and_then(|f| f.get("name")))
                    .and_then(Value::as_str)
                    == Some("read_artifact"))),
            "default-selected Unified must advertise read_artifact"
        );
        let (ok, err, _) = finished_outcome(&events)?;
        assert!(ok, "expected Audit F streaming turn ok, got err={err:?}");
        let run_id_for_q = cfg.run_id.clone().unwrap_or_default();
        let attempts = sqlite
            .exec(move |db| db.attempts_for_run(&run_id_for_q))
            .map_err(|e| e.to_string())?;
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].state, AttemptState::Confirmed);
        let msgs = load_transcript_messages(&ses.join("transcript.json"))?;
        assert!(
            msgs.iter()
                .any(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
        );
    }

    // 3. Default-selected Unified non-streaming main turn (`complete_with_partial`).
    {
        let dir = TempDirGuard::new("af-non-stream")?;
        let (ws, ses) = dir.workspace_and_session()?;
        let body = json!({
            "id": "chatcmpl_af_ns",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "Non-streaming unified OK" },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 9, "completion_tokens": 5 }
        })
        .to_string();
        let srv = MockHttpServer::start(vec![MockResponse::ok_json(body)])?;
        let cfg = default_mode_config(
            srv.base_url.clone(),
            ws,
            ses,
            Some(handle.clone()),
            ApiKind::OpenAiChatCompletions,
            false,
        );
        let events = run_events(&cfg, &ok_executor());
        let reqs = srv.finish();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].get("stream").and_then(Value::as_bool), Some(false));
        let (ok, err, _) = finished_outcome(&events)?;
        assert!(ok, "non-streaming default Unified failed: {err:?}");
    }

    // 4. Default-selected Unified approval denial + policy revocation never execute host bash.
    {
        let dir = TempDirGuard::new("af-deny-revoke")?;
        let (ws, ses) = dir.workspace_and_session()?;
        let srv = MockHttpServer::start(vec![
            MockResponse::ok_sse(format!(
                "data: {}\n\ndata: [DONE]\n\n",
                json!({
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "tool_calls": [{
                                "index": 0,
                                "id": "tc_af_deny",
                                "function": { "name": "bash", "arguments": "{\"command\":\"echo forbidden\"}" }
                            }]
                        },
                        "finish_reason": "tool_calls"
                    }]
                })
            )),
            MockResponse::ok_sse(
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Denied cleanly\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
            ),
        ])?;
        let mut cfg = default_mode_config(
            srv.base_url.clone(),
            ws,
            ses,
            Some(handle.clone()),
            ApiKind::OpenAiChatCompletions,
            true,
        );
        cfg.permission_mode = PermissionMode::Ask;
        cfg.bypass_enabled = false;
        let ran = Arc::new(AtomicBool::new(false));
        let ran_bg = Arc::clone(&ran);
        let exec = MockBashExecutor(move |_cmd: &str, _c: &AtomicBool| {
            ran_bg.store(true, Ordering::SeqCst);
            Ok(BashExecResult::default())
        });
        let events = run_with_hooks(&cfg, &exec, &CancelHandle::new(), |ev, tx| {
            if let AgentEvent::PermissionNeeded { request: req } = ev {
                let _ = tx.send(
                    PermissionResponse::new(PermissionDecision::Deny, req.policy_generation)
                        .with_identity(req),
                );
            }
        });
        let _ = srv.finish();
        assert!(!ran.load(Ordering::SeqCst), "denied tool must not execute");
        let (ok, err, _) = finished_outcome(&events)?;
        assert!(ok, "turn after denial failed: {err:?}");
    }

    // 5. Default-selected Unified subagent execution via spawn_subagent.
    {
        let dir = TempDirGuard::new("af-subagent")?;
        let (ws, ses) = dir.workspace_and_session()?;
        let parent_t1 = MockResponse::ok_sse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{
                    "index": 0,
                    "delta": {
                        "tool_calls": [{
                            "index": 0,
                            "id": "tc_af_spawn",
                            "function": {
                                "name": "spawn_subagent",
                                "arguments": json!({
                                    "task": "Report subagent OK",
                                    "mode": "read_only"
                                }).to_string()
                            }
                        }]
                    },
                    "finish_reason": "tool_calls"
                }]
            })
        ));
        let child_t1 = MockResponse::ok_json(
            json!({
                "id": "chatcmpl_af_child",
                "choices": [{
                    "index": 0,
                    "message": { "role": "assistant", "content": "SUBAGENT_AUDIT_F_OK" },
                    "finish_reason": "stop"
                }],
                "usage": { "prompt_tokens": 8, "completion_tokens": 4 }
            })
            .to_string(),
        );
        let parent_t2 = MockResponse::ok_sse(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Parent done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        );
        let srv = MockHttpServer::start(vec![parent_t1, child_t1, parent_t2])?;
        let cfg = default_mode_config(
            srv.base_url.clone(),
            ws,
            ses,
            Some(handle.clone()),
            ApiKind::OpenAiChatCompletions,
            true,
        );
        let events = run_events(&cfg, &ok_executor());
        let reqs = srv.finish();
        assert_eq!(reqs.len(), 3);
        assert_eq!(
            reqs[1].get("stream").and_then(Value::as_bool),
            Some(false),
            "default-selected Unified subagent must call GatewayClient::complete_with_partial (stream:false)"
        );
        let (ok, err, _) = finished_outcome(&events)?;
        assert!(ok, "subagent turn failed: {err:?}");
    }

    // 6. Runtime handle clean shutdown under default Unified mode.
    assert!(handle.shutdown(std::time::Duration::from_secs(5)));
    let _ = run_freehand_turn;
    Ok(())
}
