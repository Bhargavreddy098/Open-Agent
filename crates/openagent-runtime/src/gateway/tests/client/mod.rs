//! Unit tests for the Phase 2 `gateway::client` core types, limits, errors,
//! credentials, and security contracts.

mod admission;
mod decode;
mod facade;
mod http;
mod http_deadlines;
mod live;
mod partial_and_retry_after;
mod runtime;

use crate::gateway::client::{
    CompletionOutcome, Credential, DeadlineConfig, DecodeMode, DecodedCompletion, DiscoveryRequest,
    GatewayError, GatewayEvent, GatewayLimits, GatewayOutcome, GatewayRequest,
    MAX_ERROR_EXCERPT_CHARS, ProbeOutcome, TimeoutStage,
};
use openagent_protocol::BearerToken;
use reqwest::StatusCode;
use std::time::Duration;

fn assert_send_static<T: Send + 'static>() {}

#[test]
fn limits_defaults_match_the_spec() {
    let limits = GatewayLimits::default();
    assert_eq!(limits.max_concurrent_requests, 8);
    assert_eq!(limits.max_queued_requests, 32);
    assert_eq!(limits.admission_timeout, Duration::from_secs(30));
    assert_eq!(limits.event_channel_capacity, 256);
    assert_eq!(limits.event_byte_budget, 8 * 1024 * 1024);
    assert_eq!(limits.aggregate_event_byte_budget, 32 * 1024 * 1024);
    assert_eq!(limits.max_sse_line_bytes, 1024 * 1024);
    assert_eq!(limits.max_sse_frame_bytes, 4 * 1024 * 1024);
    assert_eq!(limits.max_sse_data_lines, 4_096);
    assert_eq!(limits.max_complete_body_bytes, 8 * 1024 * 1024);
    assert_eq!(limits.max_error_body_bytes, 64 * 1024);
    assert_eq!(limits.connect_timeout, Duration::from_secs(10));
    assert_eq!(limits.first_byte_timeout, Duration::from_secs(60));
    assert_eq!(limits.idle_timeout, Duration::from_secs(180));
    assert_eq!(limits.overall_deadline, None);
    assert_eq!(limits.shutdown_timeout, Duration::from_secs(5));
    assert_eq!(MAX_ERROR_EXCERPT_CHARS, 400);

    let low = GatewayLimits {
        connect_timeout: Duration::from_secs(1),
        ..GatewayLimits::default()
    };
    assert_eq!(low.clamped_connect_timeout(), Duration::from_secs(5));

    let mid = GatewayLimits::default();
    assert_eq!(mid.clamped_connect_timeout(), Duration::from_secs(10));

    let high = GatewayLimits {
        connect_timeout: Duration::from_secs(120),
        ..GatewayLimits::default()
    };
    assert_eq!(high.clamped_connect_timeout(), Duration::from_secs(30));

    let deadlines = DeadlineConfig::default();
    assert_eq!(
        deadlines.resolve_first_byte(&limits),
        limits.first_byte_timeout
    );
    assert_eq!(deadlines.resolve_idle(&limits), limits.idle_timeout);
    assert_eq!(deadlines.resolve_overall(&limits), limits.overall_deadline);

    let custom = DeadlineConfig {
        first_byte_timeout: Some(Duration::from_secs(15)),
        idle_timeout: Some(Duration::from_secs(45)),
        overall_deadline: Some(Duration::from_secs(90)),
    };
    assert_eq!(custom.resolve_first_byte(&limits), Duration::from_secs(15));
    assert_eq!(custom.resolve_idle(&limits), Duration::from_secs(45));
    assert_eq!(
        custom.resolve_overall(&limits),
        Some(Duration::from_secs(90))
    );
}

#[test]
fn error_retryable_table_matches_router() {
    let status_cases = [
        (StatusCode::UNAUTHORIZED, false),
        (StatusCode::FORBIDDEN, false),
        (StatusCode::NOT_FOUND, false),
        (StatusCode::GONE, false),
        (StatusCode::TOO_MANY_REQUESTS, true),
        (StatusCode::INTERNAL_SERVER_ERROR, true),
        (StatusCode::SERVICE_UNAVAILABLE, true),
        (StatusCode::BAD_REQUEST, false),
        (StatusCode::UNPROCESSABLE_ENTITY, false),
        (StatusCode::FOUND, false),
    ];
    for (code, expected) in status_cases {
        let err = GatewayError::status(code, "provider error");
        assert_eq!(err.is_retryable(), expected, "status {code}");
        assert_eq!(
            err.is_retryable_with_output(false),
            expected,
            "status {code} without output"
        );
        assert!(
            !err.is_retryable_with_output(true),
            "status {code} must hard-stop once output was emitted"
        );
    }

    let stream = GatewayError::stream("dropped");
    assert!(!stream.is_retryable());
    assert!(stream.is_retryable_with_output(false));
    assert!(!stream.is_retryable_with_output(true));

    let inline = GatewayError::inline("inline provider failure");
    assert!(!inline.is_retryable());
    assert!(!inline.is_retryable_with_output(false));
    assert!(!inline.is_retryable_with_output(true));

    let inline_retryable = GatewayError::inline_detailed(
        "overloaded",
        Some("529"),
        Some("overloaded_error"),
        true,
        None,
    );
    assert!(!inline_retryable.is_retryable());
    assert!(inline_retryable.is_retryable_with_output(false));
    assert!(!inline_retryable.is_retryable_with_output(true));

    let long_secret = "opaque-inline-secret-9999";
    let huge_msg = format!("{} {long_secret} {}", "x".repeat(500), "y".repeat(500));
    let huge_code = "c".repeat(300);
    let huge_kind = "k".repeat(300);
    let capped = GatewayError::inline_detailed(
        &huge_msg,
        Some(&huge_code),
        Some(&huge_kind),
        false,
        Some(long_secret),
    );
    assert!(matches!(capped, GatewayError::Inline { .. }));
    if let GatewayError::Inline {
        message,
        code,
        kind,
        retryable_hint,
    } = capped
    {
        assert!(!retryable_hint);
        assert!(message.chars().count() <= MAX_ERROR_EXCERPT_CHARS);
        assert!(!message.contains(long_secret));
        assert!(code.as_ref().is_some_and(|c| c.chars().count() <= 128));
        assert!(kind.as_ref().is_some_and(|k| k.chars().count() <= 128));
    }

    let connect = GatewayError::connect("reset");
    assert!(connect.is_retryable());
    assert!(connect.is_retryable_with_output(false));
    assert!(!connect.is_retryable_with_output(true));

    let first_byte_timeout = GatewayError::Timeout(TimeoutStage::FirstByte);
    assert!(GatewayError::Timeout(TimeoutStage::Connect).is_retryable());
    assert!(first_byte_timeout.is_retryable());
    assert!(first_byte_timeout.is_retryable_with_output(false));
    assert!(!first_byte_timeout.is_retryable_with_output(true));
    assert!(GatewayError::Timeout(TimeoutStage::Idle).is_retryable());
    assert!(!GatewayError::Timeout(TimeoutStage::Overall).is_retryable());
    assert!(!GatewayError::Timeout(TimeoutStage::Admission).is_retryable());

    let non_retryable = [
        GatewayError::endpoint("bad url"),
        GatewayError::credential("bad header"),
        GatewayError::Redirect(StatusCode::FOUND),
        GatewayError::protocol("malformed"),
        GatewayError::SinkClosed,
        GatewayError::Overloaded {
            max_concurrent: 8,
            max_queued: 32,
        },
        GatewayError::Cancelled,
        GatewayError::Shutdown,
        GatewayError::ReentrantCall,
    ];
    for err in non_retryable {
        assert!(!err.is_retryable(), "expected non-retryable: {err:?}");
        assert!(
            !err.is_retryable_with_output(false),
            "expected non-retryable without output: {err:?}"
        );
    }
}

#[test]
fn error_messages_never_contain_the_canary_secret() {
    let canary_api_key = "CANARYSECRET123456";
    let canary_bearer_jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";
    let canary_virtual_key = "CANARYKEY987654";
    let payload = format!(
        "failed with sk-bf-{canary_api_key}; Authorization: Bearer {canary_bearer_jwt}; x-bf-vk: {canary_virtual_key}"
    );
    let canaries = [canary_api_key, canary_bearer_jwt, canary_virtual_key];

    let errors = [
        GatewayError::endpoint(&payload),
        GatewayError::credential(&payload),
        GatewayError::connect(&payload),
        GatewayError::status(StatusCode::BAD_GATEWAY, &payload),
        GatewayError::stream(&payload),
        GatewayError::inline(&payload),
        GatewayError::protocol(&payload),
    ];
    for err in &errors {
        let display = format!("{err}");
        let debug = format!("{err:?}");
        for canary in canaries {
            assert!(
                !display.contains(canary),
                "Display leaked canary {canary}: {display}"
            );
            assert!(
                !debug.contains(canary),
                "Debug leaked canary {canary}: {debug}"
            );
        }
    }

    let long_prefix = "é".repeat(395);
    let long_body = format!("{long_prefix} sk-bf-{canary_api_key} {}", "z".repeat(200));
    let status_err = GatewayError::status(StatusCode::INTERNAL_SERVER_ERROR, &long_body);
    match &status_err {
        GatewayError::Status { excerpt, .. } => {
            assert!(excerpt.chars().count() <= MAX_ERROR_EXCERPT_CHARS);
            assert!(
                !excerpt.contains(canary_api_key),
                "excerpt leaked canary: {excerpt}"
            );
            assert!(
                !excerpt.contains("sk-b"),
                "excerpt leaked token prefix across truncation boundary: {excerpt}"
            );
        }
        other => assert_eq!(
            std::mem::discriminant(other),
            std::mem::discriminant(&GatewayError::Status {
                code: StatusCode::INTERNAL_SERVER_ERROR,
                excerpt: crate::gateway::client::error::RedactedMessage::new(""),
                retry_after_raw: None,
            })
        ),
    }
}

#[test]
fn credential_aware_error_constructors_scrub_opaque_secrets_and_cap_status() {
    let opaque = "opaque-err-secret-654321";
    let compound = "sk-bf-9876543210abc.compoundTail";
    let msg = format!("upstream boom {opaque} and {compound}");

    let errors = [
        GatewayError::connect_with_credential(&msg, Some(opaque)),
        GatewayError::stream_with_credential(&msg, Some(opaque)),
        GatewayError::inline_with_credential(&msg, Some(opaque)),
        GatewayError::protocol_with_credential(&msg, Some(opaque)),
        GatewayError::status_with_credential(StatusCode::BAD_GATEWAY, &msg, Some(compound)),
    ];
    for (idx, err) in errors.iter().enumerate() {
        let display = format!("{err}");
        let debug = format!("{err:?}");
        if idx < 4 {
            assert!(
                !display.contains(opaque),
                "Display leaked opaque: {display}"
            );
            assert!(!debug.contains(opaque), "Debug leaked opaque: {debug}");
        } else {
            assert!(
                !display.contains("compoundTail"),
                "Status Display leaked compound tail: {display}"
            );
            assert!(
                !debug.contains("compoundTail"),
                "Status Debug leaked compound tail: {debug}"
            );
        }
    }

    // Status caps at MAX_ERROR_EXCERPT_CHARS after redacting an opaque secret spanning the cap.
    let prefix = "é".repeat(MAX_ERROR_EXCERPT_CHARS - 5);
    let body = format!("{prefix}{opaque}{}", "z".repeat(100));
    let capped = GatewayError::status_with_credential(
        StatusCode::INTERNAL_SERVER_ERROR,
        &body,
        Some(opaque),
    );
    match capped {
        GatewayError::Status { excerpt, .. } => {
            assert!(excerpt.chars().count() <= MAX_ERROR_EXCERPT_CHARS);
            assert!(!excerpt.contains(opaque));
            assert!(!excerpt.contains("opaque-"));
        }
        other => assert_eq!(
            std::mem::discriminant(&other),
            std::mem::discriminant(&GatewayError::Status {
                code: StatusCode::INTERNAL_SERVER_ERROR,
                excerpt: crate::gateway::client::error::RedactedMessage::new(""),
                retry_after_raw: None,
            })
        ),
    }
}

#[test]
fn credential_debug_is_redacted() {
    let canary = "sk-canary-1234567890";
    let keyed = Credential::Key(BearerToken::new(canary));
    let debug_keyed = format!("{keyed:?}");
    assert_eq!(debug_keyed, "Credential(***)");
    assert!(!debug_keyed.contains(canary));
    assert_eq!(keyed.expose_secret(), Some(canary));

    let padded = Credential::Key(BearerToken::new(format!("  {canary}  ")));
    assert_eq!(format!("{padded:?}"), "Credential(***)");
    assert_eq!(padded.expose_secret(), Some(canary));

    let empty = Credential::Key(BearerToken::new("   "));
    assert_eq!(format!("{empty:?}"), "Credential(***)");
    assert_eq!(empty.expose_secret(), None);

    let none = Credential::None;
    assert_eq!(format!("{none:?}"), "Credential(***)");
    assert_eq!(none.expose_secret(), None);
}

#[test]
fn request_debug_redacts_headers_url_query_and_body() {
    use crate::gateway::{CompiledProviderRequest, ProviderTarget};
    use openagent_protocol::messages::ApiKind;
    use openagent_protocol::{AuthHeaderMode, ModelCapabilities, ProviderId, ProviderSourceKind};
    use serde_json::json;

    let header_secret = "hdr-secret-value-112233";
    let base_query_secret = "baseQuerySecret445566";
    let compiled_query_secret = "compiledQuerySecret778899";
    let cred_secret = "opaque-debug-cred-001122";
    let body_secret = "user-prompt-secret-4242";
    let disc_query_secret = "discQuerySecret998877";

    let req = GatewayRequest {
        source_kind: ProviderSourceKind::Byok,
        target: ProviderTarget {
            provider_id: ProviderId::new("prov-dbg"),
            api_kind: ApiKind::GeminiGenerateContent,
            base_url: format!("https://example.com/v1?key={base_query_secret}"),
            auth_mode: AuthHeaderMode::Bearer,
            provider_preset: None,
            model_id: "gemini-test".to_owned(),
            capabilities: ModelCapabilities::conservative_for(
                ApiKind::GeminiGenerateContent,
                "gemini-test",
            ),
        },
        compiled: CompiledProviderRequest {
            url: format!("https://example.com/v1/models?key={compiled_query_secret}"),
            headers: vec![("x-custom-secret".to_owned(), header_secret.to_owned())],
            body: json!({ "prompt": body_secret }),
            omitted_blocks: Vec::new(),
            tool_result_representations: Vec::new(),
            aliases: std::sync::Arc::default(),
            connection_id: None,
        },
        credential: Credential::Key(BearerToken::new(cred_secret)),
        mode: DecodeMode::Complete,
        deadlines: DeadlineConfig::default(),
        retain_raw_body: false,
    };

    let dbg = format!("{req:?}");
    for secret in [
        header_secret,
        base_query_secret,
        compiled_query_secret,
        cred_secret,
        body_secret,
    ] {
        assert!(
            !dbg.contains(secret),
            "GatewayRequest Debug leaked {secret}: {dbg}"
        );
    }

    let disc = DiscoveryRequest {
        provider_id: ProviderId::new("prov-dbg-disc"),
        provider_name: "Debug Discovery".to_owned(),
        source_kind: ProviderSourceKind::Byok,
        api_kind: ApiKind::GeminiGenerateContent,
        base_url: format!("https://example.com/v1?key={disc_query_secret}"),
        auth_mode: AuthHeaderMode::Bearer,
        credential: Credential::Key(BearerToken::new(cred_secret)),
        max_body_bytes: None,
    };
    let disc_dbg = format!("{disc:?}");
    assert!(
        !disc_dbg.contains(disc_query_secret),
        "DiscoveryRequest Debug leaked query secret: {disc_dbg}"
    );
    assert!(
        !disc_dbg.contains(cred_secret),
        "DiscoveryRequest Debug leaked credential: {disc_dbg}"
    );
}

#[test]
fn request_debug_redacts_userinfo_and_fragment_before_query() {
    use crate::gateway::{CompiledProviderRequest, ProviderTarget};
    use openagent_protocol::messages::ApiKind;
    use openagent_protocol::{AuthHeaderMode, ModelCapabilities, ProviderId, ProviderSourceKind};
    use serde_json::json;

    let userinfo_pass = "opaque-pass";
    let fragment_secret = "opaque123";
    let unparseable_pass = "opaque456";

    let req = GatewayRequest {
        source_kind: ProviderSourceKind::Byok,
        target: ProviderTarget {
            provider_id: ProviderId::new("prov-dbg-2"),
            api_kind: ApiKind::OpenAiChatCompletions,
            base_url: format!("https://user:{userinfo_pass}@example.com/v1"),
            auth_mode: AuthHeaderMode::Bearer,
            provider_preset: None,
            model_id: "gpt-test".to_owned(),
            capabilities: ModelCapabilities::conservative_for(
                ApiKind::OpenAiChatCompletions,
                "gpt-test",
            ),
        },
        compiled: CompiledProviderRequest {
            url: format!("https://example.com/#access_token={fragment_secret}?foo=bar"),
            headers: Vec::new(),
            body: json!({}),
            omitted_blocks: Vec::new(),
            tool_result_representations: Vec::new(),
            aliases: std::sync::Arc::default(),
            connection_id: None,
        },
        credential: Credential::None,
        mode: DecodeMode::Complete,
        deadlines: DeadlineConfig::default(),
        retain_raw_body: false,
    };

    let dbg = format!("{req:?}");
    assert!(
        !dbg.contains(userinfo_pass),
        "GatewayRequest Debug leaked URL userinfo password: {dbg}"
    );
    assert!(
        !dbg.contains(fragment_secret),
        "GatewayRequest Debug leaked fragment-before-query secret: {dbg}"
    );

    let disc = DiscoveryRequest {
        provider_id: ProviderId::new("prov-dbg-disc-2"),
        provider_name: "Debug Discovery 2".to_owned(),
        source_kind: ProviderSourceKind::Byok,
        api_kind: ApiKind::OpenAiChatCompletions,
        base_url: format!("http://user:{unparseable_pass}@[bad-host]/v1?k=v"),
        auth_mode: AuthHeaderMode::None,
        credential: Credential::None,
        max_body_bytes: None,
    };
    let disc_dbg = format!("{disc:?}");
    assert!(
        !disc_dbg.contains(unparseable_pass),
        "DiscoveryRequest Debug leaked unparseable URL userinfo password: {disc_dbg}"
    );
}

#[test]
fn request_types_are_send_and_static() {
    assert_send_static::<GatewayLimits>();
    assert_send_static::<TimeoutStage>();
    assert_send_static::<GatewayError>();
    assert_send_static::<Credential>();
    assert_send_static::<DecodeMode>();
    assert_send_static::<DeadlineConfig>();
    assert_send_static::<GatewayRequest>();
    assert_send_static::<DiscoveryRequest>();
    assert_send_static::<GatewayEvent>();
    assert_send_static::<GatewayOutcome>();
    assert_send_static::<DecodedCompletion>();
    assert_send_static::<CompletionOutcome>();
    assert_send_static::<ProbeOutcome>();
}

mod cancel_tests {
    use crate::gateway::client::cancel::{race_cancel, race_cancel_pair};
    use crate::gateway::client::{CancelToken, Cancelled, GatewayError};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::task::{Context, Poll, Wake, Waker};
    use std::thread;
    use std::time::{Duration, Instant};

    struct CountingWaker(AtomicUsize);

    impl CountingWaker {
        fn new() -> Arc<Self> {
            Arc::new(Self(AtomicUsize::new(0)))
        }

        fn count(&self) -> usize {
            self.0.load(Ordering::SeqCst)
        }
    }

    impl Wake for CountingWaker {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn poll_once(fut: &mut Cancelled<'_>, waker: &Waker) -> Poll<()> {
        let mut cx = Context::from_waker(waker);
        Pin::new(fut).poll(&mut cx)
    }

    fn build_current_thread_rt() -> Result<tokio::runtime::Runtime, std::io::Error> {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
    }

    #[test]
    fn cancel_token_wakes_multiple_waiters() {
        let token = CancelToken::new();
        let w1 = CountingWaker::new();
        let w2 = CountingWaker::new();
        let waker1 = Waker::from(Arc::clone(&w1));
        let waker2 = Waker::from(Arc::clone(&w2));

        let mut f1 = token.cancelled();
        let mut f2 = token.cancelled();

        assert_eq!(poll_once(&mut f1, &waker1), Poll::Pending);
        assert_eq!(poll_once(&mut f2, &waker2), Poll::Pending);
        assert_eq!(token.waiter_count(), 2);
        assert_eq!(w1.count(), 0);
        assert_eq!(w2.count(), 0);

        token.cancel();

        assert_eq!(w1.count(), 1);
        assert_eq!(w2.count(), 1);
        assert_eq!(token.waiter_count(), 0);
        assert_eq!(poll_once(&mut f1, &waker1), Poll::Ready(()));
        assert_eq!(poll_once(&mut f2, &waker2), Poll::Ready(()));
        assert_eq!(token.waiter_count(), 0);
    }

    #[test]
    fn cancel_token_removes_dropped_waiters() {
        let token = CancelToken::new();
        let w = CountingWaker::new();
        let waker = Waker::from(Arc::clone(&w));

        let mut waiters: Vec<Cancelled<'_>> = (0..50).map(|_| token.cancelled()).collect();
        for fut in &mut waiters {
            assert_eq!(poll_once(fut, &waker), Poll::Pending);
        }
        assert_eq!(token.waiter_count(), 50);

        waiters.truncate(1);
        assert_eq!(token.waiter_count(), 1);

        token.cancel();
        assert_eq!(w.count(), 1);
        assert_eq!(token.waiter_count(), 0);
    }

    #[test]
    fn cancel_token_lost_wakeup_stress() -> Result<(), Box<dyn std::error::Error>> {
        let rt = build_current_thread_rt()?;

        for iter in 0..1_000_usize {
            let token = CancelToken::new();
            let cancel_clone = token.clone();
            let handle = thread::spawn(move || {
                if iter % 2 == 0 {
                    thread::sleep(Duration::from_micros(1));
                } else {
                    thread::yield_now();
                }
                cancel_clone.cancel();
            });

            let started = Instant::now();
            let res = rt.block_on(async {
                tokio::time::timeout(Duration::from_secs(2), token.cancelled()).await
            });
            let joined = handle.join();
            assert!(joined.is_ok(), "canceller thread panicked on iter {iter}");
            assert!(
                res.is_ok(),
                "lost wakeup detected on iter {iter} (elapsed {:?})",
                started.elapsed()
            );
            assert_eq!(token.waiter_count(), 0, "leaked waiter on iter {iter}");
        }

        Ok(())
    }

    #[test]
    fn cancel_token_already_cancelled_is_ready() {
        let token = CancelToken::new();
        token.cancel();
        assert!(token.is_cancelled());

        let w = CountingWaker::new();
        let waker = Waker::from(Arc::clone(&w));
        let mut fut = token.cancelled();
        assert_eq!(poll_once(&mut fut, &waker), Poll::Ready(()));
        assert_eq!(w.count(), 0);
        assert_eq!(token.waiter_count(), 0);
    }

    #[test]
    fn cancel_token_from_shared_atomic_bool() {
        let flag = Arc::new(AtomicBool::new(false));
        let token = CancelToken::from(&flag);
        assert!(!token.is_cancelled());

        let w = CountingWaker::new();
        let waker = Waker::from(Arc::clone(&w));
        let mut fut = token.cancelled();
        assert_eq!(poll_once(&mut fut, &waker), Poll::Pending);
        assert_eq!(token.waiter_count(), 1);

        token.cancel();
        assert!(flag.load(Ordering::Acquire));
        assert!(token.is_cancelled());
        assert_eq!(w.count(), 1);
        assert_eq!(token.waiter_count(), 0);
        assert_eq!(poll_once(&mut fut, &waker), Poll::Ready(()));
    }

    #[test]
    fn race_cancel_resolves_cancelled_or_value() -> Result<(), Box<dyn std::error::Error>> {
        let rt = build_current_thread_rt()?;

        let token_ok = CancelToken::new();
        let ok_res = rt.block_on(race_cancel(&token_ok, async { 42_u32 }));
        assert_eq!(ok_res, Ok(42));
        assert_eq!(token_ok.waiter_count(), 0);

        let token_cancel = CancelToken::new();
        let cancel_clone = token_cancel.clone();
        let cancel_res = rt.block_on(async {
            let handle = thread::spawn(move || {
                thread::sleep(Duration::from_millis(5));
                cancel_clone.cancel();
            });
            let out = tokio::time::timeout(
                Duration::from_secs(2),
                race_cancel(&token_cancel, std::future::pending::<u32>()),
            )
            .await;
            assert!(handle.join().is_ok());
            out
        })?;
        assert_eq!(cancel_res, Err(GatewayError::Cancelled));
        assert_eq!(token_cancel.waiter_count(), 0);

        let pre_cancelled = CancelToken::new();
        pre_cancelled.cancel();
        let pre_res = rt.block_on(race_cancel(&pre_cancelled, async { 7_u32 }));
        assert_eq!(pre_res, Err(GatewayError::Cancelled));
        assert_eq!(pre_cancelled.waiter_count(), 0);

        Ok(())
    }

    #[test]
    fn race_cancel_pair_wakes_on_either_token() -> Result<(), Box<dyn std::error::Error>> {
        let rt = build_current_thread_rt()?;

        let req_tok = CancelToken::new();
        let rt_tok = CancelToken::new();
        let ok_res = rt.block_on(race_cancel_pair(&req_tok, &rt_tok, async { "ok" }));
        assert_eq!(ok_res, Ok("ok"));
        assert_eq!(req_tok.waiter_count(), 0);
        assert_eq!(rt_tok.waiter_count(), 0);

        let req_tok_a = CancelToken::new();
        let rt_tok_a = CancelToken::new();
        let req_clone = req_tok_a.clone();
        let res_a = rt.block_on(async {
            let handle = thread::spawn(move || {
                thread::sleep(Duration::from_millis(5));
                req_clone.cancel();
            });
            let out = tokio::time::timeout(
                Duration::from_secs(2),
                race_cancel_pair(&req_tok_a, &rt_tok_a, std::future::pending::<()>()),
            )
            .await;
            assert!(handle.join().is_ok());
            out
        })?;
        assert_eq!(res_a, Err(GatewayError::Cancelled));
        assert_eq!(req_tok_a.waiter_count(), 0);
        assert_eq!(rt_tok_a.waiter_count(), 0);

        let req_tok_b = CancelToken::new();
        let rt_tok_b = CancelToken::new();
        let rt_clone = rt_tok_b.clone();
        let res_b = rt.block_on(async {
            let handle = thread::spawn(move || {
                thread::sleep(Duration::from_millis(5));
                rt_clone.cancel();
            });
            let out = tokio::time::timeout(
                Duration::from_secs(2),
                race_cancel_pair(&req_tok_b, &rt_tok_b, std::future::pending::<()>()),
            )
            .await;
            assert!(handle.join().is_ok());
            out
        })?;
        assert_eq!(res_b, Err(GatewayError::Cancelled));
        assert_eq!(req_tok_b.waiter_count(), 0);
        assert_eq!(rt_tok_b.waiter_count(), 0);

        Ok(())
    }
}
