use super::super::{
    AgentEvent, AgentExecutionState, MessageId, Ordering, ProviderRetryDecision, TurnRunContext,
    TurnState, Value, classify_provider_retry, emit_harness_notice, is_stream_options_error, json,
    retry_delay, sleep_with_cancel, strip_reasoning_content_from_transcript, try_apply_auth,
    try_emergency_compact,
};
use crate::session::freehand::recovery::{
    PostToolPayloadRejected, is_context_overflow_error, is_reasoning_content_error,
};

const MAX_HTTP_ERROR_READ_BYTES: usize = 64 * 1024;
const MAX_HTTP_ERROR_EXCERPT_CHARS: usize = 400;

fn scrub_stream_error(raw: &str, api_key: Option<&str>, secret_values: &[String]) -> String {
    let mut extra = secret_values.to_vec();
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        extra.push(key.to_owned());
    }
    crate::secrets::scrub_text_with_registry(raw, &extra)
}

fn read_bounded_scrubbed_error(
    resp: reqwest::blocking::Response,
    status: u16,
    api_key: Option<&str>,
    secret_values: &[String],
) -> (String, String) {
    use std::io::Read as _;
    let mut buf = Vec::new();
    let _ = resp
        .take(MAX_HTTP_ERROR_READ_BYTES as u64 + 1)
        .read_to_end(&mut buf);
    let truncated = buf.len() > MAX_HTTP_ERROR_READ_BYTES;
    if truncated {
        buf.truncate(MAX_HTTP_ERROR_READ_BYTES);
    }
    let mut raw = String::from_utf8_lossy(&buf).into_owned();
    if truncated {
        // Drop incomplete trailing line (or token if single-line) so a secret
        // split right at 64 KiB cannot leak a partial prefix.
        if let Some(pos) = raw.rfind('\n') {
            raw.truncate(pos);
        } else if let Some(pos) = raw.rfind(|c: char| c.is_ascii_whitespace()) {
            raw.truncate(pos);
        } else {
            raw.clear();
        }
    }
    let scrubbed_full = scrub_stream_error(&raw, api_key, secret_values);
    let excerpt: String = scrubbed_full
        .chars()
        .take(MAX_HTTP_ERROR_EXCERPT_CHARS)
        .collect();
    let display = if truncated {
        format!("Provider error HTTP {status}: {excerpt}... [error body truncated at 64 KiB]")
    } else {
        format!("Provider error HTTP {status}: {excerpt}")
    };
    (display, scrubbed_full)
}

pub(in crate::session::freehand::turn) enum HttpStreamOutcome {
    Response(reqwest::blocking::Response, u32),
    RetryTurn,
    Cancelled,
    PostToolRejected(PostToolPayloadRejected),
    Failed(String),
}

pub(in crate::session::freehand::turn) fn open_openai_stream(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    request_messages: &Value,
    msg_id: &MessageId,
) -> HttpStreamOutcome {
    let outbound_messages = if state.reasoning_content_stripped {
        let mut cloned = request_messages.clone();
        let _ = strip_reasoning_content_from_transcript(&mut cloned);
        cloned
    } else {
        request_messages.clone()
    };
    let mut body = json!({
        "model": ctx.config.model,
        "messages": outbound_messages,
        "stream": true,
        "tools": ctx.tools.clone(),
        "tool_choice": "auto",
    });
    let allow_stream_usage = ctx
        .config
        .gateway
        .as_ref()
        .is_none_or(|g| g.capabilities.stream_usage);
    if !state.stream_options_disabled
        && allow_stream_usage
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert(
            "stream_options".to_owned(),
            json!({ "include_usage": true }),
        );
    }
    if let Some(gw) = &ctx.config.gateway
        && let Some(obj) = body.as_object_mut()
    {
        if gw.capabilities.parallel_tool_calls {
            obj.insert(
                "parallel_tool_calls".to_owned(),
                Value::Bool(gw.enable_parallel_tool_calls),
            );
        }
        let gen_params = gw.generation.validated();
        if gw.capabilities.supports_temperature
            && let Some(temp) = gen_params.temperature
        {
            obj.insert("temperature".to_owned(), json!(temp));
        }
        if gw.capabilities.supports_top_p
            && let Some(top_p) = gen_params.top_p
        {
            obj.insert("top_p".to_owned(), json!(top_p));
        }
        if let Some(max_out) = gen_params.max_output_tokens {
            let key = if gw.capabilities.uses_max_completion_tokens {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            obj.insert(key.to_owned(), json!(max_out));
        }
        if gw.capabilities.supports_stop && !gen_params.stop_sequences.is_empty() {
            obj.insert("stop".to_owned(), json!(gen_params.stop_sequences));
        }
    }
    if let Some(effort) = ctx.config.freehand.reasoning_effort
        && ctx
            .config
            .gateway
            .as_ref()
            .is_none_or(|g| g.capabilities.reasoning)
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("reasoning_effort".to_owned(), json!(effort));
    }

    let mut resp_opt = None;
    let mut accepted_attempt = 0u32;
    let mut last_err = String::new();
    let mut schema_reject: Option<(u16, String, String)> = None;
    let mut fatal = false;
    for attempt in 0..=ctx.max_retries {
        if ctx.cancel.load(Ordering::Relaxed) {
            break;
        }
        if attempt > 0 {
            let _ = ctx
                .events
                .send(AgentEvent::StateChange(AgentExecutionState::Recovering));
            if sleep_with_cancel(retry_delay(attempt), ctx.cancel) {
                break;
            }
        }
        let request_span =
            tracing::info_span!("provider_request", model = %ctx.config.model, attempt);
        let _request_guard = request_span.enter();
        let Some(http_client) = ctx.client else {
            return HttpStreamOutcome::Failed("Legacy HTTP client unavailable.".to_owned());
        };
        let req = match try_apply_auth(
            http_client.post(ctx.endpoint).json(&body),
            ctx.config.api_key.as_deref(),
            ctx.config.auth_mode,
            &ctx.config.base_url,
        ) {
            Ok(req) => req,
            Err(err) => return HttpStreamOutcome::Failed(err.to_string()),
        };
        match req.send() {
            Ok(resp) if resp.status().is_success() => {
                tracing::debug!(status = resp.status().as_u16(), "provider stream accepted");
                accepted_attempt = attempt;
                resp_opt = Some(resp);
                break;
            }
            Ok(resp) => {
                let status = resp.status().as_u16();
                tracing::warn!(status, "provider stream rejected");
                let (err, scrubbed_body) = read_bounded_scrubbed_error(
                    resp,
                    status,
                    ctx.config.api_key.as_deref(),
                    ctx.secret_values_owned,
                );
                if status == 400 || status == 422 {
                    schema_reject = Some((status, err, scrubbed_body));
                    break;
                }
                last_err = err;
                if classify_provider_retry(Some(status), false, false, false)
                    != ProviderRetryDecision::Retry
                {
                    fatal = true;
                    break;
                }
            }
            Err(err) => {
                let raw_err = format!("Request failed: {err}");
                let scrubbed = scrub_stream_error(
                    &raw_err,
                    ctx.config.api_key.as_deref(),
                    ctx.secret_values_owned,
                );
                tracing::warn!("provider stream request failed: {scrubbed}");
                last_err = scrubbed;
                if classify_provider_retry(None, err.is_connect(), false, false)
                    != ProviderRetryDecision::Retry
                {
                    fatal = true;
                    break;
                }
            }
        }
    }
    if ctx.cancel.load(Ordering::Relaxed) {
        return HttpStreamOutcome::Cancelled;
    }
    if let Some(resp) = resp_opt {
        return HttpStreamOutcome::Response(resp, accepted_attempt);
    }
    if let Some((status, api_error, raw_body)) = schema_reject {
        return handle_schema_reject(ctx, state, msg_id, status, api_error, &raw_body);
    }
    let err = if fatal || last_err.is_empty() {
        if last_err.is_empty() {
            "Request failed without provider response.".to_owned()
        } else {
            last_err
        }
    } else {
        last_err
    };
    HttpStreamOutcome::Failed(err)
}

fn handle_schema_reject(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    msg_id: &MessageId,
    status: u16,
    api_error: String,
    raw_body: &str,
) -> HttpStreamOutcome {
    if !state.stream_options_disabled && is_stream_options_error(status, raw_body) {
        state.stream_options_disabled = true;
        let _ = ctx.events.send(AgentEvent::MessageEnd {
            message_id: msg_id.clone(),
            error: None,
        });
        return HttpStreamOutcome::RetryTurn;
    }
    if !state.reasoning_content_stripped && is_reasoning_content_error(status, raw_body) {
        // Q4: Strip reasoning_content on the outbound request clone only; never
        // destructively mutate persisted transcript.json on disk.
        state.reasoning_content_stripped = true;
        let _ = ctx.events.send(AgentEvent::MessageEnd {
            message_id: msg_id.clone(),
            error: None,
        });
        return HttpStreamOutcome::RetryTurn;
    }
    if !state.overflow_compact_retried && is_context_overflow_error(status, raw_body) {
        state.overflow_compact_retried = true;
        return match try_emergency_compact(
            ctx.transcript_path,
            ctx.session_dir,
            &mut state.transcript,
            ctx.events,
            ctx.config,
            crate::session::freehand::compaction::EmergencyCompactOptions {
                reason: "provider context overflow",
                cancel: ctx.cancel_handle,
                preserve_active_batch: true,
            },
        ) {
            Ok(_) => {
                state.last_prompt_tokens_if_unmodified = None;
                state.transcript_revision = state.transcript_revision.saturating_add(1);
                state.committer.refresh_cache_from_disk(ctx.transcript_path);
                let _ = ctx.events.send(AgentEvent::MessageEnd {
                    message_id: msg_id.clone(),
                    error: None,
                });
                HttpStreamOutcome::RetryTurn
            }
            Err(comp_err) => HttpStreamOutcome::Failed(format!(
                "{api_error} (emergency compaction failed: {comp_err})"
            )),
        };
    }
    if !state.last_batch_tool_ids.is_empty() {
        let rejected = PostToolPayloadRejected::new(status, api_error);
        emit_harness_notice(
            ctx.events,
            &ctx.config.session_id,
            &ctx.config.model,
            String::new(),
            Some(rejected.to_user_message()),
        );
        return HttpStreamOutcome::PostToolRejected(rejected);
    }
    HttpStreamOutcome::Failed(api_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::freehand::IncrementalToolCommitter;
    use crate::session::freehand::config::FreehandTurnConfig;
    use openagent_protocol::{
        AuthHeaderMode, FreehandConfig, PermissionMode, SessionId, SessionUsage,
    };
    use std::collections::BTreeMap;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::{Mutex, mpsc};
    use std::time::Instant;

    fn spawn_error_server(
        status: u16,
        body: String,
    ) -> Result<(String, std::thread::JoinHandle<()>), String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let addr = listener.local_addr().map_err(|e| e.to_string())?;
        let handle = std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0_u8; 4096];
            let _ = stream.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 {status} Error\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        });
        Ok((format!("http://{addr}"), handle))
    }

    fn run_error_call(status: u16, body: String) -> Result<String, String> {
        let (base_url, srv) = spawn_error_server(status, body)?;
        let client = reqwest::blocking::Client::new();
        let (tx, _rx) = mpsc::channel();
        let (_perm_tx, perm_rx) = mpsc::channel();
        let cancel_handle = crate::gateway::handle::CancelHandle::new();
        let config = FreehandTurnConfig {
            session_id: SessionId::new("imp25"),
            workspace_root: PathBuf::from("."),
            base_url: base_url.clone(),
            api_key: None,
            auth_mode: AuthHeaderMode::None,
            model: "test".to_owned(),
            max_retries: 0,
            permission_mode: PermissionMode::default(),
            bypass_enabled: false,
            persistent_rules: Vec::new(),
            deny_rules: Vec::new(),
            session_allowed: std::collections::BTreeSet::new(),
            workspace_trust: openagent_protocol::policy::WorkspaceTrust::untrusted(),
            pinned_policy_generation: None,
            live_policy_generation: None,
            freehand: FreehandConfig::default(),
            session_dir: None,
            user_prompt: String::new(),
            initial_transcript: None,
            memory_context: None,
            workspace_instructions: None,
            initial_session_usage: SessionUsage::default(),
            run_id: None,
            context_window_limit: 8192,
            data_dir: None,
            extensions: None,
            sqlite_store: None,
            boot_id: None,
            gateway: None,
            gateway_handle: None,
            policy_epoch: None,
            execution_mode: crate::gateway::handle::ExecutionMode::Legacy,
        };
        let policy_request = crate::session::freehand::policy::build_policy_request(
            &config,
            "run-imp25",
            &config.session_allowed,
            0,
        );
        let endpoint = format!("{base_url}/chat/completions");
        let tools = json!([]);
        let secrets = Vec::new();
        let initial_usage = SessionUsage::default();
        let active_subagents = Mutex::new(BTreeMap::new());
        let bundle = crate::session::freehand::expected_trusted_inputs(&config).assemble();
        let executor = crate::session::freehand::HostShellExecutor::new(
            config.freehand.clone(),
            config.workspace_root.clone(),
            PathBuf::from("."),
        );
        let ctx = TurnRunContext {
            config: &config,
            executor: &executor,
            events: &tx,
            decisions: &perm_rx,
            cancel_handle: &cancel_handle,
            cancel: cancel_handle.legacy_flag_ref(),
            client: Some(&client),
            endpoint: &endpoint,
            run_id: "run-imp25",
            pinned_generation: openagent_protocol::policy::PolicyGeneration::initial(),
            initial_session_usage: &initial_usage,
            active_subagents: &active_subagents,
            session_dir: std::path::Path::new("."),
            transcript_path: std::path::Path::new("."),
            backup_path: std::path::Path::new("."),
            bundle: &bundle,
            tools: &tools,
            resolved_mcp_tools: &[],
            secret_values_owned: &secrets,
            max_retries: 0,
            context_limit: 8192,
            started: Instant::now(),
            run_recovery_budget: None,
            budget_ledger: None,
        };
        let mut state = TurnState {
            policy_request,
            session_allowed: std::collections::BTreeSet::new(),
            new_permanent_rules: Vec::new(),
            run_usage: crate::session::freehand::RunUsage::default(),
            transcript: json!([]),
            turn: 0,
            last_batch_tool_ids: Vec::new(),
            stream_options_disabled: false,
            reasoning_content_stripped: false,
            overflow_compact_retried: false,
            emergency_compacted_this_turn: false,
            last_prompt_tokens_if_unmodified: None,
            transcript_revision: 0,
            logical_turn_id: 1,
            committer: IncrementalToolCommitter::new(1, "imp25".to_owned()),
            consecutive_tool_failures: 0,
            last_tool_signature: None,
            repeated_tool_calls: 0,
            run_lease: None,
        };
        let out = open_openai_stream(&ctx, &mut state, &json!([]), &MessageId::new("m1"));
        let _ = srv.join();
        match out {
            HttpStreamOutcome::Failed(err) => Ok(err),
            _ => Err("expected HttpStreamOutcome::Failed".to_owned()),
        }
    }

    #[test]
    fn imp25_http_error_scrubs_secret_spanning_char_400_and_bounds_64kib() -> Result<(), String> {
        let secret = "sk-or-v1-boundarySpanSecret123456";
        let pad = "a".repeat(390);
        let body_span = format!("{pad}{secret} trailing");
        let err_span = run_error_call(500, body_span)?;
        assert!(
            !err_span.contains("sk-or-v1-"),
            "IMP-25: secret prefix spanning char 400 leaked: {err_span}"
        );
        assert!(
            err_span.contains("[REDACTED]"),
            "missing marker: {err_span}"
        );

        let body_huge = format!("{}END_OVER_64K", "b".repeat(70 * 1024));
        let err_huge = run_error_call(500, body_huge)?;
        assert!(
            err_huge.contains("omitted") || err_huge.contains("truncated"),
            "IMP-25: >64 KiB body must include truncation/omission marker: {err_huge}"
        );
        Ok(())
    }
}
