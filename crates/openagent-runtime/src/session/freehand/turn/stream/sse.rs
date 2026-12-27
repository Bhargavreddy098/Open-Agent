use super::super::*;

pub(in crate::session::freehand::turn) enum SseOutcome {
    Complete,
    Cancelled,
    Failed(String),
}

pub(in crate::session::freehand::turn) fn read_openai_sse_stream(
    ctx: &TurnRunContext<'_>,
    resp: reqwest::blocking::Response,
    msg_id: &MessageId,
    accum: &mut StreamAccum,
) -> SseOutcome {
    let mut in_thinking = false;
    let mut in_streaming = false;
    let mut tc_meta: BTreeMap<usize, (bool, bool)> = BTreeMap::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut saw_finish = false;
    let mut saw_done = false;
    let mut stream_err: Option<String> = None;
    let mut stream_stalled = false;
    let scrub = |raw: &str| -> String {
        let mut vals: Vec<&str> = ctx.secret_values_owned.iter().map(String::as_str).collect();
        if let Some(k) = ctx.config.api_key.as_deref().filter(|k| !k.is_empty()) {
            vals.push(k);
        }
        if vals.is_empty() {
            redact_secrets(raw)
        } else {
            crate::secrets::redact_with_values(raw, &vals)
        }
    };
    let stall_limit = Duration::from_secs(ctx.config.freehand.stream_stall_timeout_secs.max(1));
    let (chunk_tx, chunk_rx) = std::sync::mpsc::channel::<Result<String, String>>();
    let reader_cancel = Arc::clone(ctx.cancel);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(resp);
        let mut line = String::new();
        loop {
            if reader_cancel.load(Ordering::Relaxed) {
                break;
            }
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if chunk_tx.send(Ok(std::mem::take(&mut line))).is_err() {
                        break;
                    }
                }
                Err(err) => {
                    let _ = chunk_tx.send(Err(err.to_string()));
                    break;
                }
            }
        }
    });
    let mut last_chunk = Instant::now();
    loop {
        if ctx.cancel.load(Ordering::Relaxed) {
            break;
        }
        let line = match chunk_rx.recv_timeout(STREAM_POLL_SLICE) {
            Ok(Ok(line)) => {
                last_chunk = Instant::now();
                line
            }
            Ok(Err(err)) => {
                stream_err = Some(scrub(&format!("SSE stream read error: {err}")));
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if last_chunk.elapsed() >= stall_limit {
                    stream_stalled = true;
                    break;
                }
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if line
            .trim()
            .strip_prefix("data:")
            .is_some_and(|rest| rest.trim() == "[DONE]")
        {
            saw_done = true;
            continue;
        }
        let Some(chunk) = parse_openai_sse_data(&line) else {
            continue;
        };
        if let Some(err_val) = chunk.get("error").filter(|v| !v.is_null()) {
            let raw_msg = err_val
                .get("message")
                .and_then(Value::as_str)
                .map_or_else(|| err_val.to_string(), str::to_owned);
            stream_err = Some(format!("Provider stream error: {}", scrub(&raw_msg)));
            break;
        }
        if let Some(usage) = parse_usage_chunk(&chunk) {
            accum.turn_usage = Some(usage);
            accum.turn_raw_usage = chunk.get("usage").cloned();
        }
        let Some(choice) = chunk
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter().enumerate().find_map(|(pos, c)| {
                    let idx = c.get("index").and_then(Value::as_u64).unwrap_or(pos as u64);
                    (idx == 0).then_some(c)
                })
            })
        else {
            continue;
        };
        let finish_reason_this_chunk = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(delta) = choice.get("delta") {
            if let Some(refusal) = delta.get("refusal").and_then(Value::as_str)
                && !refusal.is_empty()
            {
                accum.refusal.push_str(refusal);
                if matches!(
                    accum.execution_eligibility,
                    crate::gateway::decoder::ToolExecutionEligibility::Eligible
                ) {
                    accum.execution_eligibility =
                        crate::gateway::decoder::ToolExecutionEligibility::Blocked(
                            crate::gateway::decoder::ToolBlockReason::Refusal,
                        );
                }
            }
            if let Some(reason) = delta
                .get("reasoning_content")
                .or_else(|| delta.get("reasoning"))
                .and_then(Value::as_str)
                && !reason.is_empty()
            {
                if !in_thinking {
                    in_thinking = true;
                    let _ = ctx
                        .events
                        .send(AgentEvent::StateChange(AgentExecutionState::Thinking));
                }
                accum.reasoning.push_str(reason);
                let _ = ctx.events.send(AgentEvent::Reasoning {
                    message_id: msg_id.clone(),
                    delta: reason.to_owned(),
                });
            }
            if let Some(text) = delta.get("content").and_then(Value::as_str)
                && !text.is_empty()
            {
                if !in_streaming {
                    in_streaming = true;
                    let _ = ctx
                        .events
                        .send(AgentEvent::StateChange(AgentExecutionState::Streaming));
                }
                accum.content.push_str(text);
                let _ = ctx.events.send(AgentEvent::Token {
                    message_id: msg_id.clone(),
                    delta: text.to_owned(),
                });
            }
            if let Some(tc_arr) = delta.get("tool_calls").and_then(Value::as_array) {
                if saw_finish && !tc_arr.is_empty() {
                    stream_err =
                        Some("Provider emitted tool_calls delta after finish_reason.".to_owned());
                    break;
                }
                for (pos, tc) in tc_arr.iter().enumerate() {
                    let raw_id = tc
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty());
                    let idx = match tc.get("index") {
                        Some(raw_idx) => {
                            let Some(parsed) =
                                raw_idx.as_u64().and_then(|v| usize::try_from(v).ok())
                            else {
                                stream_err = Some(format!(
                                    "Invalid non-integer tool call index: {raw_idx}."
                                ));
                                break;
                            };
                            parsed
                        }
                        None => {
                            if let Some(id) = raw_id
                                && let Some((existing_idx, _)) =
                                    accum.tool_calls_map.iter().find(|(_, slot)| slot.id == id)
                            {
                                *existing_idx
                            } else if raw_id.is_none() && accum.tool_calls_map.len() > 1 {
                                stream_err = Some(
                                    "Ambiguous tool call delta missing both index and id with multiple active slots."
                                        .to_owned(),
                                );
                                break;
                            } else if accum.tool_calls_map.get(&pos).is_some_and(|slot| {
                                raw_id.is_some_and(|id| {
                                    (!slot.id.is_empty() && slot.id != id)
                                        || (slot.id.is_empty()
                                            && (!slot.name.is_empty()
                                                || !slot.arguments.is_empty()
                                                || slot.raw_arguments.is_some()))
                                })
                            }) {
                                accum
                                    .tool_calls_map
                                    .keys()
                                    .next_back()
                                    .map_or(pos, |k| k + 1)
                            } else {
                                pos
                            }
                        }
                    };
                    let entry = accum.tool_calls_map.entry(idx).or_default();
                    let (saw_id_repeat, saw_args_delta) =
                        tc_meta.entry(idx).or_insert((false, false));
                    if let Some(id) = raw_id {
                        if entry.id.is_empty() {
                            if !seen_ids.insert(id.to_owned()) {
                                stream_err =
                                    Some(format!("Duplicate tool call id `{id}` in SSE stream."));
                                break;
                            }
                            id.clone_into(&mut entry.id);
                        } else if entry.id == id {
                            *saw_id_repeat = true;
                        } else {
                            stream_err = Some(format!(
                                "Conflicting tool call id mutation at slot {idx}: `{}` vs `{id}`.",
                                entry.id
                            ));
                            break;
                        }
                    }
                    if let Some(function) = tc.get("function") {
                        let has_args_this_chunk = match function.get("arguments") {
                            Some(Value::String(a)) => !a.is_empty(),
                            Some(Value::Null) | None => false,
                            Some(other) => {
                                entry.raw_arguments = Some(other.to_string());
                                accum.execution_eligibility =
                                    crate::gateway::decoder::ToolExecutionEligibility::Blocked(
                                        crate::gateway::decoder::ToolBlockReason::InvalidArguments,
                                    );
                                stream_err = Some(format!(
                                    "Non-string function.arguments at tool slot {idx}."
                                ));
                                break;
                            }
                        };
                        if let Some(name) = function.get("name").and_then(Value::as_str)
                            && !name.is_empty()
                        {
                            if !entry.name.is_empty()
                                && (*saw_args_delta || has_args_this_chunk)
                                && name != entry.name
                            {
                                stream_err = Some(format!(
                                    "Tool call name mutated after arguments started at slot {idx}."
                                ));
                                break;
                            }
                            if entry.name.is_empty()
                                || (name.starts_with(&entry.name) && name.len() > entry.name.len())
                            {
                                name.clone_into(&mut entry.name);
                            } else if entry.name == name {
                                // Repeated identical full name on continuation chunk — do not concatenate.
                            } else {
                                entry.name.push_str(name);
                            }
                        }
                        if let Some(arguments) = function.get("arguments").and_then(Value::as_str) {
                            if !arguments.is_empty() {
                                *saw_args_delta = true;
                            }
                            entry.arguments.push_str(arguments);
                        }
                    }
                }
                if stream_err.is_some() {
                    break;
                }
            }
        }
        if let Some(reason_str) = finish_reason_this_chunk.as_deref() {
            saw_finish = true;
            let blocked = match reason_str {
                "stop" | "tool_calls" | "function_call" => None,
                "length" | "incomplete" => {
                    Some(crate::gateway::decoder::ToolBlockReason::IncompleteOutput)
                }
                "content_filter" => Some(crate::gateway::decoder::ToolBlockReason::ContentFiltered),
                "refusal" => Some(crate::gateway::decoder::ToolBlockReason::Refusal),
                _ => Some(crate::gateway::decoder::ToolBlockReason::IncompleteOutput),
            };
            if let Some(r) = blocked
                && matches!(
                    accum.execution_eligibility,
                    crate::gateway::decoder::ToolExecutionEligibility::Eligible
                )
            {
                accum.execution_eligibility =
                    crate::gateway::decoder::ToolExecutionEligibility::Blocked(r);
            }
        }
    }
    if ctx.cancel.load(Ordering::Relaxed) {
        return SseOutcome::Cancelled;
    }
    let emitted_delta = !accum.content.is_empty() || !accum.reasoning.is_empty();
    let emitted_tool_call = !accum.tool_calls_map.is_empty();
    if stream_stalled {
        let decision = classify_provider_retry(None, false, emitted_delta, emitted_tool_call);
        let stall_secs = ctx.config.freehand.stream_stall_timeout_secs.max(1);
        let msg = match decision {
            ProviderRetryDecision::StopAfterToolCall => format!(
                "Provider stream stalled after emitting a tool call (no SSE data for {stall_secs}s); automatic replay suppressed."
            ),
            ProviderRetryDecision::StopAfterDelta => format!(
                "Provider stream stalled after partial output (no SSE data for {stall_secs}s); partial text preserved without replay."
            ),
            ProviderRetryDecision::Retry | ProviderRetryDecision::StopNonRetryable => {
                format!("Provider stream stalled: no SSE data received for {stall_secs}s.")
            }
        };
        return SseOutcome::Failed(msg);
    }
    if let Some(err) = stream_err {
        let decision = classify_provider_retry(None, false, emitted_delta, emitted_tool_call);
        let msg = match decision {
            ProviderRetryDecision::StopAfterToolCall => format!(
                "{err} (stream interrupted after emitting a tool call; automatic replay suppressed)"
            ),
            ProviderRetryDecision::StopAfterDelta => format!(
                "{err} (stream interrupted after partial output; partial text preserved without replay)"
            ),
            ProviderRetryDecision::Retry | ProviderRetryDecision::StopNonRetryable => err,
        };
        return SseOutcome::Failed(msg);
    }
    if !saw_finish {
        let reason = if saw_done {
            crate::gateway::decoder::ToolBlockReason::MissingTerminalEvent
        } else {
            crate::gateway::decoder::ToolBlockReason::UnexpectedEof
        };
        if matches!(
            accum.execution_eligibility,
            crate::gateway::decoder::ToolExecutionEligibility::Eligible
        ) {
            accum.execution_eligibility =
                crate::gateway::decoder::ToolExecutionEligibility::Blocked(reason);
        }
        if emitted_tool_call {
            return SseOutcome::Failed(
                "Provider stream ended before finish_reason; tool calls were blocked.".to_owned(),
            );
        }
    }
    if matches!(
        accum.execution_eligibility,
        crate::gateway::decoder::ToolExecutionEligibility::Eligible
    ) {
        for slot in accum.tool_calls_map.values_mut() {
            if slot.raw_arguments.is_some()
                || !matches!(
                    crate::gateway::decoder::parse_tool_args_strict(&slot.arguments, saw_finish),
                    crate::gateway::ToolCallArguments::Parsed(Value::Object(_))
                )
            {
                if slot.raw_arguments.is_none() {
                    slot.raw_arguments = Some(slot.arguments.clone());
                }
                accum.execution_eligibility =
                    crate::gateway::decoder::ToolExecutionEligibility::Blocked(
                        crate::gateway::decoder::ToolBlockReason::InvalidArguments,
                    );
                break;
            }
        }
    }
    SseOutcome::Complete
}
