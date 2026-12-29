//! Shared test harnesses, RAII temp-dir guards, deterministic mock HTTP servers,
//! and unified-mode Freehand configuration helpers for `phase4_integration`.

use openagent_protocol::policy::{PolicyGeneration, WorkspaceTrust};
use openagent_protocol::{
    AuthHeaderMode, FreehandConfig, ModelCapabilities, PermissionMode, PermissionResponse,
    ProviderId, SessionId, SessionUsage,
};
use openagent_runtime::gateway::handle::{
    CancelHandle, ExecutionMode, GatewayRuntimeConfig, GatewayRuntimeHandle, GatewayRuntimeLimits,
    PolicyEpochHandle,
};
use openagent_runtime::gateway::transport::GatewayExecutionConfig;
use openagent_runtime::instructions;
use openagent_runtime::{
    AgentEvent, BashExecResult, BashExecutor, FreehandTurnConfig, new_id, run_freehand_turn,
};
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub struct TempDirGuard {
    pub path: PathBuf,
}

impl TempDirGuard {
    pub fn new(prefix: &str) -> Result<Self, String> {
        let dir = std::env::temp_dir().join(format!("openagent-b1-{prefix}-{}", new_id("tmp")));
        std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir: {e}"))?;
        Ok(Self { path: dir })
    }

    pub fn workspace_and_session(&self) -> Result<(PathBuf, PathBuf), String> {
        let ws = self.path.join("ws");
        let ses = self.path.join("ses");
        std::fs::create_dir_all(&ws).map_err(|e| format!("create ws dir: {e}"))?;
        std::fs::create_dir_all(&ses).map_err(|e| format!("create ses dir: {e}"))?;
        Ok((ws, ses))
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone)]
pub struct MockResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl MockResponse {
    pub fn ok_sse(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".to_owned(), "text/event-stream".to_owned())],
            body: body.into(),
        }
    }

    pub fn ok_json(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
            body: body.into(),
        }
    }

    pub fn status_with_headers(
        status: u16,
        headers: Vec<(String, String)>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            status,
            headers,
            body: body.into(),
        }
    }
}

pub struct MockHttpServer {
    pub base_url: String,
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<Value>>>,
    handle: Option<JoinHandle<()>>,
}

impl MockHttpServer {
    pub fn start(responses: Vec<MockResponse>) -> Result<Self, String> {
        let queue = Arc::new(Mutex::new(VecDeque::from(responses)));
        Self::start_with_handler(move |_body, _seq| {
            queue
                .lock()
                .ok()
                .and_then(|mut q| q.pop_front())
                .unwrap_or_else(|| MockResponse::status_with_headers(500, vec![], "exhausted"))
        })
    }

    pub fn start_with_handler(
        handler: impl Fn(&Value, usize) -> MockResponse + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind mock: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("nonblocking mock: {e}"))?;
        let addr = listener.local_addr().map_err(|e| format!("addr: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs_bg = Arc::clone(&requests);
        let seq = Arc::new(AtomicUsize::new(0));
        let handler = Arc::new(handler);

        let handle = thread::spawn(move || {
            let mut workers = Vec::new();
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if stop_bg.load(Ordering::Acquire) {
                            break;
                        }
                        let reqs_bg = Arc::clone(&reqs_bg);
                        let seq = Arc::clone(&seq);
                        let handler = Arc::clone(&handler);
                        workers.push(thread::spawn(move || {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            if let Some(body) = read_http_json_body(&mut stream) {
                                if let Ok(mut list) = reqs_bg.lock() {
                                    list.push(body.clone());
                                }
                                let idx = seq.fetch_add(1, Ordering::SeqCst);
                                let resp = handler(&body, idx);
                                write_http_response(&mut stream, &resp);
                            }
                        }));
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
            for w in workers {
                let _ = w.join();
            }
        });

        Ok(Self {
            base_url: format!("http://{addr}/v1"),
            addr,
            stop,
            requests,
            handle: Some(handle),
        })
    }

    pub fn finish(mut self) -> Vec<Value> {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        self.requests.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_http_json_body(stream: &mut TcpStream) -> Option<Value> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }
    let headers = String::from_utf8_lossy(&raw[..header_end]).to_ascii_lowercase();
    let content_len = headers
        .lines()
        .find_map(|line| {
            line.strip_prefix("content-length:")
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    while raw.len() < header_end + content_len {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    let body_slice = &raw[header_end..(header_end + content_len).min(raw.len())];
    if body_slice.is_empty() {
        Some(Value::Null)
    } else {
        Some(serde_json::from_slice(body_slice).unwrap_or(Value::Null))
    }
}

fn write_http_response(stream: &mut TcpStream, resp: &MockResponse) {
    let reason = match resp.status {
        200 => "OK",
        400 => "Bad Request",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let mut header_block = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        resp.status,
        resp.body.len()
    );
    for (k, v) in &resp.headers {
        use std::fmt::Write as _;
        let _ = write!(header_block, "{k}: {v}\r\n");
    }
    header_block.push_str("\r\n");
    let _ = stream.write_all(header_block.as_bytes());
    let _ = stream.write_all(resp.body.as_bytes());
    let _ = stream.flush();
}

pub struct MockBashExecutor<F>(pub F);

impl<F> BashExecutor for MockBashExecutor<F>
where
    F: Fn(&str, &AtomicBool) -> Result<BashExecResult, String> + Send + Sync,
{
    fn execute(
        &self,
        command: &str,
        _timeout_secs: u64,
        cancel: &AtomicBool,
    ) -> Result<BashExecResult, String> {
        (self.0)(command, cancel)
    }
}

pub fn ok_executor()
-> MockBashExecutor<impl Fn(&str, &AtomicBool) -> Result<BashExecResult, String> + Send + Sync> {
    MockBashExecutor(|cmd: &str, _cancel: &AtomicBool| {
        Ok(BashExecResult {
            output: format!("ran:{cmd}"),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    })
}

pub fn unified_handle() -> Result<GatewayRuntimeHandle, String> {
    GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits: GatewayRuntimeLimits::default(),
        execution_mode: ExecutionMode::Unified,
    })
    .map_err(|e| format!("start GatewayRuntimeHandle: {e}"))
}

pub fn unified_config(
    base_url: String,
    workspace: PathBuf,
    session: PathBuf,
    handle: Option<GatewayRuntimeHandle>,
    api_kind: openagent_protocol::messages::ApiKind,
    streaming: bool,
) -> FreehandTurnConfig {
    let mut cfg = FreehandTurnConfig {
        session_id: SessionId::new(new_id("sess")),
        workspace_root: workspace,
        base_url,
        api_key: Some("sk-b1-test".to_owned()),
        auth_mode: match api_kind {
            openagent_protocol::messages::ApiKind::AnthropicMessages => {
                AuthHeaderMode::ApiKeyHeader
            }
            openagent_protocol::messages::ApiKind::GeminiGenerateContent => {
                AuthHeaderMode::GoogleApiKeyHeader
            }
            _ => AuthHeaderMode::Bearer,
        },
        model: "test-model".to_owned(),
        max_retries: 2,
        permission_mode: PermissionMode::Bypass,
        bypass_enabled: true,
        persistent_rules: Vec::new(),
        deny_rules: Vec::new(),
        session_allowed: BTreeSet::new(),
        workspace_trust: WorkspaceTrust::trusted(1),
        pinned_policy_generation: Some(PolicyGeneration::INITIAL),
        live_policy_generation: None,
        freehand: FreehandConfig {
            max_tool_result_chars: 20_000,
            max_session_tokens: 0,
            max_consecutive_tool_failures: 5,
            ..FreehandConfig::default()
        },
        session_dir: Some(session),
        user_prompt: "Execute the requested task.".to_owned(),
        initial_transcript: None,
        memory_context: None,
        workspace_instructions: None,
        initial_session_usage: SessionUsage::default(),
        run_id: None,
        context_window_limit: 100_000,
        data_dir: None,
        extensions: None,
        sqlite_store: None,
        boot_id: None,
        gateway: Some(GatewayExecutionConfig {
            provider_id: ProviderId::new("prov-b1"),
            connection_id: Some("conn-b1".to_owned()),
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
        execution_mode: ExecutionMode::Unified,
    };
    if api_kind == openagent_protocol::messages::ApiKind::GeminiGenerateContent {
        "gemini-2.5-pro".clone_into(&mut cfg.model);
    }
    cfg
}

pub fn run_events(cfg: &FreehandTurnConfig, executor: &dyn BashExecutor) -> Vec<AgentEvent> {
    run_with_hooks(cfg, executor, &CancelHandle::new(), |_, _| {})
}

pub fn run_with_hooks(
    cfg: &FreehandTurnConfig,
    executor: &dyn BashExecutor,
    cancel: &CancelHandle,
    mut on_event: impl FnMut(&AgentEvent, &std::sync::mpsc::Sender<PermissionResponse>) + Send,
) -> Vec<AgentEvent> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    let mut events = Vec::new();
    std::thread::scope(|scope| {
        let worker = scope.spawn(move || {
            run_freehand_turn(cfg, executor, &tx, &perm_rx, cancel);
        });
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(15)) {
            on_event(&ev, &perm_tx);
            let done = matches!(ev, AgentEvent::Finished { .. });
            events.push(ev);
            if done {
                break;
            }
        }
        drop(perm_tx);
        let _ = worker.join();
    });
    events
}

pub fn finished_outcome(events: &[AgentEvent]) -> Result<(bool, Option<String>, u64), String> {
    events
        .iter()
        .rev()
        .find_map(|ev| match ev {
            AgentEvent::Finished {
                ok,
                error,
                run_usage,
                ..
            } => Some((*ok, error.clone(), run_usage.total_tokens())),
            _ => None,
        })
        .ok_or_else(|| "missing Finished event".to_owned())
}

pub fn load_transcript_messages(path: &Path) -> Result<Vec<Value>, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("read transcript: {e}"))?;
    let val: Value = serde_json::from_str(&raw).map_err(|e| format!("parse transcript: {e}"))?;
    if instructions::is_v2_transcript(&val) {
        instructions::transcript_messages(&val)
            .map(<[Value]>::to_vec)
            .ok_or_else(|| "v2 transcript missing messages".to_owned())
    } else {
        val.as_array()
            .cloned()
            .ok_or_else(|| "transcript is neither v2 nor array".to_owned())
    }
}
