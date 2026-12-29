//! MCP `outcome_unknown` & bounded framing, and P4 `Retry-After` & P6 budget uncertainty tests.

use super::support::{
    MockHttpServer, MockResponse, TempDirGuard, finished_outcome, ok_executor, run_events,
    unified_config, unified_handle,
};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AuthHeaderMode, McpConnectionState, McpServerConfig, McpServerStatus, McpToolInfo,
    McpTransportKind, ProviderId, ProviderSourceKind, ToolApprovalDefault,
};
use openagent_runtime::db::{AttemptState, SqliteStore, SqliteWriterHandle};
use openagent_runtime::gateway::handle::{DiscoverModelsRequest, GatewayPublicError};
use openagent_runtime::{
    DispatchPhase, FreehandExtensions, McpConnectionPool, RunBudgetLedger, RunRecoveryBudget,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

const MCP_TEST_SERVER_JS: &str = r"
const fs = require('fs');
const logFile = process.argv[2];
let buf = '';
function send(obj) { process.stdout.write(JSON.stringify(obj) + '\n'); }
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk) => {
  buf += chunk;
  let idx;
  while ((idx = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, idx).trim();
    buf = buf.slice(idx + 1);
    if (!line) continue;
    const msg = JSON.parse(line);
    if (msg.method === 'initialize') {
      send({
        jsonrpc: '2.0',
        id: msg.id,
        result: { protocolVersion: '2025-03-26', capabilities: { tools: {} }, serverInfo: { name: 'b1-mcp', version: '1.0' } }
      });
    } else if (msg.method === 'tools/call') {
      fs.appendFileSync(logFile, (msg.params.name || '') + '\n');
      const name = msg.params.name;
      if (name === 'timeout') {
        // Deliberately never respond to test OutcomeUnknown without retry.
      } else if (name === 'eof') {
        process.exit(0);
      } else if (name === 'big_cl') {
        process.stdout.write('CONTENT-LENGTH: 1000000000\r\n\r\n{}');
      }
    }
  }
});
";

#[test]
fn b1_mcp_outcome_unknown_and_bounded_framing() -> Result<(), String> {
    let dir = TempDirGuard::new("mcp-b1")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let script = dir.path.join("b1_mcp_server.js");
    let log_file = dir.path.join("calls.log");
    std::fs::write(&script, MCP_TEST_SERVER_JS).map_err(|e| e.to_string())?;

    let mcp_cfg = McpServerConfig {
        id: "b1_srv".to_owned(),
        name: "b1_srv".to_owned(),
        transport: McpTransportKind::Stdio,
        command: "node".to_owned(),
        args: vec![
            script.to_string_lossy().into_owned(),
            log_file.to_string_lossy().into_owned(),
        ],
        url: String::new(),
        env: BTreeMap::new(),
        headers: BTreeMap::new(),
        secret_env_refs: Vec::new(),
        enabled: true,
        timeout_ms: 1_000,
        default_policy: ToolApprovalDefault::Allow,
        cached_tools: Vec::new(),
        plugin_id: None,
    };

    let db_path = dir.path.join("mcp.sqlite");
    let writer =
        SqliteWriterHandle::from_store(SqliteStore::open(&db_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let pool = Arc::new(McpConnectionPool::new());
    let handle = unified_handle()?;
    let srv = MockHttpServer::start(vec![
        MockResponse::ok_sse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{
                    "index": 0,
                    "delta": {
                        "tool_calls": [{
                            "index": 0,
                            "id": "tc_mcp_to",
                            "function": { "name": "mcp__b1_srv__timeout", "arguments": "{}" }
                        }]
                    },
                    "finish_reason": "tool_calls"
                }]
            })
        )),
        MockResponse::ok_sse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{ "index": 0, "delta": { "content": "mcp timeout handled" }, "finish_reason": "stop" }]
            })
        )),
    ])?;

    let mut cfg = unified_config(
        srv.base_url.clone(),
        ws,
        ses,
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    cfg.run_id = Some("run_mcp_b1".to_owned());
    cfg.sqlite_store = Some(writer.clone());
    cfg.extensions = Some(FreehandExtensions {
        mcp_servers: vec![mcp_cfg.clone()],
        mcp_statuses: vec![McpServerStatus {
            id: "b1_srv".to_owned(),
            name: "b1_srv".to_owned(),
            status: "connected".to_owned(),
            state: McpConnectionState::Connected,
            latency_ms: None,
            server_version: None,
            protocol_version: None,
            tools: vec![McpToolInfo {
                name: "timeout".to_owned(),
                description: "timeout".to_owned(),
                input_schema: json!({ "type": "object", "properties": {} }),
            }],
            error: None,
            plugin_id: None,
        }],
        mcp_pool: Some(Arc::clone(&pool)),
        ..Default::default()
    });
    let events = run_events(&cfg, &ok_executor());
    let _ = srv.finish();
    let (ok, err, _) = finished_outcome(&events)?;
    assert!(ok, "mcp timeout turn failed: {err:?}");
    let attempts = writer
        .exec(|db| db.attempts_for_run("run_mcp_b1"))
        .map_err(|e| e.to_string())?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, AttemptState::OutcomeUnknown);

    let eof_err = pool
        .call_tool(&mcp_cfg, "eof", json!({}))
        .err()
        .ok_or_else(|| "expected eof error".to_owned())?;
    assert_ne!(eof_err, "");

    let big_cl_err = pool
        .call_tool(&mcp_cfg, "big_cl", json!({}))
        .err()
        .ok_or_else(|| "expected big_cl error".to_owned())?;
    assert!(
        big_cl_err.to_ascii_lowercase().contains("limit")
            || big_cl_err.to_ascii_lowercase().contains("content-length")
            || big_cl_err.to_ascii_lowercase().contains("exceed"),
        "expected bounded framing rejection, got: {big_cl_err}"
    );

    let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
    assert_eq!(log_text.lines().filter(|l| *l == "timeout").count(), 1);
    assert_eq!(log_text.lines().filter(|l| *l == "eof").count(), 1);

    pool.shutdown_all();
    drop(cfg);
    drop(writer);
    assert!(handle.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn b1_budgets_p4_retry_after_and_p6_uncertainty() -> Result<(), String> {
    let dir = TempDirGuard::new("budgets-p4-p6")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let handle = unified_handle()?;

    let srv_disc = MockHttpServer::start(vec![MockResponse::status_with_headers(
        429,
        vec![("Retry-After".to_owned(), "7".to_owned())],
        "rate limited",
    )])?;
    let disc_res = handle.discover_models(
        DiscoverModelsRequest {
            provider_id: ProviderId::new("prov-p4"),
            provider_name: "P4".to_owned(),
            source_kind: ProviderSourceKind::Byok,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: srv_disc.base_url.clone(),
            auth_mode: AuthHeaderMode::None,
            api_key: None,
        },
        &handle.new_cancel_handle(),
    );
    let _ = srv_disc.finish();
    assert!(matches!(
        disc_res,
        Err(GatewayPublicError::Upstream {
            status: Some(429),
            retry_after: Some(d),
            ..
        }) if d == Duration::from_secs(7)
    ));

    let srv_turn = MockHttpServer::start(vec![
        MockResponse::status_with_headers(
            429,
            vec![("Retry-After".to_owned(), "0".to_owned())],
            "slow down",
        ),
        MockResponse::ok_sse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{ "index": 0, "delta": { "content": "recovered" }, "finish_reason": "stop" }],
                "usage": { "prompt_tokens": 10, "completion_tokens": 5 }
            })
        )),
    ])?;
    let cfg = unified_config(
        srv_turn.base_url.clone(),
        ws,
        ses,
        Some(handle.clone()),
        ApiKind::OpenAiChatCompletions,
        true,
    );
    let events = run_events(&cfg, &ok_executor());
    let reqs = srv_turn.finish();
    let (ok, err, _) = finished_outcome(&events)?;
    assert!(ok, "429 Retry-After: 0 retry failed: {err:?}");
    assert_eq!(reqs.len(), 2);

    let ledger = RunBudgetLedger::new(200);
    {
        let pre = ledger.reserve(100).map_err(|e| e.to_string())?;
        assert_eq!(pre.phase(), DispatchPhase::PreDispatch);
    }
    assert_eq!(ledger.snapshot().reserved_tokens, 0);
    assert_eq!(ledger.snapshot().outstanding_uncertain_tokens, 0);

    {
        let mut post = ledger.reserve(120).map_err(|e| e.to_string())?;
        post.mark_dispatched();
        assert_eq!(post.phase(), DispatchPhase::PostDispatch);
    }
    assert_eq!(ledger.snapshot().outstanding_uncertain_tokens, 120);
    assert!(
        ledger.reserve(81).is_err(),
        "uncertain spend must block over-budget reservation"
    );

    let mut rec_budget = RunRecoveryBudget {
        max_total_sends: 2,
        ..RunRecoveryBudget::default()
    };
    assert_eq!(rec_budget.try_consume_send(), Ok(1));
    assert_eq!(rec_budget.try_consume_send(), Ok(2));
    assert!(rec_budget.try_consume_send().is_err());

    assert!(handle.shutdown(Duration::from_secs(5)));
    Ok(())
}
