//! Opt-in live Bifrost smoke tests for `gateway::client` and unified turns.
//!
//! Disabled by default. Two opt-in environment gates are provided:
//! - `OPENAGENT_LIVE_GATEWAY=1 BIFROST_VIRTUAL_KEY=...`: runs
//!   `live_bifrost_probe_discover_and_cancel_stream` (`probe()`, `discover()`,
//!   and streaming cancellation).
//! - `OPENAGENT_LIVE_BIFROST_SMOKE=1 BIFROST_VIRTUAL_KEY=...`: runs
//!   `live_unified_bifrost_main_and_subagent_smoke` (Phase 3/4 non-streaming
//!   `complete()` plus unified streaming `run_freehand_turn` over loopback
//!   Bifrost OpenAI-compat routes).

use crate::agent::{is_loopback_endpoint, normalize_api_base};
use crate::gateway::client::{
    CancelToken, Credential, DeadlineConfig, DecodeMode, DecodedCompletion, DiscoveryRequest,
    GatewayClient, GatewayError, GatewayLimits, GatewayRequest, GatewayRuntime, ProbeOutcome,
};
use crate::gateway::handle::{
    DiscoverModelsRequest, ExecutionMode, GatewayRuntimeConfig, GatewayRuntimeHandle,
    GatewayRuntimeLimits, LivenessRequest, PolicyEpochHandle,
};
use crate::gateway::transport::GatewayExecutionConfig;
use crate::gateway::{CompiledProviderRequest, ProviderTarget};
use crate::session::freehand::{
    BashExecResult, BashExecutor, FreehandTurnConfig, run_freehand_turn,
};
use crate::store::new_id;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::policy::{PolicyGeneration, WorkspaceTrust};
use openagent_protocol::{
    AuthHeaderMode, BearerToken, FreehandConfig, ModelCapabilities, PermissionMode, ProviderId,
    ProviderSourceKind, SessionId, SessionUsage,
};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const DEFAULT_BIFROST_BASE_URL: &str = "http://127.0.0.1:8080/v1";
const CANCEL_AFTER_EVENTS: usize = 2;

#[test]
#[ignore = "requires a running Bifrost; set OPENAGENT_LIVE_GATEWAY=1"]
fn live_bifrost_probe_discover_and_cancel_stream() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var("OPENAGENT_LIVE_GATEWAY").as_deref() != Ok("1") {
        eprintln!("skipping live Bifrost smoke test: OPENAGENT_LIVE_GATEWAY is not set to 1");
        return Ok(());
    }

    let (base_url, raw_key) = resolve_live_config(|k| std::env::var(k).ok())?;

    let runtime = GatewayRuntime::new()?;
    let client = GatewayClient::new(Arc::clone(&runtime), GatewayLimits::default());
    let credential = Credential::Key(BearerToken::new(raw_key));

    let probe_cancel = CancelToken::new();
    let probe_outcome = client.probe(
        DiscoveryRequest {
            provider_id: ProviderId::new("live-bifrost"),
            provider_name: "Live Bifrost".to_owned(),
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: base_url.clone(),
            auth_mode: AuthHeaderMode::None,
            credential: Credential::None,
            max_body_bytes: None,
        },
        &probe_cancel,
    )?;
    assert_eq!(
        probe_outcome,
        ProbeOutcome::Healthy { status: 200 },
        "expected ProbeOutcome::Healthy {{ status: 200 }}, got {probe_outcome:?}"
    );

    let discover_cancel = CancelToken::new();
    let models = client.discover(
        DiscoveryRequest {
            provider_id: ProviderId::new("live-bifrost"),
            provider_name: "Live Bifrost".to_owned(),
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: base_url.clone(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            credential: credential.clone(),
            max_body_bytes: None,
        },
        &discover_cancel,
    )?;
    assert!(!models.is_empty(), "expected at least one discovered model");

    let selected_model_id = if let Some(explicit) = std::env::var("BIFROST_MODEL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        explicit
    } else {
        select_chat_model_id(&models).ok_or_else(|| {
            "no suitable non-embedding/non-whisper/non-tts/non-moderation chat model discovered; set BIFROST_MODEL"
                .to_owned()
        })?
    };
    let normalized_base = normalize_api_base(&base_url);
    let target = ProviderTarget {
        provider_id: ProviderId::new("live-bifrost"),
        api_kind: ApiKind::OpenAiChatCompletions,
        base_url: normalized_base.clone(),
        auth_mode: AuthHeaderMode::BifrostVirtualKey,
        provider_preset: Some("Bifrost Local".to_owned()),
        model_id: selected_model_id.clone(),
        capabilities: ModelCapabilities::conservative_for(
            ApiKind::OpenAiChatCompletions,
            &selected_model_id,
        ),
    };
    let compiled = CompiledProviderRequest {
        url: format!("{normalized_base}/chat/completions"),
        headers: Vec::new(),
        body: json!({
            "model": selected_model_id,
            "stream": true,
            "max_tokens": 256,
            "messages": [{
                "role": "user",
                "content": "Write a detailed step-by-step explanation of how TCP congestion control works, numbered 1 through 15.",
            }],
        }),
        omitted_blocks: Vec::new(),
        tool_result_representations: Vec::new(),
        aliases: std::sync::Arc::default(),
        connection_id: None,
    };
    let req = GatewayRequest {
        source_kind: ProviderSourceKind::SelfHostedGateway,
        target,
        compiled,
        credential,
        mode: DecodeMode::Stream,
        deadlines: DeadlineConfig::default(),
        retain_raw_body: false,
    };

    let stream_cancel = CancelToken::new();
    let cancel_from_sink = stream_cancel.clone();
    let mut seen_events = 0_usize;
    let stream_res = client.stream(req, &stream_cancel, |_event| {
        seen_events = seen_events.saturating_add(1);
        if seen_events >= CANCEL_AFTER_EVENTS {
            cancel_from_sink.cancel();
        }
    });

    assert!(
        seen_events >= CANCEL_AFTER_EVENTS,
        "expected at least {CANCEL_AFTER_EVENTS} stream events before cancellation, saw {seen_events}"
    );
    assert!(
        matches!(stream_res, Err(GatewayError::Cancelled)),
        "expected Err(GatewayError::Cancelled) after cancelling at {seen_events} events, got {stream_res:?}"
    );

    assert!(
        runtime.shutdown(Duration::from_secs(5)),
        "expected clean GatewayRuntime shutdown"
    );
    Ok(())
}

fn resolve_live_config(
    get_env: impl Fn(&str) -> Option<String>,
) -> Result<(String, String), &'static str> {
    let base_url = get_env("BIFROST_BASE_URL")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_BIFROST_BASE_URL.to_owned());

    if !is_loopback_endpoint(&base_url) {
        return Err("BIFROST_BASE_URL must be a loopback endpoint for live smoke tests");
    }

    let raw_key = match get_env("BIFROST_VIRTUAL_KEY") {
        Some(val) if !val.trim().is_empty() => val,
        _ => {
            return Err(
                "OPENAGENT_LIVE_GATEWAY=1 requires BIFROST_VIRTUAL_KEY to be set and non-empty",
            );
        }
    };

    Ok((base_url, raw_key))
}

fn select_chat_model_id(models: &[openagent_protocol::ModelConfig]) -> Option<String> {
    const EXCLUDED: &[&str] = &[
        "embed",
        "whisper",
        "tts",
        "transcri",
        "moderation",
        "rerank",
        "dall-e",
        "imagen",
        "veo",
        "sora",
    ];
    models
        .iter()
        .find(|m| {
            let lower = m.id.to_ascii_lowercase();
            !EXCLUDED.iter().any(|needle| lower.contains(needle))
        })
        .map(|m| m.id.clone())
}

#[test]
fn resolve_live_config_checks_loopback_before_reading_virtual_key() {
    use std::cell::RefCell;

    // Non-loopback URL must fail immediately without touching BIFROST_VIRTUAL_KEY.
    let queried = RefCell::new(Vec::new());
    let non_loopback = resolve_live_config(|key| {
        queried.borrow_mut().push(key.to_owned());
        match key {
            "BIFROST_BASE_URL" => Some("https://remote.example.com/v1".to_owned()),
            "BIFROST_VIRTUAL_KEY" => Some("bf-should-not-be-read".to_owned()),
            _ => None,
        }
    });
    assert!(non_loopback.is_err());
    assert_eq!(queried.into_inner(), vec!["BIFROST_BASE_URL".to_owned()]);

    // Loopback URL with unset/empty key still fails closed.
    let missing = resolve_live_config(|key| match key {
        "BIFROST_BASE_URL" => Some("http://127.0.0.1:8080/v1".to_owned()),
        _ => Some("   ".to_owned()),
    });
    assert!(missing.is_err());

    // Default loopback URL + non-empty key succeeds.
    let ok = resolve_live_config(|key| match key {
        "BIFROST_VIRTUAL_KEY" => Some("bf-loopback-ok".to_owned()),
        _ => None,
    });
    assert_eq!(
        ok,
        Ok((
            DEFAULT_BIFROST_BASE_URL.to_owned(),
            "bf-loopback-ok".to_owned()
        ))
    );
}

struct LiveSmokeTempDir(PathBuf);

impl LiveSmokeTempDir {
    fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("openagent-live-smoke-{}", new_id("d")));
        std::fs::create_dir_all(&path).map_err(|e| format!("create temp dir: {e}"))?;
        Ok(Self(path))
    }
}

impl Drop for LiveSmokeTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct NoopSmokeExecutor;

impl BashExecutor for NoopSmokeExecutor {
    fn execute(
        &self,
        _command: &str,
        _timeout_secs: u64,
        _cancel: &AtomicBool,
    ) -> Result<BashExecResult, String> {
        Ok(BashExecResult {
            output: "noop".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    }
}

/// Tier (d) opt-in live smoke test against loopback Bifrost (`ExecutionMode::Unified`).
///
/// Exercises unified main-agent `run_freehand_turn` (`GatewayClient::stream_with_partial`)
/// and subagent-path `GatewayClient::complete` against loopback Bifrost OpenAI-compat
/// routes only; never claims vendor-native BYOK proof from Bifrost compatibility routes.
#[test]
#[ignore = "requires a running loopback Bifrost; set OPENAGENT_LIVE_BIFROST_SMOKE=1"]
fn live_unified_bifrost_main_and_subagent_smoke() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var("OPENAGENT_LIVE_BIFROST_SMOKE").as_deref() != Ok("1") {
        eprintln!("skipping live unified Bifrost smoke: OPENAGENT_LIVE_BIFROST_SMOKE != 1");
        return Ok(());
    }

    let (base_url, raw_key) = resolve_live_config(|k| std::env::var(k).ok())?;
    let handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits: GatewayRuntimeLimits::default(),
        execution_mode: ExecutionMode::Unified,
    })?;

    let liveness_cancel = handle.new_cancel_handle();
    let probe = handle.probe_provider_liveness(
        LivenessRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            base_url: base_url.clone(),
        },
        &liveness_cancel,
    );
    match probe {
        Ok(status) if status.available => {}
        Ok(status) => {
            let _ = handle.shutdown(Duration::from_secs(2));
            return Err(format!(
                "UNVERIFIED-EXTERNAL: loopback Bifrost at {base_url} unhealthy: {status:?}"
            )
            .into());
        }
        Err(err) => {
            let _ = handle.shutdown(Duration::from_secs(2));
            return Err(format!(
                "UNVERIFIED-EXTERNAL: loopback Bifrost at {base_url} unreachable: {err}"
            )
            .into());
        }
    }

    let discover_cancel = handle.new_cancel_handle();
    let models = handle.discover_models(
        DiscoverModelsRequest {
            provider_id: ProviderId::new("live-unified-bifrost"),
            provider_name: "Live Unified Bifrost".to_owned(),
            source_kind: ProviderSourceKind::SelfHostedGateway,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: base_url.clone(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            api_key: Some(BearerToken::new(raw_key.clone())),
        },
        &discover_cancel,
    )?;
    let selected_model_id = if let Some(explicit) = std::env::var("BIFROST_MODEL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        explicit
    } else {
        select_chat_model_id(&models).ok_or_else(|| {
            "no suitable chat model discovered from loopback Bifrost; set BIFROST_MODEL".to_owned()
        })?
    };

    let tmp = LiveSmokeTempDir::new()?;
    let ws = tmp.0.join("ws");
    let ses = tmp.0.join("ses");
    std::fs::create_dir_all(&ws)?;
    std::fs::create_dir_all(&ses)?;

    let cfg = FreehandTurnConfig {
        session_id: SessionId::new(new_id("live-sess")),
        workspace_root: ws,
        base_url: base_url.clone(),
        api_key: Some(raw_key.clone()),
        auth_mode: AuthHeaderMode::BifrostVirtualKey,
        model: selected_model_id.clone(),
        max_retries: 1,
        permission_mode: PermissionMode::Plan,
        bypass_enabled: false,
        persistent_rules: Vec::new(),
        deny_rules: Vec::new(),
        session_allowed: BTreeSet::new(),
        workspace_trust: WorkspaceTrust::trusted(1),
        pinned_policy_generation: Some(PolicyGeneration::INITIAL),
        live_policy_generation: None,
        freehand: FreehandConfig {
            max_tool_result_chars: 16_000,
            max_session_tokens: 0,
            max_consecutive_tool_failures: 3,
            ..FreehandConfig::default()
        },
        session_dir: Some(ses),
        user_prompt: "Reply with the exact word OK and do not call any tools.".to_owned(),
        initial_transcript: None,
        memory_context: None,
        workspace_instructions: None,
        initial_session_usage: SessionUsage::default(),
        run_id: Some(new_id("live-run")),
        context_window_limit: 64_000,
        data_dir: None,
        extensions: None,
        sqlite_store: None,
        boot_id: None,
        gateway: Some(GatewayExecutionConfig {
            provider_id: ProviderId::new("live-unified-bifrost"),
            connection_id: Some("conn-live-bifrost".to_owned()),
            api_kind: ApiKind::OpenAiChatCompletions,
            capabilities: ModelCapabilities {
                streaming: true,
                stream_usage: true,
                ..ModelCapabilities::default()
            },
            stream_reasoning: true,
            ..Default::default()
        }),
        gateway_handle: Some(handle.clone()),
        policy_epoch: Some(PolicyEpochHandle::new(PolicyGeneration::INITIAL)),
        execution_mode: ExecutionMode::Unified,
    };

    let (ev_tx, ev_rx) = std::sync::mpsc::channel();
    let (perm_tx, perm_rx) = std::sync::mpsc::channel();
    let turn_cancel = handle.new_cancel_handle();
    let mut main_ok = None;
    let cfg_ref = &cfg;
    let cancel_ref = &turn_cancel;
    std::thread::scope(|scope| {
        let worker = scope.spawn(move || {
            run_freehand_turn(cfg_ref, &NoopSmokeExecutor, &ev_tx, &perm_rx, cancel_ref);
        });
        while let Ok(ev) = ev_rx.recv_timeout(Duration::from_secs(30)) {
            if let crate::agent::AgentEvent::Finished { ok, error, .. } = ev {
                main_ok = Some((ok, error));
                break;
            }
        }
        drop(perm_tx);
        let _ = worker.join();
    });
    assert!(
        matches!(main_ok, Some((true, _))),
        "live unified run_freehand_turn failed: {main_ok:?}"
    );

    // Exercise the non-streaming `complete` path used by unified subagents.
    let normalized_base = normalize_api_base(&base_url);
    let sub_req = GatewayRequest {
        source_kind: ProviderSourceKind::SelfHostedGateway,
        target: ProviderTarget {
            provider_id: ProviderId::new("live-unified-bifrost"),
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: normalized_base.clone(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            provider_preset: Some("Bifrost Local".to_owned()),
            model_id: selected_model_id.clone(),
            capabilities: ModelCapabilities::conservative_for(
                ApiKind::OpenAiChatCompletions,
                &selected_model_id,
            ),
        },
        compiled: CompiledProviderRequest {
            url: format!("{normalized_base}/chat/completions"),
            headers: Vec::new(),
            body: json!({
                "model": selected_model_id,
                "stream": false,
                "max_tokens": 32,
                "messages": [{ "role": "user", "content": "Reply with OK." }],
            }),
            omitted_blocks: Vec::new(),
            tool_result_representations: Vec::new(),
            aliases: Arc::default(),
            connection_id: Some("conn-live-bifrost".to_owned()),
        },
        credential: Credential::Key(BearerToken::new(raw_key)),
        mode: DecodeMode::Complete,
        deadlines: DeadlineConfig::default(),
        retain_raw_body: false,
    };
    let sub_cancel = CancelToken::new();
    let sub_out = handle.inner.client.complete(sub_req, &sub_cancel)?;
    assert!(
        matches!(sub_out.decoded, DecodedCompletion::Normalized(_)),
        "expected Normalized completion from loopback Bifrost, got {:?}",
        sub_out.decoded
    );

    assert!(
        handle.shutdown(Duration::from_secs(5)),
        "expected clean GatewayRuntimeHandle shutdown"
    );
    Ok(())
}
