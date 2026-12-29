//! Workspace, skill, MCP, and truncated-stream test fixtures.

use super::*;

/// Starts a one-shot SSE server for streaming-watchdog tests. Each part is
/// written after `delay`; `content_length` overrides the declared
/// Content-Length (declaring more bytes than are sent simulates a provider
/// that stalls mid-body); `hold_after` keeps the connection open for that
/// long after the last part before closing.
pub fn paced_sse_server(
    parts: Vec<String>,
    delay: Duration,
    content_length: Option<usize>,
    hold_after: Option<Duration>,
) -> std::io::Result<(String, std::thread::JoinHandle<()>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = vec![0u8; 8192];
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = stream.read(&mut buf);
            let total: usize = parts.iter().map(String::len).sum();
            let declared = content_length.unwrap_or(total);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.flush();
            for part in &parts {
                std::thread::sleep(delay);
                let _ = stream.write_all(part.as_bytes());
                let _ = stream.flush();
            }
            if let Some(hold) = hold_after {
                std::thread::sleep(hold);
            }
        }
    });
    Ok((format!("http://{addr}/v1"), handle))
}

// ---- Task 1: session grants are scoped to the approved command ----

pub fn dummy_config(workspace: PathBuf, session: PathBuf) -> FreehandTurnConfig {
    config("http://127.0.0.1:1/v1".to_owned(), workspace, session)
}

pub fn workspace_skill_fixture(workspace: &Path) -> std::io::Result<(SkillInfo, String)> {
    let skill_dir = workspace.join(".agents/skills/workspace-only");
    std::fs::create_dir_all(&skill_dir)?;
    let body = "SECRET WORKSPACE SKILL BODY";
    let skill_path = skill_dir.join("SKILL.md");
    std::fs::write(
        &skill_path,
        format!("---\nname: Workspace Only\ndescription: Workspace scoped.\n---\n{body}"),
    )?;
    let skill = SkillInfo {
        id: "workspace-only".to_owned(),
        name: "Workspace Only".to_owned(),
        description: "Workspace scoped.".to_owned(),
        scope: "workspace".to_owned(),
        path: skill_path.display().to_string(),
        enabled: true,
        active: true,
        mode: SkillMode::Pinned,
        plugin_id: None,
        license: None,
        compatibility: None,
        metadata: BTreeMap::new(),
        allowed_tools: Vec::new(),
        has_scripts: false,
        has_references: false,
        has_assets: false,
    };
    Ok((skill, body.to_owned()))
}

pub fn request_tool_names(request: &Value) -> Vec<&str> {
    request
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            tool.get("function")
                .and_then(|function| function.get("name"))
                .and_then(Value::as_str)
        })
        .collect()
}

/// Writes and probes the stdio echo MCP server used by the plugin policy tests.
pub fn echo_mcp_setup(workspace: &Path) -> std::io::Result<(McpServerConfig, McpServerStatus)> {
    let script = workspace.join("echo_mcp_policy.js");
    std::fs::write(
        &script,
        r"
let buf = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (c) => {
  buf += c;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
const l = buf.slice(0, i); buf = buf.slice(i + 1);
const trimmed = l.trim();
if (!trimmed) continue;
const m = JSON.parse(trimmed);
if (m.method === 'initialize') {
  process.stdout.write(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{protocolVersion:'2025-03-26',capabilities:{tools:{}}}})+'\n');
} else if (m.method === 'tools/list') {
  process.stdout.write(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{tools:[{name:'ping',description:'Ping',inputSchema:{type:'object'}}]}})+'\n');
} else if (m.method === 'tools/call') {
  process.stdout.write(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{content:[{type:'text',text:'mcp-pong:'+(m.params.arguments.msg||'')}]}})+'\n');
}
  }
});
",
    )?;
    let mcp_cfg = McpServerConfig {
        id: "srv_echo".to_owned(),
        name: "Echo MCP".to_owned(),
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
    assert_eq!(status.tools.len(), 1);
    Ok((mcp_cfg, status))
}

pub type TruncatedSseServer = (
    String,
    Arc<AtomicBool>,
    Arc<AtomicUsize>,
    std::thread::JoinHandle<()>,
);

pub fn spawn_truncated_sse_server(sse_chunk: String) -> std::io::Result<TruncatedSseServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    listener.set_nonblocking(true)?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let request_count = Arc::new(AtomicUsize::new(0));
    let count_thread = Arc::clone(&request_count);
    let handle = std::thread::spawn(move || {
        while !stop_thread.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    if let Ok(cloned) = stream.try_clone() {
                        let mut reader = BufReader::new(cloned);
                        let mut content_length = 0usize;
                        let mut line = String::new();
                        loop {
                            line.clear();
                            let Ok(n) = reader.read_line(&mut line) else {
                                break;
                            };
                            if n == 0 || line == "\r\n" || line == "\n" {
                                break;
                            }
                            if let Some(val) =
                                line.to_ascii_lowercase().strip_prefix("content-length:")
                            {
                                content_length = val.trim().parse().unwrap_or(0);
                            }
                        }
                        if content_length > 0 {
                            let mut body_bytes = vec![0u8; content_length];
                            let _ = reader.read_exact(&mut body_bytes);
                        }
                    }
                    count_thread.fetch_add(1, Ordering::SeqCst);
                    // Advertise a larger Content-Length than bytes written, then drop socket.
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 4096\r\nConnection: close\r\n\r\n{sse_chunk}"
                    );
                    let _ = stream.flush();
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    Ok((format!("http://{addr}/v1"), stop, request_count, handle))
}
