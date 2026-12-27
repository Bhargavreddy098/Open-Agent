use super::*;

#[test]
fn billed_usage_survives_checkpoint_restore_unchanged() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let store = Arc::new(Mutex::new(
        SqliteStore::open_in_memory().map_err(std::io::Error::other)?,
    ));
    let (transcript_path, _) = transcript_paths(&session);
    let initial_snapshot = json!([
        { "role": "user", "content": "initial checkpoint" }
    ]);
    atomic_write_json(&transcript_path, &initial_snapshot).map_err(std::io::Error::other)?;

    // Run 1 records provider-reported usage.
    let server_one = MockServer::start(vec![MockResponse::ok(json_final(
        "run one done",
        Some(json!({
            "prompt_tokens": 100,
            "completion_tokens": 25,
            "total_tokens": 125
        })),
    ))])?;
    let mut cfg_one = config(
        server_one.base_url.clone(),
        workspace.clone(),
        session.clone(),
    );
    cfg_one.session_id = SessionId::new("sess-billing-restore");
    cfg_one.run_id = Some("run-billing-r1".to_owned());
    cfg_one.sqlite_store = Some(Arc::clone(&store));
    let exec = MockExecutor::successful();
    let events_one = run_events(&cfg_one, &exec);
    let _ = server_one.finish();
    let (ok_one, err_one, _) = finished_outcome(&events_one);
    assert!(ok_one, "run 1 failed: {err_one:?}");

    let (rows_after_r1, session_after_r1, global_after_r1) = {
        let guard = store
            .lock()
            .map_err(|_| std::io::Error::other("store lock failed"))?;
        (
            guard
                .usage_rows_for_session("sess-billing-restore")
                .map_err(std::io::Error::other)?,
            guard
                .usage_totals_for_session("sess-billing-restore")
                .map_err(std::io::Error::other)?,
            guard.usage_totals_global().map_err(std::io::Error::other)?,
        )
    };
    assert_eq!(rows_after_r1.len(), 1);
    assert_eq!(session_after_r1.total_tokens, 125);
    assert_eq!(global_after_r1.total_tokens, 125);

    // Simulate checkpoint restore / transcript rewind with zeroed caller usage.
    atomic_write_json(&transcript_path, &initial_snapshot).map_err(std::io::Error::other)?;
    let server_two = MockServer::start(vec![MockResponse::ok(json_final(
        "run two done",
        Some(json!({
            "prompt_tokens": 80,
            "completion_tokens": 20,
            "total_tokens": 100
        })),
    ))])?;
    let mut cfg_two = config(
        server_two.base_url.clone(),
        workspace.clone(),
        session.clone(),
    );
    cfg_two.session_id = SessionId::new("sess-billing-restore");
    cfg_two.run_id = Some("run-billing-r2".to_owned());
    cfg_two.initial_session_usage = SessionUsage::default();
    cfg_two.sqlite_store = Some(Arc::clone(&store));
    let baseline_before_r2 = effective_initial_session_usage(&cfg_two);
    assert!(
        baseline_before_r2.total_tokens >= 125,
        "budget baseline must not drop below ledger after rewind"
    );
    let events_two = run_events(&cfg_two, &exec);
    let _ = server_two.finish();
    let (ok_two, err_two, _) = finished_outcome(&events_two);
    assert!(ok_two, "run 2 failed: {err_two:?}");

    let (rows_after_r2, session_after_r2, global_after_r2) = {
        let guard = store
            .lock()
            .map_err(|_| std::io::Error::other("store lock failed"))?;
        (
            guard
                .usage_rows_for_session("sess-billing-restore")
                .map_err(std::io::Error::other)?,
            guard
                .usage_totals_for_session("sess-billing-restore")
                .map_err(std::io::Error::other)?,
            guard.usage_totals_global().map_err(std::io::Error::other)?,
        )
    };
    assert_eq!(rows_after_r2.len(), 2);
    assert!(
        rows_after_r2
            .iter()
            .any(|row| row.request_id == "run-billing-r1:turn-1")
    );
    assert!(
        rows_after_r2
            .iter()
            .any(|row| row.request_id == "run-billing-r2:turn-1")
    );
    assert_eq!(session_after_r2.request_count, 2);
    assert!(session_after_r2.total_tokens > session_after_r1.total_tokens);
    assert_eq!(session_after_r2.total_tokens, 225);
    assert!(global_after_r2.total_tokens > global_after_r1.total_tokens);
    assert_eq!(global_after_r2.total_tokens, 225);

    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}

#[test]
fn billed_usage_records_estimated_row_when_usage_omitted() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let store = Arc::new(Mutex::new(
        SqliteStore::open_in_memory().map_err(std::io::Error::other)?,
    ));
    let server = MockServer::start(vec![MockResponse::ok(json_final("no usage chunk", None))])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.session_id = SessionId::new("sess-billing-est");
    cfg.run_id = Some("run-billing-est".to_owned());
    cfg.sqlite_store = Some(Arc::clone(&store));
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");

    let rows = store
        .lock()
        .map_err(|_| std::io::Error::other("store lock failed"))?
        .usage_rows_for_session("sess-billing-est")
        .map_err(std::io::Error::other)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].request_id, "run-billing-est:turn-1");
    assert_eq!(rows[0].source, UsageSource::Estimated);
    assert!(rows[0].total_tokens > 0);
    let raw: Value =
        serde_json::from_str(&rows[0].raw_usage_json).map_err(std::io::Error::other)?;
    assert_eq!(raw.get("estimated").and_then(Value::as_bool), Some(true));

    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}

// ---- Phase 5: provider retry classification & replay guard ----

#[test]
fn mid_stream_disconnect_after_delta_preserves_partial_without_replay() -> std::io::Result<()> {
    let chunk = "data: {\"choices\":[{\"delta\":{\"content\":\"partial answer\"}}]}\n\n";
    let (base_url, stop, request_count, handle) = spawn_truncated_sse_server(chunk.to_owned())?;
    let (workspace, session) = temp_dirs()?;
    let mut cfg = config(base_url, workspace.clone(), session.clone());
    cfg.max_retries = 3;
    let events = run_events(&cfg, &MockExecutor::successful());
    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();

    assert_eq!(
        request_count.load(Ordering::SeqCst),
        1,
        "mid-stream disconnect after emitting a delta must never replay"
    );
    let (ok, err, _) = finished_outcome(&events);
    assert!(!ok, "expected failure on mid-stream disconnect");
    let err_text = err.unwrap_or_default();
    assert!(
        err_text.contains("partial text preserved without replay"),
        "unexpected error text: {err_text}"
    );
    let emitted_text: String = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Token { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(emitted_text, "partial answer");

    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}

#[test]
fn stream_disconnect_after_tool_call_never_replays() -> std::io::Result<()> {
    let chunk = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_tc_drop\",\"type\":\"function\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo hi\\\"}\"}}]}}]}\n\n";
    let (base_url, stop, request_count, handle) = spawn_truncated_sse_server(chunk.to_owned())?;
    let (workspace, session) = temp_dirs()?;
    let mut cfg = config(base_url, workspace.clone(), session.clone());
    cfg.max_retries = 3;
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();

    assert_eq!(
        request_count.load(Ordering::SeqCst),
        1,
        "stream disconnect after emitting a tool call must never replay"
    );
    assert!(
        exec.calls().is_empty(),
        "incomplete streamed tool call must not execute"
    );
    let (ok, err, _) = finished_outcome(&events);
    assert!(!ok, "expected failure on disconnect after tool call");
    let err_text = err.unwrap_or_default();
    assert!(
        err_text.contains("automatic replay suppressed"),
        "unexpected error text: {err_text}"
    );

    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}

#[test]
fn pre_delta_503_retries_with_distinct_billed_attempts() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let store = Arc::new(Mutex::new(
        SqliteStore::open_in_memory().map_err(std::io::Error::other)?,
    ));
    let server = MockServer::start(vec![
        MockResponse::status(503, "temporarily unavailable"),
        MockResponse::ok(json_final(
            "recovered on attempt 2",
            Some(json!({
                "prompt_tokens": 60,
                "completion_tokens": 15,
                "total_tokens": 75
            })),
        )),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.session_id = SessionId::new("sess-retry-503");
    cfg.run_id = Some("run-retry-503".to_owned());
    cfg.max_retries = 2;
    cfg.sqlite_store = Some(Arc::clone(&store));
    let events = run_events(&cfg, &MockExecutor::successful());
    let requests = server.finish();

    assert_eq!(
        requests.len(),
        2,
        "pre-delta 503 should retry and succeed on the second request"
    );
    let (ok, err, _) = finished_outcome(&events);
    assert!(ok, "expected retry to succeed: {err:?}");
    assert!(
        events.iter().any(|event| matches!(
            event,
            AgentEvent::StateChange(AgentExecutionState::Recovering)
        )),
        "expected Recovering state before retry attempt"
    );
    let emitted_text: String = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Token { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(emitted_text, "recovered on attempt 2");

    assert_eq!(
        billed_request_id("run-retry-503", 1, 0),
        "run-retry-503:turn-1"
    );
    assert_eq!(
        billed_request_id("run-retry-503", 1, 1),
        "run-retry-503:turn-1:attempt-1"
    );
    let rows = store
        .lock()
        .map_err(|_| std::io::Error::other("store lock failed"))?
        .usage_rows_for_session("sess-retry-503")
        .map_err(std::io::Error::other)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].request_id, "run-retry-503:turn-1:attempt-1");
    assert_eq!(rows[0].source, UsageSource::Provider);
    assert_eq!(rows[0].total_tokens, 75);

    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}
