//! Mock executors, providers, and base FREEHAND test config helpers.

use super::*;

pub struct MockResponse {
    pub status: u16,
    pub body: String,
}

impl MockResponse {
    pub fn ok(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            body: body.into(),
        }
    }

    pub fn status(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            body: body.into(),
        }
    }
}

pub struct MockServer {
    pub base_url: String,
    pub stop: Arc<AtomicBool>,
    pub requests: Arc<Mutex<Vec<Value>>>,
    pub handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    pub fn start(responses: Vec<MockResponse>) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_thread = Arc::clone(&requests);
        let handle = std::thread::spawn(move || {
            let mut index = 0usize;
            while !stop_thread.load(Ordering::Relaxed) && index < responses.len() {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let Ok(cloned) = stream.try_clone() else {
                            break;
                        };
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
                        let mut body_bytes = vec![0u8; content_length];
                        if content_length > 0 {
                            let _ = reader.read_exact(&mut body_bytes);
                        }
                        let parsed =
                            serde_json::from_slice::<Value>(&body_bytes).unwrap_or(Value::Null);
                        if let Ok(mut guard) = requests_thread.lock() {
                            guard.push(parsed);
                        }
                        let response = &responses[index];
                        index += 1;
                        let content_type = if response.body.trim_start().starts_with('{') {
                            "application/json"
                        } else {
                            "text/event-stream"
                        };
                        let reason = if response.status == 200 {
                            "OK"
                        } else {
                            "Error"
                        };
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            response.status,
                            response.body.len(),
                            response.body
                        );
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => {
                        if stop_thread.load(Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
        });
        Ok(Self {
            base_url: format!("http://{addr}/v1"),
            stop,
            requests,
            handle: Some(handle),
        })
    }

    pub fn finish(mut self) -> Vec<Value> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        match self.requests.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
}

pub type ExecHandler =
    Box<dyn Fn(&str, u64, &AtomicBool) -> Result<BashExecResult, String> + Send + Sync>;

pub struct MockExecutor {
    pub handler: ExecHandler,
    pub calls: Mutex<Vec<(String, u64)>>,
}

impl MockExecutor {
    pub fn new(
        handler: impl Fn(&str, u64, &AtomicBool) -> Result<BashExecResult, String>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            handler: Box::new(handler),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn successful() -> Self {
        Self::new(|_, _, _| {
            Ok(BashExecResult {
                output: "ok".to_owned(),
                exit_code: Some(0),
                ..BashExecResult::default()
            })
        })
    }

    pub fn calls(&self) -> Vec<(String, u64)> {
        match self.calls.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
}

impl BashExecutor for MockExecutor {
    fn execute(
        &self,
        command: &str,
        timeout_s: u64,
        cancel: &AtomicBool,
    ) -> Result<BashExecResult, String> {
        if let Ok(mut guard) = self.calls.lock() {
            guard.push((command.to_owned(), timeout_s));
        }
        (self.handler)(command, timeout_s, cancel)
    }
}

pub fn temp_dirs() -> std::io::Result<(PathBuf, PathBuf)> {
    let base = std::env::temp_dir().join(format!("openagent-freehand-test-{}", new_id("t")));
    let workspace = base.join("workspace");
    let session = base.join("session");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&session)?;
    Ok((workspace, session))
}

pub fn host_policy_for_root(workspace_root: &Path) -> Result<EffectivePolicy, String> {
    let root = WorkspaceRoot::new(workspace_root)?;
    Ok(EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![root.clone()],
        fs_write_roots: vec![root],
        network: NetworkPolicy::Deny,
        env: crate::policy::baseline_host_env_allowlist(),
        host_execution: HostExecution::Allowed,
        sandbox_required: SandboxRequirement::NotRequired,
    })
}

pub fn config(base_url: String, workspace: PathBuf, session: PathBuf) -> FreehandTurnConfig {
    FreehandTurnConfig {
        session_id: SessionId::new(new_id("sess")),
        workspace_root: workspace,
        base_url,
        api_key: None,
        auth_mode: AuthHeaderMode::Bearer,
        model: "freehand-mock".to_owned(),
        max_retries: 0,
        permission_mode: PermissionMode::Bypass,
        bypass_enabled: true,
        persistent_rules: Vec::new(),
        deny_rules: Vec::new(),
        session_allowed: BTreeSet::new(),
        workspace_trust: WorkspaceTrust::trusted(0),
        freehand: FreehandConfig::default(),
        session_dir: Some(session),
        user_prompt: "solve the task".to_owned(),
        initial_transcript: None,
        memory_context: None,
        workspace_instructions: None,
        initial_session_usage: SessionUsage::default(),
        run_id: None,
        context_window_limit: 0,
        data_dir: None,
        extensions: None,
        sqlite_store: None,
        boot_id: None,
        pinned_policy_generation: Some(PolicyGeneration::initial()),
        live_policy_generation: Some(Arc::new(std::sync::atomic::AtomicU64::new(
            PolicyGeneration::initial().value(),
        ))),
        gateway: None,
        gateway_handle: None,
        policy_epoch: None,
        execution_mode: crate::gateway::handle::ExecutionMode::Legacy,
    }
}

/// Runs one Freehand turn and replies to each `PermissionNeeded` event with
/// the exact 6-field approval identity copied from the prompt.
pub fn run_events_with_decisions(
    cfg: &FreehandTurnConfig,
    executor: &dyn BashExecutor,
    decisions: Vec<(PermissionDecision, bool)>,
) -> Vec<AgentEvent> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel = CancelHandle::new();
    let cancel_ref = &cancel;
    let mut events = Vec::new();
    let mut queue = std::collections::VecDeque::from(decisions);
    std::thread::scope(|scope| {
        let handle = scope.spawn(move || {
            run_freehand_turn(cfg, executor, &tx, &perm_rx, cancel_ref);
        });
        while let Ok(event) = rx.recv_timeout(Duration::from_secs(10)) {
            let reply = if let AgentEvent::PermissionNeeded { ref request } = event {
                queue.pop_front().map(|(decision, confirmed)| {
                    let resp = if confirmed {
                        PermissionResponse::user_confirmed(decision, request.policy_generation)
                    } else {
                        PermissionResponse::new(decision, request.policy_generation)
                    };
                    resp.with_identity(request)
                })
            } else {
                None
            };
            let finished = matches!(event, AgentEvent::Finished { .. });
            events.push(event);
            if let Some(resp) = reply {
                let _ = perm_tx.send(resp);
            }
            if finished {
                break;
            }
        }
        drop(perm_tx);
        let _ = handle.join();
    });
    events
}
