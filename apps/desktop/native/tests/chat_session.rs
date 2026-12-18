//! Pure conversation session state machine, SSE event parser, and streaming
//! transport contract tests.

use std::sync::atomic::{AtomicUsize, Ordering};

use openagent_native::contracts::{
    AgentRunStatus, AgentRunTerminalStatus, ChatRole, SidecarConnection, ToolCallStatus, TypedError,
};
use openagent_native::features::chat::events::parse_session_event;
use openagent_native::features::chat::session::{
    ChatSession, SessionEffect, SessionEvent, SessionStatus, StopReason,
};
use openagent_native::transport::sse::SseEvent;
use openagent_native::transport::stream::stream_sse;
use openagent_native::transport::{ConnectionProvider, cancel_agent_run};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct FixedConnection {
    connection: SidecarConnection,
}

impl ConnectionProvider for FixedConnection {
    fn current_connection(&self) -> Result<SidecarConnection, TypedError> {
        Ok(self.connection.clone())
    }
}

struct RotatingConnection {
    base_url: String,
    calls: AtomicUsize,
}

impl ConnectionProvider for RotatingConnection {
    fn current_connection(&self) -> Result<SidecarConnection, TypedError> {
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(SidecarConnection {
            base_url: self.base_url.clone(),
            token: format!("token-{index}"),
        })
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
}

#[test]
fn enforces_send_guards_multi_turn_history_and_finish_only_usage() {
    let mut session = ChatSession::new();
    assert_eq!(session.begin_send("   ", "conn-1", "gpt-4o", 1), None);
    assert!(session.messages().is_empty());

    let req1 = session
        .begin_send("  First turn  ", "conn-1", "gpt-4o", 10)
        .expect("starts request");
    assert!(session.is_streaming());
    assert!(session.is_active_request(&req1));
    assert!(session.messages()[1].agent_run.is_some());
    assert_eq!(
        session.begin_send("Concurrent", "conn-1", "gpt-4o", 11),
        None
    );

    // Reasoning frames populate reasoning_steps without ever leaking into visible content.
    let reasoning_start = SseEvent {
        event: "reasoning-start".to_owned(),
        data: r#"{"type":"reasoning-start","id":"r1","turn":1}"#.to_owned(),
    };
    let reasoning_delta = SseEvent {
        event: "reasoning-delta".to_owned(),
        data: r#"{"type":"reasoning-delta","id":"r1","turn":1,"text":"secret thoughts"}"#
            .to_owned(),
    };
    let reasoning_end = SseEvent {
        event: "reasoning-end".to_owned(),
        data: r#"{"type":"reasoning-end","id":"r1","turn":1}"#.to_owned(),
    };
    session.apply(
        &req1,
        parse_session_event(&reasoning_start).expect("reasoning-start parsed"),
    );
    session.apply(
        &req1,
        parse_session_event(&reasoning_delta).expect("reasoning-delta parsed"),
    );
    session.apply(
        &req1,
        parse_session_event(&reasoning_end).expect("reasoning-end parsed"),
    );
    assert_eq!(session.messages()[1].content, "");
    assert_eq!(session.messages()[1].reasoning_steps.len(), 1);
    assert_eq!(
        session.messages()[1].reasoning_steps[0].text,
        "secret thoughts"
    );
    assert!(session.messages()[1].reasoning_steps[0].is_complete);

    session.apply(
        &req1,
        SessionEvent::TextDelta {
            id: "t1".to_owned(),
            text: "Hello ".to_owned(),
        },
    );
    session.apply(
        &req1,
        SessionEvent::TextDelta {
            id: "t1".to_owned(),
            text: "world".to_owned(),
        },
    );
    let effect = session.apply(
        &req1,
        SessionEvent::Finish {
            finish: None,
            usage: Some(openagent_native::contracts::TokenUsage {
                input_tokens: Some(10),
                output_tokens: Some(5),
                total_tokens: Some(15),
                ..openagent_native::contracts::TokenUsage::default()
            }),
        },
    );
    assert_eq!(effect, SessionEffect::StreamEnded);
    assert_eq!(session.status(), SessionStatus::Idle);
    assert_eq!(session.messages().len(), 2);
    assert_eq!(session.messages()[0].content, "First turn");
    assert_eq!(session.messages()[1].content, "Hello world");
    assert_eq!(session.usage().and_then(|u| u.total()), Some(15));

    // Turn 2 builds history from completed messages and clears previous usage.
    let history = session.history();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].role, ChatRole::User);
    assert_eq!(history[1].role, ChatRole::Assistant);

    let req2 = session
        .begin_send("Follow up", "conn-1", "gpt-4o", 20)
        .expect("turn 2 starts");
    assert!(session.usage().is_none());
    // Stale event for req1 is ignored.
    session.apply(
        &req1,
        SessionEvent::TextDelta {
            id: "late".to_owned(),
            text: "STALE".to_owned(),
        },
    );
    session.apply(
        &req2,
        SessionEvent::TextDelta {
            id: "t2".to_owned(),
            text: "Done".to_owned(),
        },
    );
    session.apply(
        &req2,
        SessionEvent::Finish {
            finish: None,
            usage: None,
        },
    );
    assert_eq!(session.messages()[3].content, "Done");
    assert!(session.usage().is_none());
}

#[test]
fn separates_turns_without_splitting_same_turn_deltas_and_disambiguates_tools() {
    let mut session = ChatSession::new();

    let req = session
        .begin_send("Inspect", "conn-1", "gpt-4o", 100)
        .expect("agent send");

    session.apply(
        &req,
        SessionEvent::RunStart {
            run_id: "run-1".to_owned(),
            max_turns: Some(8),
            max_duration_ms: Some(30_000),
            started_at: Some(100),
        },
    );
    assert_eq!(session.active_run_id(), Some("run-1"));

    session.apply(
        &req,
        SessionEvent::TurnStart {
            turn: 1,
            run_id: Some("run-1".to_owned()),
        },
    );
    // Multiple deltas in the same turn must concatenate directly with no \n\n.
    session.apply(
        &req,
        SessionEvent::TextDelta {
            id: "t1".to_owned(),
            text: "Checking ".to_owned(),
        },
    );
    session.apply(
        &req,
        SessionEvent::TextDelta {
            id: "t1".to_owned(),
            text: "workspace.".to_owned(),
        },
    );
    assert_eq!(session.messages()[1].content, "Checking workspace.");

    // Same tool id "call-1" across two turns stays two separate tool rows.
    session.apply(
        &req,
        SessionEvent::ToolCall {
            id: "call-1".to_owned(),
            name: "read_status".to_owned(),
            turn: Some(1),
            input: Some(serde_json::json!({"path": "package.json"})),
            provider_executed: None,
        },
    );
    assert_eq!(
        session.messages()[1].agent_run.as_ref().map(|r| r.status),
        Some(AgentRunStatus::RunningTools)
    );
    session.apply(
        &req,
        SessionEvent::ToolResult {
            id: "call-1".to_owned(),
            name: "read_status".to_owned(),
            turn: Some(1),
            output: Some(serde_json::json!({"ok": true})),
            is_error: Some(false),
        },
    );
    session.apply(
        &req,
        SessionEvent::TurnFinish {
            turn: Some(1),
            usage: None,
        },
    );
    assert!(session.is_streaming());

    // Turn 2 adds \n\n before its first delta and creates a distinct tool entry.
    session.apply(
        &req,
        SessionEvent::TurnStart {
            turn: 2,
            run_id: Some("run-1".to_owned()),
        },
    );
    session.apply(
        &req,
        SessionEvent::ToolCall {
            id: "call-1".to_owned(),
            name: "list_tasks".to_owned(),
            turn: Some(2),
            input: None,
            provider_executed: None,
        },
    );
    session.apply(
        &req,
        SessionEvent::ToolResult {
            id: "call-1".to_owned(),
            name: "list_tasks".to_owned(),
            turn: Some(2),
            output: Some(serde_json::json!({"count": 2})),
            is_error: Some(false),
        },
    );
    session.apply(
        &req,
        SessionEvent::TextDelta {
            id: "t2".to_owned(),
            text: "All green.".to_owned(),
        },
    );

    assert_eq!(
        session.messages()[1].content,
        "Checking workspace.\n\nAll green."
    );
    assert_eq!(session.messages()[1].tool_calls.len(), 2);
    assert_eq!(session.messages()[1].tool_calls[0].turn, 1);
    assert_eq!(session.messages()[1].tool_calls[1].turn, 2);

    session.apply(
        &req,
        SessionEvent::RunFinish {
            run_id: Some("run-1".to_owned()),
            status: AgentRunTerminalStatus::Completed,
            turns: Some(2),
            duration_ms: Some(1500),
            finish: None,
            usage: Some(openagent_native::contracts::TokenUsage {
                input_tokens: Some(30),
                output_tokens: Some(12),
                total_tokens: Some(42),
                ..openagent_native::contracts::TokenUsage::default()
            }),
            error: None,
        },
    );
    assert!(!session.is_streaming());
    assert_eq!(session.usage().and_then(|u| u.total()), Some(42));
    assert_eq!(
        session.messages()[1].agent_run.as_ref().map(|r| r.status),
        Some(AgentRunStatus::Completed)
    );
}

#[test]
fn stop_and_terminal_failures_settle_in_flight_tools_and_drop_late_events() {
    let mut session = ChatSession::new();

    let req = session
        .begin_send("Run", "conn-1", "gpt-4o", 1)
        .expect("starts");
    session.apply(
        &req,
        SessionEvent::RunStart {
            run_id: "run-stop".to_owned(),
            max_turns: Some(4),
            max_duration_ms: None,
            started_at: None,
        },
    );
    session.apply(
        &req,
        SessionEvent::ToolCall {
            id: "t1".to_owned(),
            name: "slow_tool".to_owned(),
            turn: Some(1),
            input: None,
            provider_executed: None,
        },
    );

    let cancelled_run = session.stop(StopReason::Restart);
    assert_eq!(cancelled_run.as_deref(), Some("run-stop"));
    assert!(!session.is_streaming());
    assert_eq!(
        session.messages()[1].tool_calls[0].status,
        ToolCallStatus::Error
    );
    assert_eq!(
        session.messages()[1].agent_run.as_ref().map(|r| r.status),
        Some(AgentRunStatus::Cancelled)
    );
    assert!(session.messages()[1].error.is_some());

    // Late delta for stopped request must not touch the transcript.
    session.apply(
        &req,
        SessionEvent::TextDelta {
            id: "late".to_owned(),
            text: "LATE".to_owned(),
        },
    );
    assert!(session.messages()[1].content.is_empty());

    // RunFinish with Error terminal status populates error even without explicit error field.
    let req2 = session
        .begin_send("Next", "conn-1", "gpt-4o", 2)
        .expect("starts 2");
    session.apply(
        &req2,
        SessionEvent::ToolCall {
            id: "t2".to_owned(),
            name: "failing_tool".to_owned(),
            turn: Some(1),
            input: None,
            provider_executed: None,
        },
    );
    session.apply(
        &req2,
        SessionEvent::RunFinish {
            run_id: Some("run-err".to_owned()),
            status: AgentRunTerminalStatus::Error,
            turns: Some(1),
            duration_ms: Some(10),
            finish: None,
            usage: None,
            error: None,
        },
    );
    assert_eq!(
        session.messages()[3].tool_calls[0].status,
        ToolCallStatus::Error
    );
    assert!(session.messages()[3].error.is_some());
}

#[test]
fn parses_all_chat_and_agent_sse_frames() {
    let frames = [
        (
            "text-delta",
            r#"{"type":"text-delta","id":"d1","text":"hi"}"#,
        ),
        (
            "finish",
            r#"{"type":"finish","finish":{"reason":"stop"},"usage":{"inputTokens":2,"outputTokens":3}}"#,
        ),
        (
            "error",
            r#"{"kind":"rate-limit","message":"Slow down","isRetryable":true,"status":429}"#,
        ),
        (
            "run-start",
            r#"{"type":"run-start","runId":"r1","maxTurns":6,"maxDurationMs":5000,"startedAt":9}"#,
        ),
        (
            "turn-start",
            r#"{"type":"turn-start","turn":1,"runId":"r1"}"#,
        ),
        (
            "tool-call",
            r#"{"type":"tool-call","id":"c1","name":"echo","turn":1,"input":{"a":1}}"#,
        ),
        (
            "tool-result",
            r#"{"type":"tool-result","id":"c1","name":"echo","turn":1,"output":{"ok":true},"isError":false}"#,
        ),
        ("turn-finish", r#"{"type":"turn-finish","turn":1}"#),
        (
            "run-finish",
            r#"{"type":"run-finish","runId":"r1","status":"max_turns","turns":6,"durationMs":99}"#,
        ),
    ];

    for (event, data) in frames {
        let parsed = parse_session_event(&SseEvent {
            event: event.to_owned(),
            data: data.to_owned(),
        });
        assert!(parsed.is_some(), "expected {event} to parse");
    }
}

#[test]
fn stream_sse_retries_stale_401_once_and_cancel_agent_run_posts_json() {
    let rt = runtime();
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();

        let server = tokio::spawn(async move {
            // 1. Stale 401 on /v1/agent/run
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0_u8; 4096];
                let _ = stream.read(&mut buf).await;
                let res = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
                let _ = stream.write_all(res.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
            // 2. Retried 200 chunked SSE on /v1/agent/run
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0_u8; 4096];
                let _ = stream.read(&mut buf).await;
                let frame1 = "event: text-delta\ndata: {\"type\":\"text-delta\",\"id\":\"t1\",\"text\":\"ok\"}\n\n";
                let frame2 = "event: finish\ndata: {\"type\":\"finish\",\"finish\":{\"reason\":\"stop\"}}\n\n";
                let body = format!(
                    "{:x}\r\n{frame1}\r\n{:x}\r\n{frame2}\r\n0\r\n\r\n",
                    frame1.len(),
                    frame2.len()
                );
                let res = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{body}"
                );
                let _ = stream.write_all(res.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
            // 3. POST /v1/agent/runs/run-1/cancel
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0_u8; 4096];
                let read = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..read]);
                assert!(req.starts_with("POST /v1/agent/runs/run-1/cancel HTTP/1.1"));
                let body = r#"{"runId":"run-1","cancelled":true,"status":"cancelled"}"#;
                let res = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(res.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });

        let provider = RotatingConnection {
            base_url: format!("http://127.0.0.1:{port}"),
            calls: AtomicUsize::new(0),
        };
        let (_cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        let mut seen = Vec::new();
        stream_sse(
            &provider,
            "POST",
            "/v1/agent/run",
            Some(r#"{"prompt":"hi"}"#),
            cancel_rx,
            |event| seen.push(event),
        )
        .await
        .expect("stream succeeds after stale 401 retry");
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].event, "text-delta");
        assert_eq!(seen[1].event, "finish");

        let fixed = FixedConnection {
            connection: SidecarConnection {
                base_url: format!("http://127.0.0.1:{port}"),
                token: "tok".to_owned(),
            },
        };
        let cancel_res = cancel_agent_run(&fixed, "run-1")
            .await
            .expect("cancel succeeds");
        assert!(cancel_res.cancelled);
        assert_eq!(cancel_res.run_id, "run-1");

        server.await.expect("server completes");
    });
}

#[test]
fn tool_call_start_anchors_entry_and_preserves_offset_on_tool_call() {
    let mut session = ChatSession::new();
    let req = session
        .begin_send("Search web", "conn-1", "gpt-4o", 10)
        .expect("starts request");
    session.apply(
        &req,
        SessionEvent::TurnStart {
            turn: 1,
            run_id: Some("run-1".to_owned()),
        },
    );
    session.apply(
        &req,
        SessionEvent::TextDelta {
            id: "t1".to_owned(),
            text: "Checking ".to_owned(),
        },
    );
    session.apply(
        &req,
        SessionEvent::ToolCallStart {
            id: "call-1".to_owned(),
            name: "web_search".to_owned(),
            turn: Some(1),
        },
    );
    assert_eq!(session.messages()[1].tool_calls.len(), 1);
    let initial_started_at = session.messages()[1].tool_calls[0].started_at;
    assert_eq!(
        session.messages()[1].tool_calls[0].text_offset,
        "Checking ".len()
    );

    session.apply(
        &req,
        SessionEvent::ToolCall {
            id: "call-1".to_owned(),
            name: "web_search".to_owned(),
            turn: Some(1),
            input: Some(serde_json::json!({ "query": "openagent" })),
            provider_executed: None,
        },
    );
    assert_eq!(session.messages()[1].tool_calls.len(), 1);
    assert_eq!(
        session.messages()[1].tool_calls[0].started_at,
        initial_started_at
    );
    assert_eq!(
        session.messages()[1].tool_calls[0].text_offset,
        "Checking ".len()
    );
    assert_eq!(
        session.messages()[1].tool_calls[0].input,
        Some(serde_json::json!({ "query": "openagent" }))
    );
}
