//! Unit tests for `gateway::handle`.

use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

struct CountingWaker(AtomicUsize);

impl Wake for CountingWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn handle_start_and_idempotent_shutdown_join_runtime_cleanly() -> Result<(), GatewayPublicError> {
    let handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits: GatewayRuntimeLimits::default(),
        execution_mode: ExecutionMode::Unified,
    })?;
    assert_eq!(handle.execution_mode(), ExecutionMode::Unified);
    let cancel = handle.new_cancel_handle();
    assert!(!cancel.is_cancelled());

    assert!(handle.shutdown(Duration::from_secs(5)));
    assert!(handle.inner.runtime.is_shutdown());
    assert!(handle.shutdown(Duration::from_secs(5)));
    Ok(())
}

#[test]
fn cancel_observer_has_no_mutation_and_reflects_cancel() {
    let handle = CancelHandle::new();
    let observer: CancelObserver = handle.observer();
    assert!(!observer.is_cancelled());
    assert!(!handle.is_cancelled());

    handle.cancel_no_unwind();
    assert!(observer.is_cancelled());
    assert!(handle.is_cancelled());
}

#[test]
fn invalid_runtime_limits_return_typed_invalid_config() {
    let cases = [
        GatewayRuntimeLimits {
            max_concurrent_requests: 0,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            max_queued_requests: 0,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            admission_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            connect_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            first_byte_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            idle_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            shutdown_timeout: Duration::ZERO,
            ..GatewayRuntimeLimits::default()
        },
        GatewayRuntimeLimits {
            idle_timeout: Duration::from_secs(24 * 60 * 60 + 1),
            ..GatewayRuntimeLimits::default()
        },
    ];
    for limits in cases {
        let err = GatewayRuntimeHandle::start(GatewayRuntimeConfig {
            limits,
            execution_mode: ExecutionMode::Legacy,
        });
        assert!(
            matches!(err, Err(GatewayPublicError::InvalidConfig { .. })),
            "expected InvalidConfig, got {err:?}"
        );
    }
}

#[test]
fn policy_epoch_handle_bump_cancels_registered_tokens_without_holding_lock() {
    struct ReentrantWaker {
        epoch: PolicyEpochHandle,
        observed: Arc<Mutex<Option<PolicyGeneration>>>,
        woken: Arc<AtomicBool>,
    }

    impl Wake for ReentrantWaker {
        fn wake(self: Arc<Self>) {
            let live = self.epoch.live_generation();
            if let Ok(mut slot) = self.observed.lock() {
                *slot = Some(live);
            }
            self.woken.store(true, Ordering::SeqCst);
        }
    }

    let epoch = PolicyEpochHandle::new(PolicyGeneration::INITIAL);
    assert_eq!(epoch.live_generation(), PolicyGeneration::INITIAL);

    let token = CancelToken::new();
    let observed = Arc::new(Mutex::new(None));
    let woken = Arc::new(AtomicBool::new(false));
    let waker = Waker::from(Arc::new(ReentrantWaker {
        epoch: epoch.clone(),
        observed: Arc::clone(&observed),
        woken: Arc::clone(&woken),
    }));
    let mut fut = std::pin::pin!(token.cancelled());
    let mut cx = Context::from_waker(&waker);
    assert_eq!(fut.as_mut().poll(&mut cx), Poll::Pending);

    let id = epoch.register_if_current(PolicyGeneration::INITIAL, token.clone());
    assert!(id.is_ok());

    let stale = epoch.register_if_current(PolicyGeneration::new(999), CancelToken::new());
    assert_eq!(stale, Err(PolicyGeneration::INITIAL));

    let next = epoch.bump_and_cancel_all();
    assert_eq!(next, PolicyGeneration::INITIAL.next());
    assert!(token.is_cancelled());
    assert!(woken.load(Ordering::SeqCst));
    assert_eq!(
        observed.lock().ok().and_then(|g| *g),
        Some(PolicyGeneration::INITIAL.next())
    );

    let count_waker = Waker::from(Arc::new(CountingWaker(AtomicUsize::new(0))));
    let mut cx2 = Context::from_waker(&count_waker);
    assert_eq!(fut.as_mut().poll(&mut cx2), Poll::Ready(()));
}

#[test]
fn d7_liveness_sends_no_auth_and_readiness_rejects_self_hosted_gateway()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::gateway::discovery::{
        ReadinessEndpointError, liveness_endpoint, readiness_endpoint,
    };
    use std::io::{Read, Write};
    use std::net::TcpListener;

    assert_eq!(
        liveness_endpoint(
            ProviderSourceKind::SelfHostedGateway,
            "http://127.0.0.1:8080/v1"
        )
        .as_deref(),
        Some("http://127.0.0.1:8080/health")
    );
    assert_eq!(
        liveness_endpoint(
            ProviderSourceKind::ManagedBackend,
            "http://127.0.0.1:8787/v1"
        )
        .as_deref(),
        Some("http://127.0.0.1:8787/healthz")
    );
    assert_eq!(
        liveness_endpoint(ProviderSourceKind::Byok, "https://api.openai.com/v1"),
        None
    );
    assert_eq!(
        readiness_endpoint(
            ProviderSourceKind::ManagedBackend,
            "http://127.0.0.1:8787/v1"
        ),
        Ok("http://127.0.0.1:8787/v1/health".to_owned())
    );
    assert_eq!(
        readiness_endpoint(
            ProviderSourceKind::SelfHostedGateway,
            "http://127.0.0.1:8080/v1"
        ),
        Err(ReadinessEndpointError::UnsupportedForSelfHostedGateway)
    );

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let observed_requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let observed_bg = Arc::clone(&observed_requests);
    let server = std::thread::spawn(move || {
        let replies = [
            r#"{"ok":true}"#,
            r#"{"status":"ok","gateway":{"available":true,"message":"ready"}}"#,
        ];
        for body in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            if let Ok(mut list) = observed_bg.lock() {
                list.push(String::from_utf8_lossy(&buf[..n]).into_owned());
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig::default())?;
    let cancel = handle.new_cancel_handle();
    let base_url = format!("http://{addr}/v1");

    let liveness = handle.probe_provider_liveness(
        LivenessRequest {
            source_kind: ProviderSourceKind::ManagedBackend,
            base_url: base_url.clone(),
        },
        &cancel,
    )?;
    assert_eq!(
        liveness,
        ProbeStatus {
            available: true,
            status_code: Some(200),
            message: None,
        }
    );

    let self_hosted_readiness = handle.probe_provider_readiness(
        ReadinessRequest {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            base_url: "http://127.0.0.1:8080/v1".to_owned(),
            auth_mode: AuthHeaderMode::BifrostVirtualKey,
            api_key: Some(BearerToken::new("bf-never-sent")),
        },
        &cancel,
    );
    assert!(
        matches!(
            self_hosted_readiness,
            Err(GatewayPublicError::InvalidConfig { .. })
        ),
        "expected InvalidConfig for SelfHostedGateway readiness, got {self_hosted_readiness:?}"
    );

    let readiness = handle.probe_provider_readiness(
        ReadinessRequest {
            source_kind: ProviderSourceKind::ManagedBackend,
            base_url,
            auth_mode: AuthHeaderMode::Bearer,
            api_key: Some(BearerToken::new("oa_ready_secret")),
        },
        &cancel,
    )?;
    assert_eq!(
        readiness,
        ProbeStatus {
            available: true,
            status_code: Some(200),
            message: Some("ready".to_owned()),
        }
    );

    assert!(handle.shutdown(Duration::from_secs(5)));
    let _ = server.join();

    let reqs = observed_requests
        .lock()
        .map_err(|_| "poisoned observed requests")?;
    assert_eq!(reqs.len(), 2);
    let live_raw = reqs[0].to_ascii_lowercase();
    assert!(
        live_raw.starts_with("get /healthz "),
        "liveness req: {live_raw}"
    );
    assert!(
        !live_raw.contains("authorization") && !live_raw.contains("x-bf-vk"),
        "liveness leaked auth headers: {live_raw}"
    );
    let ready_raw = reqs[1].to_ascii_lowercase();
    assert!(
        ready_raw.starts_with("get /v1/health "),
        "readiness req: {ready_raw}"
    );
    assert!(
        ready_raw.contains("authorization: bearer oa_ready_secret"),
        "readiness missing bearer auth: {ready_raw}"
    );
    Ok(())
}

#[test]
fn discovery_accepts_none_bearer_token_for_keyless_local_provider()
-> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let observed_requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let observed_bg = Arc::clone(&observed_requests);
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            if let Ok(mut list) = observed_bg.lock() {
                list.push(String::from_utf8_lossy(&buf[..n]).into_owned());
            }
            let body = r#"{"data":[{"id":"llama3.2:latest","name":"Llama 3.2"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig::default())?;
    let cancel = handle.new_cancel_handle();
    let base_url = format!("http://{addr}/v1");

    let models_none = handle.discover_models(
        DiscoverModelsRequest {
            provider_id: ProviderId::new("prov-ollama"),
            provider_name: "Ollama Local".to_owned(),
            source_kind: ProviderSourceKind::Byok,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: base_url.clone(),
            auth_mode: AuthHeaderMode::None,
            api_key: None,
        },
        &cancel,
    )?;
    assert_eq!(models_none.len(), 1);
    assert_eq!(models_none[0].id, "llama3.2:latest");

    let models_bearer_none = handle.discover_models(
        DiscoverModelsRequest {
            provider_id: ProviderId::new("prov-lmstudio"),
            provider_name: "LM Studio Local".to_owned(),
            source_kind: ProviderSourceKind::Byok,
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url,
            auth_mode: AuthHeaderMode::Bearer,
            api_key: None,
        },
        &cancel,
    )?;
    assert_eq!(models_bearer_none.len(), 1);
    assert_eq!(models_bearer_none[0].id, "llama3.2:latest");

    assert!(handle.shutdown(Duration::from_secs(5)));
    let _ = server.join();

    let reqs = observed_requests
        .lock()
        .map_err(|_| "poisoned observed requests")?;
    assert_eq!(reqs.len(), 2);
    for raw in reqs.iter() {
        assert!(
            !raw.to_ascii_lowercase().contains("authorization"),
            "keyless local provider sent authorization header: {raw}"
        );
    }
    Ok(())
}

#[test]
fn discovery_threads_provider_id_and_name_not_discovered_literal()
-> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use tracing_subscriber::layer::{Context as LayerContext, Layer, SubscriberExt};

    #[derive(Clone, Default)]
    struct SpanCapture(Arc<Mutex<Vec<(String, String)>>>);

    struct FieldVisitor<'a>(&'a mut Vec<String>);
    impl tracing::field::Visit for FieldVisitor<'_> {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            self.0.push(format!("{}={value:?}", field.name()));
        }
    }

    impl<S: tracing::Subscriber> Layer<S> for SpanCapture {
        fn on_new_span(
            &self,
            attrs: &tracing::span::Attributes<'_>,
            _id: &tracing::span::Id,
            _ctx: LayerContext<'_, S>,
        ) {
            let mut fields = Vec::new();
            attrs.record(&mut FieldVisitor(&mut fields));
            if let Ok(mut list) = self.0.lock() {
                list.push((attrs.metadata().name().to_owned(), fields.join(" ")));
            }
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = r#"{"data":[{"id":"qwen2.5-coder","name":"Qwen 2.5 Coder"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let capture = SpanCapture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    let dispatch = tracing::Dispatch::new(subscriber);

    let handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig::default())?;
    let cancel = handle.new_cancel_handle();
    let models = tracing::dispatcher::with_default(&dispatch, || {
        handle.discover_models(
            DiscoverModelsRequest {
                provider_id: ProviderId::new("prov-custom-42"),
                provider_name: "My Local Gateway".to_owned(),
                source_kind: ProviderSourceKind::SelfHostedGateway,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: format!("http://{addr}/v1"),
                auth_mode: AuthHeaderMode::BifrostVirtualKey,
                api_key: Some(BearerToken::new("bf-key-42")),
            },
            &cancel,
        )
    })?;

    assert!(handle.shutdown(Duration::from_secs(5)));
    let _ = server.join();

    assert_eq!(models.len(), 1);
    assert_eq!(models[0].provider_id.as_str(), "prov-custom-42");
    assert_ne!(models[0].provider_id.as_str(), "discovered");
    assert_eq!(models[0].provider, "My Local Gateway");

    let spans = capture.0.lock().map_err(|_| "poisoned spans")?;
    assert!(
        spans.iter().any(|(name, fields)| {
            name == "provider_discovery"
                && fields.contains("prov-custom-42")
                && fields.contains("My Local Gateway")
        }),
        "expected provider_discovery span with provider_id and provider_name, got {spans:?}"
    );
    Ok(())
}
