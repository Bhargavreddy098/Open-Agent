//! Shared OpenAI-compatible HTTP helpers, SSE chunk parsing, runtime event types,
//! provider model discovery, and lifecycle shell hooks.

use crate::secrets::redact_secrets;
use openagent_protocol::{
    AgentExecutionState, AuthHeaderMode, ChatMessage, HookConfig, HookExecutionRecord, HookTrigger,
    MessageId, ModelConfig, PermissionRequest, PlanStep, RunUsage, SubagentRecord, ToolCallRecord,
};
use reqwest::blocking::Client;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// Normalizes OpenAI-compatible provider base URLs (handles `OpenRouter`, Bifrost, `DeepSeek`, `OpenAI`).
pub fn normalize_api_base(raw: &str) -> String {
    let clean = raw.trim().trim_end_matches('/');
    if clean.is_empty() {
        return "https://openrouter.ai/api/v1".to_owned();
    }
    let lower = clean.to_lowercase();
    if lower.ends_with("/v1")
        || lower.ends_with("/api/v1")
        || lower.ends_with("/openai/v1")
        || lower.ends_with("/v1beta/openai")
    {
        clean.to_owned()
    } else if lower.contains("openrouter.ai") && !lower.contains("/api") {
        format!("{clean}/api/v1")
    } else {
        format!("{clean}/v1")
    }
}

pub(crate) fn build_client(timeout_secs: u64) -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))
}

/// Builds the HTTP client used for streaming provider responses.
///
/// Unlike [`build_client`], this sets only a connect timeout and deliberately
/// omits a total request timeout: a total timeout would cut off any streamed
/// response that runs longer than the budget, even while deltas keep arriving.
/// Streaming liveness is instead enforced by the harness stall watchdog in
/// `freehand.rs`, which aborts a stream when no SSE data arrives for the
/// configured stall limit.
pub(crate) fn build_stream_client() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))
}

pub(crate) fn retry_delay(attempt: u32) -> Duration {
    Duration::from_millis(600 * u64::from(attempt))
}

pub(crate) fn is_context_overflow_error(status: u16, body: &str) -> bool {
    if !matches!(status, 400 | 422) {
        return false;
    }
    let lower = body.to_lowercase();
    lower.contains("context length")
        || lower.contains("token limit")
        || lower.contains("maximum context")
        || lower.contains("prompt is too long")
        || lower.contains("exceeds context")
}

pub(crate) fn is_stream_options_error(status: u16, body: &str) -> bool {
    if !matches!(status, 400 | 422) {
        return false;
    }
    let lower = body.to_lowercase();
    lower.contains("stream_options") || lower.contains("include_usage")
}

pub(crate) fn sleep_with_cancel(duration: Duration, cancel: &AtomicBool) -> bool {
    const SLICE: Duration = Duration::from_millis(50);
    let mut remaining = duration;
    while !remaining.is_zero() {
        if cancel.load(Ordering::Relaxed) {
            return true;
        }
        let step = remaining.min(SLICE);
        thread::sleep(step);
        remaining = remaining.saturating_sub(step);
    }
    cancel.load(Ordering::Relaxed)
}

pub(crate) fn apply_auth(
    req: reqwest::blocking::RequestBuilder,
    api_key: Option<&str>,
    auth_mode: AuthHeaderMode,
    base_url: &str,
) -> reqwest::blocking::RequestBuilder {
    let mut builder = req;
    if base_url.to_lowercase().contains("openrouter.ai") {
        builder = builder
            .header("HTTP-Referer", "https://github.com/openagent/desktop")
            .header("X-Title", "openagent");
    }
    let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) else {
        return builder;
    };
    match auth_mode {
        AuthHeaderMode::BifrostVirtualKey => builder.header("x-bf-vk", key),
        AuthHeaderMode::ApiKeyHeader => builder.header("x-api-key", key),
        AuthHeaderMode::None => builder,
        AuthHeaderMode::Bearer | _ => builder.bearer_auth(key),
    }
}

/// Fetches models from an OpenAI-compatible `/models` endpoint.
/// Prioritizes `DeepSeek` models at the top for convenient selection on `OpenRouter`.
pub fn fetch_provider_models(
    provider_name: &str,
    base_url: &str,
    api_key: Option<&str>,
    auth_mode: AuthHeaderMode,
) -> Result<Vec<ModelConfig>, String> {
    let client = build_client(25)?;
    let url = format!("{}/models", normalize_api_base(base_url));
    let span = tracing::info_span!("provider_request", provider = %provider_name, endpoint = %url);
    let _span_guard = span.enter();
    let req = apply_auth(client.get(&url), api_key, auth_mode, base_url);
    let resp = req
        .send()
        .map_err(|e| redact_secrets(&format!("Failed to reach {url}: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        tracing::warn!(status = status.as_u16(), provider = %provider_name, "provider models rejected");
        let body = resp.text().unwrap_or_default();
        return Err(redact_secrets(&format!(
            "HTTP {status}: {}",
            body.chars().take(240).collect::<String>()
        )));
    }
    let payload: Value = resp
        .json()
        .map_err(|e| format!("Invalid /models JSON payload: {e}"))?;
    let mut models = Vec::new();
    if let Some(items) = payload.get("data").and_then(Value::as_array) {
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_owned();
            let context_length = item.get("context_length").and_then(Value::as_u64);
            models.push(ModelConfig {
                id: id.to_owned(),
                name,
                provider: provider_name.to_owned(),
                context_length,
                is_favorite: id.to_lowercase().contains("deepseek"),
            });
        }
    }
    models.sort_by(|a, b| {
        let a_ds = a.id.to_lowercase().contains("deepseek");
        let b_ds = b.id.to_lowercase().contains("deepseek");
        b_ds.cmp(&a_ds).then_with(|| a.id.cmp(&b.id))
    });
    tracing::debug!(models = models.len(), "provider models loaded");
    Ok(models)
}

/// Real-time events emitted by the background harness worker thread to the GPUI UI.
#[derive(Clone, Debug)]
pub enum AgentEvent {
    /// Execution phase changed (drives morphing indicator & status bar).
    StateChange(AgentExecutionState),
    /// A new assistant message placeholder began streaming.
    MessageStart(ChatMessage),
    /// Content token appended to the active assistant message.
    Token {
        /// Message identifier receiving the delta.
        message_id: MessageId,
        /// Incremental text delta.
        delta: String,
    },
    /// Reasoning token appended to the active assistant message.
    Reasoning {
        /// Message identifier receiving the delta.
        message_id: MessageId,
        /// Incremental reasoning text delta.
        delta: String,
    },
    /// Tool call started or updated.
    ToolUpdate {
        /// Message identifier owning the tool call.
        message_id: MessageId,
        /// Updated tool call record.
        record: ToolCallRecord,
    },
    /// Live task plan updated via `update_plan`.
    PlanUpdate(Vec<PlanStep>),
    /// Tool execution requires explicit user approval.
    PermissionNeeded {
        /// Approval request metadata.
        request: PermissionRequest,
    },
    /// Parallel subagent status updated.
    SubagentUpdate(SubagentRecord),
    /// Lifecycle hook executed.
    HookExecuted(HookExecutionRecord),
    /// A workspace-mutating tool finished (UI should refresh git/files).
    WorkspaceMutated,
    /// Active assistant message finished streaming.
    MessageEnd {
        /// Message identifier finalized.
        message_id: MessageId,
        /// Optional error text if the message failed.
        error: Option<String>,
    },
    /// Whole turn finished (normal completion, cancel, or fatal error).
    Finished {
        /// Whether the turn completed cleanly without error.
        ok: bool,
        /// Optional terminal status or error message.
        error: Option<String>,
        /// Session-scoped tools newly approved during this turn.
        session_allowed: BTreeSet<String>,
        /// Permanent allow rules added during this turn.
        new_permanent_rules: Vec<String>,
        /// Per-run usage totals collected across the turn and any child subagents.
        run_usage: RunUsage,
    },
}

/// Parses a single `OpenAI` SSE `data:` line and returns the decoded JSON payload.
pub fn parse_openai_sse_data(line: &str) -> Option<Value> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return None;
    }
    let payload = trimmed.strip_prefix("data:")?.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return None;
    }
    serde_json::from_str::<Value>(payload).ok()
}

/// Runs all enabled `OnSessionStart` hooks for a workspace and returns their execution records.
pub fn run_session_start_hooks(
    hooks: &[HookConfig],
    workspace_root: &Path,
) -> Vec<HookExecutionRecord> {
    execute_hooks(hooks, HookTrigger::OnSessionStart, "", workspace_root)
}

/// Executes enabled lifecycle hooks matching `trigger` and `tool_name` with a timeout.
pub fn execute_hooks_with_timeout(
    hooks: &[HookConfig],
    trigger: HookTrigger,
    tool_name: &str,
    workspace_root: &Path,
    timeout: Duration,
) -> Vec<HookExecutionRecord> {
    let mut records = Vec::new();
    for hook in hooks {
        if !hook.enabled || hook.trigger != trigger {
            continue;
        }
        let matcher = hook.matcher.trim();
        if !matcher.is_empty() && !tool_name.contains(matcher) && matcher != "*" {
            continue;
        }
        let start = Instant::now();
        #[cfg(target_os = "windows")]
        let mut cmd = {
            use std::os::windows::process::CommandExt as _;
            let mut c = Command::new("powershell.exe");
            c.creation_flags(0x0800_0000);
            c.args(["-NoProfile", "-Command", &hook.command]);
            c
        };
        #[cfg(not(target_os = "windows"))]
        let mut cmd = {
            let mut c = Command::new("sh");
            c.args(["-c", &hook.command]);
            c
        };
        cmd.current_dir(workspace_root)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        let (ok, output) = match cmd.spawn() {
            Ok(mut child) => {
                let deadline = Instant::now() + timeout;
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => {
                            let res = child.wait_with_output();
                            break match res {
                                Ok(out) => {
                                    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                                    let e = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                                    let combined = if s.is_empty() { e } else { s };
                                    (
                                        out.status.success(),
                                        combined.chars().take(400).collect::<String>(),
                                    )
                                }
                                Err(err) => (false, format!("Hook failed: {err}")),
                            };
                        }
                        Ok(None) => {
                            if Instant::now() >= deadline {
                                let _ = child.kill();
                                let _ = child.wait();
                                break (
                                    false,
                                    format!("Hook timed out after {} ms.", timeout.as_millis()),
                                );
                            }
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        Err(err) => break (false, format!("Hook wait failed: {err}")),
                    }
                }
            }
            Err(err) => (false, format!("Hook failed: {err}")),
        };
        let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        records.push(HookExecutionRecord {
            hook_id: hook.id.clone(),
            name: hook.name.clone(),
            trigger,
            ok,
            output,
            duration_ms,
        });
    }
    records
}

fn execute_hooks(
    hooks: &[HookConfig],
    trigger: HookTrigger,
    tool_name: &str,
    workspace_root: &Path,
) -> Vec<HookExecutionRecord> {
    execute_hooks_with_timeout(
        hooks,
        trigger,
        tool_name,
        workspace_root,
        Duration::from_secs(30),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        is_context_overflow_error, is_stream_options_error, parse_openai_sse_data,
        run_session_start_hooks, sleep_with_cancel,
    };
    use crate::store::new_id;
    use openagent_protocol::{HookConfig, HookId, HookTrigger};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    fn temp_workspace() -> std::io::Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("openagent-hooks-test-{}", new_id("w")));
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn session_start_hooks_run_enabled_and_skip_disabled() -> std::io::Result<()> {
        let root = temp_workspace()?;
        #[cfg(target_os = "windows")]
        let write_cmd = |file: &str| format!("Set-Content -Path '{file}' -Value 'ran'");
        #[cfg(not(target_os = "windows"))]
        let write_cmd = |file: &str| format!("touch '{file}'");

        let hooks = vec![
            HookConfig {
                id: HookId::new("hook_on"),
                name: "Enabled".to_owned(),
                trigger: HookTrigger::OnSessionStart,
                matcher: String::new(),
                command: write_cmd("ran.txt"),
                enabled: true,
                plugin_id: None,
            },
            HookConfig {
                id: HookId::new("hook_off"),
                name: "Disabled".to_owned(),
                trigger: HookTrigger::OnSessionStart,
                matcher: String::new(),
                command: write_cmd("skipped.txt"),
                enabled: false,
                plugin_id: None,
            },
        ];
        let records = run_session_start_hooks(&hooks, &root);
        assert_eq!(records.len(), 1);
        assert!(records[0].ok);
        assert!(root.join("ran.txt").exists());
        assert!(!root.join("skipped.txt").exists());
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn context_overflow_error_matches_status_and_phrases() {
        assert!(is_context_overflow_error(
            400,
            "This model's maximum context length is 128000 tokens."
        ));
        assert!(is_context_overflow_error(
            422,
            "Request exceeds TOKEN LIMIT for model"
        ));
        assert!(is_context_overflow_error(
            400,
            "Prompt is too long: 210000 > 200000"
        ));
        assert!(is_context_overflow_error(
            422,
            "Input exceeds context window"
        ));
        assert!(is_context_overflow_error(
            400,
            "MAXIMUM CONTEXT size reached"
        ));
        assert!(!is_context_overflow_error(
            500,
            "maximum context length exceeded"
        ));
        assert!(!is_context_overflow_error(400, "invalid api key"));
    }

    #[test]
    fn stream_options_error_matches_status_and_keywords() {
        assert!(is_stream_options_error(
            400,
            "Unrecognized request argument supplied: stream_options"
        ));
        assert!(is_stream_options_error(
            422,
            "Unsupported field INCLUDE_USAGE"
        ));
        assert!(!is_stream_options_error(
            502,
            "stream_options not supported"
        ));
        assert!(!is_stream_options_error(400, "bad temperature value"));
    }

    #[test]
    fn sleep_with_cancel_returns_false_when_full_duration_elapses() {
        let cancel = AtomicBool::new(false);
        let start = Instant::now();
        assert!(!sleep_with_cancel(Duration::from_millis(60), &cancel));
        assert!(start.elapsed() >= Duration::from_millis(50));
    }

    #[test]
    fn sleep_with_cancel_returns_true_when_pre_cancelled() {
        let cancel = AtomicBool::new(true);
        let start = Instant::now();
        assert!(sleep_with_cancel(Duration::from_secs(5), &cancel));
        assert!(start.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn sleep_with_cancel_wakes_promptly_on_cancel() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            flag.store(true, Ordering::Relaxed);
        });
        let start = Instant::now();
        assert!(sleep_with_cancel(Duration::from_secs(5), &cancel));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(handle.join().is_ok());
    }

    #[test]
    fn parse_openai_sse_data_handles_empty_comments_and_done() {
        assert!(parse_openai_sse_data("").is_none());
        assert!(parse_openai_sse_data("   ").is_none());
        assert!(parse_openai_sse_data(": keep-alive").is_none());
        assert!(parse_openai_sse_data("event: message").is_none());
        assert!(parse_openai_sse_data("data:").is_none());
        assert!(parse_openai_sse_data("data: [DONE]").is_none());
        assert!(parse_openai_sse_data("data: {invalid").is_none());
        let parsed =
            parse_openai_sse_data("data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}");
        assert_eq!(
            parsed
                .as_ref()
                .and_then(|v| v.pointer("/choices/0/delta/content"))
                .and_then(serde_json::Value::as_str),
            Some("hi")
        );
    }
}
