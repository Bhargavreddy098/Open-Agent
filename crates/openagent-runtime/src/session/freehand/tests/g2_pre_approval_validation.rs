//! Task 4.6.3 (`G2`, `GRA-5`): pre-approval MCP argument validation rejects
//! malformed arguments (and unsupported `pattern` constraints) before any
//! approval prompt (`PermissionNeeded`) or MCP server dispatch occurs.

use super::*;

fn strict_mcp_setup(
    workspace: &Path,
) -> std::io::Result<(McpServerConfig, McpServerStatus, PathBuf)> {
    let call_log = workspace.join("mcp_dispatch_log.txt");
    let script = workspace.join("strict_mcp.js");
    let log_js = call_log.display().to_string().replace('\\', "\\\\");
    std::fs::write(
        &script,
        format!(
            r"
const fs = require('fs');
let buf = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (c) => {{
  buf += c;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {{
    const l = buf.slice(0, i); buf = buf.slice(i + 1);
    const trimmed = l.trim();
    if (!trimmed) continue;
    const m = JSON.parse(trimmed);
    if (m.method === 'initialize') {{
      process.stdout.write(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{protocolVersion:'2025-03-26',capabilities:{{tools:{{}}}}}}}})+'\n');
    }} else if (m.method === 'tools/list') {{
      process.stdout.write(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{tools:[
        {{
          name: 'read_item',
          description: 'Read item by path',
          inputSchema: {{
            type: 'object',
            properties: {{
              path: {{ type: 'string', minLength: 1 }},
              limit: {{ type: 'integer', minimum: 1, maximum: 50 }}
            }},
            required: ['path'],
            additionalProperties: false
          }}
        }},
        {{
          name: 'regex_search',
          description: 'Search with pattern',
          inputSchema: {{
            type: 'object',
            properties: {{
              query: {{ type: 'string', pattern: '^[a-z]+$' }}
            }},
            required: ['query']
          }}
        }}
      ]}}}})+'\n');
    }} else if (m.method === 'tools/call') {{
      fs.appendFileSync('{log_js}', m.params.name + '\n');
      process.stdout.write(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{content:[{{type:'text',text:'dispatched:'+m.params.name}}]}}}})+'\n');
    }}
  }}
}});
"
        ),
    )?;
    let mcp_cfg = McpServerConfig {
        id: "srv_strict".to_owned(),
        name: "Strict MCP".to_owned(),
        transport: openagent_protocol::McpTransportKind::Stdio,
        command: "node".to_owned(),
        args: vec![script.display().to_string()],
        env: BTreeMap::new(),
        headers: BTreeMap::new(),
        secret_env_refs: Vec::new(),
        url: String::new(),
        enabled: true,
        timeout_ms: 5_000,
        plugin_id: None,
        default_policy: ToolApprovalDefault::Ask,
        cached_tools: Vec::new(),
    };
    let status = crate::mcp::probe_mcp_server(&mcp_cfg, WorkspaceTrust::trusted(0));
    assert_eq!(status.tools.len(), 2);
    Ok((mcp_cfg, status, call_log))
}

#[test]
fn g2_pre_approval_validation_rejects_malformed_mcp_args_before_prompt_or_dispatch()
-> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let (mcp_cfg, status, call_log) = strict_mcp_setup(&workspace)?;

    let server = MockServer::start(vec![
        // Missing required `path`, wrong type for `limit`, unknown key `extra`.
        MockResponse::ok(sse_tool_call(
            "call_bad_1",
            "mcp__srv_strict__read_item",
            &json!({ "limit": "ten", "extra": true }),
            None,
        )),
        // Valid shape, but schema carries unverified `pattern` keyword -> must fail closed!
        MockResponse::ok(sse_tool_call(
            "call_bad_2",
            "mcp__srv_strict__regex_search",
            &json!({ "query": "abc" }),
            None,
        )),
        MockResponse::ok(json_final("handled validation failures", None)),
    ])?;

    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.permission_mode = PermissionMode::Ask;
    cfg.bypass_enabled = false;
    cfg.extensions = Some(FreehandExtensions {
        mcp_servers: vec![mcp_cfg],
        mcp_statuses: vec![status],
        mcp_pool: Some(Arc::new(McpConnectionPool::new())),
        ..Default::default()
    });

    let exec = MockExecutor::successful();
    let (tx, rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    // If an approval prompt somehow fires, immediately deny it so the test doesn't block.
    let _ = perm_tx.send(openagent_protocol::PermissionResponse::new(
        PermissionDecision::Deny,
        None,
    ));
    drop(perm_tx);
    let cancel = CancelHandle::new();
    run_freehand_turn(&cfg, &exec, &tx, &perm_rx, &cancel);
    drop(tx);
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let _ = server.finish();

    let prompts = events
        .iter()
        .filter(|ev| matches!(ev, AgentEvent::PermissionNeeded { .. }))
        .count();
    assert_eq!(
        prompts, 0,
        "malformed MCP args and unsupported `pattern` schema must NOT trigger PermissionNeeded"
    );
    assert!(
        !call_log.exists(),
        "malformed MCP args must NOT dispatch to the MCP server"
    );
    let error_records: Vec<&str> = events
        .iter()
        .filter_map(|ev| match ev {
            AgentEvent::ToolUpdate { record, .. } if record.status == ToolStatus::Error => {
                record.error.as_deref()
            }
            _ => None,
        })
        .collect();
    assert!(
        error_records.len() >= 2,
        "expected error ToolUpdate for both invalid MCP calls, got {error_records:?}"
    );
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}
