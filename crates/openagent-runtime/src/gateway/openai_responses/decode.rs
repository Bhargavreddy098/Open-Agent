//! Stateful streaming and non-streaming decoders for `OpenAI` Responses API.

use super::completion::{parse_responses_error, parse_responses_usage};
use crate::gateway::alias::ToolAliasMap;
use crate::gateway::decoder::{DecoderAccounting, parse_tool_args_strict, resolve_event_kind};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::{FinishReason, NormalizedStreamEvent, ProviderTarget, ToolCallArguments};
use openagent_protocol::messages::{ApiKind, OpaqueBlock};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
struct ResponsesItemState {
    item_id: Option<String>,
    call_id: String,
    name: String,
    args_buf: String,
    args_charged: usize,
    pending_done_args: Option<ToolCallArguments>,
    completed: bool,
    is_function_call: bool,
    is_reasoning: bool,
}

/// Stateful per-request decoder for `OpenAI` Responses API SSE streams.
pub(crate) struct ResponsesStreamDecoder {
    target: ProviderTarget,
    limits: DecoderLimits,
    accounting: DecoderAccounting,
    aliases: Option<Arc<ToolAliasMap>>,
    connection_id: Option<String>,
    items: BTreeMap<usize, ResponsesItemState>,
    tool_call_count: usize,
    seen_call_ids: HashSet<String>,
    seen_reasoning_ids: HashSet<String>,
    saw_text_delta: BTreeSet<(usize, usize)>,
    saw_refusal_delta: BTreeSet<(usize, usize)>,
    saw_function_call: bool,
    saw_refusal: bool,
    saw_text: bool,
    terminal: Option<FinishReason>,
}

impl ResponsesStreamDecoder {
    /// Creates a fresh decoder bound to `target` with explicit [`DecoderLimits`].
    pub(crate) fn new(target: ProviderTarget, limits: DecoderLimits) -> Self {
        Self {
            target,
            limits,
            accounting: DecoderAccounting::default(),
            aliases: None,
            connection_id: None,
            items: BTreeMap::new(),
            tool_call_count: 0,
            seen_call_ids: HashSet::new(),
            seen_reasoning_ids: HashSet::new(),
            saw_text_delta: BTreeSet::new(),
            saw_refusal_delta: BTreeSet::new(),
            saw_function_call: false,
            saw_refusal: false,
            saw_text: false,
            terminal: None,
        }
    }

    /// Attaches a shared [`ToolAliasMap`] for strict reverse tool-name lookup.
    pub(crate) fn with_tool_aliases(mut self, aliases: Arc<ToolAliasMap>) -> Self {
        self.aliases = Some(aliases);
        self
    }

    /// Attaches owning connection provenance for decoded opaque blocks.
    pub(crate) fn with_provenance(mut self, connection_id: Option<String>) -> Self {
        self.connection_id = connection_id.filter(|s| !s.trim().is_empty());
        self
    }

    /// Decodes one Responses SSE frame into normalized stream events.
    pub(crate) fn push_frame(
        &mut self,
        event_name: Option<&str>,
        data: &str,
    ) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        let trimmed = data.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if trimmed == "[DONE]" {
            return Ok(vec![NormalizedStreamEvent::StreamDone]);
        }
        if trimmed.len() > self.limits.max_temp_json_bytes {
            return Err(DecodeError::LimitExceeded {
                limit: "max_temp_json_bytes",
                max: self.limits.max_temp_json_bytes,
            });
        }
        let payload: Value = serde_json::from_str(trimmed)
            .map_err(|err| DecodeError::Protocol(format!("invalid Responses SSE JSON: {err}")))?;
        self.decode_event_value(event_name, &payload)
    }

    /// Validates that a terminal event was received before EOF.
    pub(crate) fn finish_stream(&mut self) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        if self.terminal.is_some() {
            return Ok(Vec::new());
        }
        Err(DecodeError::Stream(
            "unexpected EOF before response.completed/incomplete/failed".to_owned(),
        ))
    }

    fn decode_event_value(
        &mut self,
        event_name: Option<&str>,
        payload: &Value,
    ) -> Result<Vec<NormalizedStreamEvent>, DecodeError> {
        let kind = resolve_event_kind(event_name, payload)?.unwrap_or("");
        let mut events = Vec::new();
        if self.terminal.is_some()
            && !matches!(
                kind,
                "response.completed"
                    | "response.incomplete"
                    | "response.cancelled"
                    | "response.failed"
                    | "error"
            )
        {
            return Ok(events);
        }
        match kind {
            "response.created" | "response.in_progress" | "response.queued" => {
                if let Some(id) = payload.pointer("/response/id").and_then(Value::as_str)
                    && !id.is_empty()
                {
                    events.push(NormalizedStreamEvent::ContinuationUpdate {
                        response_id: id.to_owned(),
                    });
                }
            }
            "response.output_item.added" => self.on_output_item_added(payload)?,
            "response.function_call_arguments.delta" => {
                self.on_fc_args_delta(payload, &mut events)?;
            }
            "response.function_call_arguments.done" => {
                self.on_fc_args_done(payload, &mut events)?;
            }
            "response.output_item.done" => self.on_output_item_done(payload, &mut events)?,
            "response.output_text.delta" => {
                let key = pair_index(payload);
                if let Some(delta) = payload.get("delta").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    self.track_text_delta(key)?;
                    self.accounting.charge_decoded(delta.len(), &self.limits)?;
                    self.saw_text = true;
                    events.push(NormalizedStreamEvent::TextDelta(delta.to_owned()));
                }
            }
            "response.output_text.done" => {
                let key = pair_index(payload);
                if let Some(text) = payload.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                    && !self.saw_text_delta.contains(&key)
                {
                    self.track_text_delta(key)?;
                    self.accounting.charge_decoded(text.len(), &self.limits)?;
                    self.saw_text = true;
                    events.push(NormalizedStreamEvent::TextDelta(text.to_owned()));
                }
            }
            "response.refusal.delta" => {
                let key = pair_index(payload);
                if let Some(delta) = payload.get("delta").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    self.track_refusal_delta(key)?;
                    self.accounting.charge_decoded(delta.len(), &self.limits)?;
                    self.saw_refusal = true;
                    events.push(NormalizedStreamEvent::RefusalDelta(delta.to_owned()));
                }
            }
            "response.refusal.done" => {
                let key = pair_index(payload);
                if let Some(text) = payload.get("refusal").and_then(Value::as_str)
                    && !text.is_empty()
                    && !self.saw_refusal_delta.contains(&key)
                {
                    self.track_refusal_delta(key)?;
                    self.accounting.charge_decoded(text.len(), &self.limits)?;
                    self.saw_refusal = true;
                    events.push(NormalizedStreamEvent::RefusalDelta(text.to_owned()));
                }
            }
            "response.reasoning_text.delta" | "response.reasoning_summary_text.delta" => {
                if let Some(delta) = payload.get("delta").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    self.accounting
                        .charge_reasoning(delta.len(), &self.limits)?;
                    events.push(NormalizedStreamEvent::ReasoningDelta(delta.to_owned()));
                }
            }
            "response.completed" => self.on_response_completed(payload, &mut events)?,
            "response.incomplete" => self.on_response_incomplete(payload, &mut events)?,
            "response.cancelled" => {
                if self.terminal.is_none()
                    || matches!(
                        self.terminal,
                        Some(FinishReason::Stop | FinishReason::ToolCalls)
                    )
                {
                    self.invalidate_open_slots("cancelled by response.cancelled", &mut events)?;
                    if let Some(resp) = payload.get("response") {
                        self.emit_response_meta(resp, &mut events)?;
                    }
                    self.terminal = Some(FinishReason::Incomplete);
                    events.push(NormalizedStreamEvent::Finish(FinishReason::Incomplete));
                }
            }
            "response.failed" | "error" => {
                let err_ev = parse_responses_error(payload);
                self.terminal = Some(FinishReason::Other);
                events.push(err_ev);
            }
            other if !other.is_empty() => {
                self.accounting.charge_extension(&self.limits)?;
                events.push(NormalizedStreamEvent::ExtensionEvent {
                    name: other.to_owned(),
                });
            }
            _ => {}
        }
        DecoderAccounting::check_event_vec_len(events.len(), &self.limits)?;
        Ok(events)
    }

    fn on_output_item_added(&mut self, payload: &Value) -> Result<(), DecodeError> {
        let out_idx = require_output_index(payload)?;
        self.ensure_item_slot(out_idx)?;
        let item = payload.get("item");
        let Some(item) = item else {
            return Ok(());
        };
        let is_fc = item.get("type").and_then(Value::as_str) == Some("function_call");
        if is_fc {
            self.mark_function_call_slot(out_idx)?;
        }
        let slot = self.items.entry(out_idx).or_default();
        bind_fc_identity(
            slot,
            &mut self.seen_call_ids,
            &mut self.accounting,
            &self.limits,
            item.get("id").and_then(Value::as_str),
            item.get("call_id").and_then(Value::as_str),
            item.get("name").and_then(Value::as_str),
        )?;
        Ok(())
    }

    fn on_fc_args_delta(
        &mut self,
        payload: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        let out_idx = require_output_index(payload)?;
        self.ensure_item_slot(out_idx)?;
        self.mark_function_call_slot(out_idx)?;
        let delta = match payload.get("delta") {
            None | Some(Value::Null) => "",
            Some(Value::String(s)) => s.as_str(),
            Some(_) => {
                return Err(DecodeError::Protocol(
                    "Responses function_call_arguments.delta `delta` must be a string".to_owned(),
                ));
            }
        };
        let slot = self.items.entry(out_idx).or_default();
        if slot.completed {
            return Err(DecodeError::Protocol(format!(
                "Responses function_call_arguments.delta received after completion at output_index {out_idx}"
            )));
        }
        if !delta.is_empty() {
            let new_len = slot.args_charged.saturating_add(delta.len());
            self.accounting
                .charge_tool_args_replace(slot.args_charged, new_len, &self.limits)?;
            slot.args_charged = new_len;
            slot.args_buf.push_str(delta);
        }
        let resolved_name = if slot.name.is_empty() {
            None
        } else {
            Some(resolve_name(&slot.name, self.aliases.as_deref())?)
        };
        events.push(NormalizedStreamEvent::ToolCallDelta {
            index: out_idx,
            id: (!slot.call_id.is_empty()).then(|| slot.call_id.clone()),
            item_id: slot.item_id.clone(),
            name: resolved_name,
            arguments_delta: delta.to_owned(),
            thought_signature: None,
        });
        Ok(())
    }

    fn on_fc_args_done(
        &mut self,
        payload: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        let out_idx = require_output_index(payload)?;
        self.ensure_item_slot(out_idx)?;
        self.mark_function_call_slot(out_idx)?;
        let slot = self.items.entry(out_idx).or_default();
        if slot.completed {
            return Ok(());
        }
        let resolved_args = match payload.get("arguments") {
            None | Some(Value::Null) => parse_tool_args_strict(&slot.args_buf, true),
            Some(Value::String(done_str)) => {
                if done_str.is_empty() {
                    parse_tool_args_strict(&slot.args_buf, true)
                } else {
                    self.accounting.charge_tool_args_replace(
                        slot.args_charged,
                        done_str.len(),
                        &self.limits,
                    )?;
                    slot.args_charged = done_str.len();
                    done_str.clone_into(&mut slot.args_buf);
                    parse_tool_args_strict(done_str, true)
                }
            }
            Some(_) => {
                return Err(DecodeError::Protocol(
                    "non-string response.function_call_arguments.done arguments".to_owned(),
                ));
            }
        };
        if !slot.call_id.is_empty() && !slot.name.is_empty() {
            let name = resolve_name(&slot.name, self.aliases.as_deref())?;
            slot.completed = true;
            self.saw_function_call = true;
            events.push(NormalizedStreamEvent::ToolCallComplete {
                index: out_idx,
                id: slot.call_id.clone(),
                item_id: slot.item_id.clone(),
                name,
                arguments: resolved_args,
                thought_signature: None,
            });
        } else {
            slot.pending_done_args = Some(resolved_args);
        }
        Ok(())
    }

    fn on_output_item_done(
        &mut self,
        payload: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        let Some(item) = payload.get("item") else {
            return Ok(());
        };
        match item.get("type").and_then(Value::as_str) {
            Some("reasoning") => {
                require_reasoning_id(item)?;
                let rid = item.get("id").and_then(Value::as_str).unwrap_or("");
                if self.seen_reasoning_ids.contains(rid) {
                    return Ok(());
                }
                if self.seen_reasoning_ids.len() >= self.limits.max_opaque_blocks {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_opaque_blocks",
                        max: self.limits.max_opaque_blocks,
                    });
                }
                let out_idx = payload
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .and_then(|v| usize::try_from(v).ok());
                if let Some(out_idx) = out_idx {
                    self.ensure_item_slot(out_idx)?;
                    if self.items.get(&out_idx).is_some_and(|s| s.is_function_call) {
                        return Err(DecodeError::Protocol(format!(
                            "Responses reasoning item collides with function_call slot {out_idx}"
                        )));
                    }
                }
                let raw_len = serde_json::to_string(item).map_or(0, |s| s.len());
                self.accounting.charge_metadata(raw_len, &self.limits)?;
                self.accounting.charge_opaque(&self.limits)?;
                self.seen_reasoning_ids.insert(rid.to_owned());
                if let Some(out_idx) = out_idx {
                    let slot = self.items.entry(out_idx).or_default();
                    slot.is_reasoning = true;
                    slot.completed = true;
                }
                events.push(NormalizedStreamEvent::OpaqueBlockComplete(
                    OpaqueBlock::new(
                        self.target.provider_id.clone(),
                        ApiKind::OpenAiResponses,
                        "reasoning",
                        item.clone(),
                    )
                    .with_provenance(
                        self.connection_id.clone(),
                        (!self.target.model_id.trim().is_empty())
                            .then(|| self.target.model_id.clone()),
                    ),
                ));
            }
            Some("function_call") => {
                let out_idx = require_output_index(payload)?;
                self.ensure_item_slot(out_idx)?;
                self.mark_function_call_slot(out_idx)?;
                let slot = self.items.entry(out_idx).or_default();
                if slot.completed {
                    return Ok(());
                }
                bind_fc_identity(
                    slot,
                    &mut self.seen_call_ids,
                    &mut self.accounting,
                    &self.limits,
                    item.get("id").and_then(Value::as_str),
                    item.get("call_id").and_then(Value::as_str),
                    item.get("name").and_then(Value::as_str),
                )?;
                if slot.call_id.is_empty() || slot.name.is_empty() {
                    return Err(DecodeError::Protocol(
                        "Responses function_call missing call_id or name".to_owned(),
                    ));
                }
                let args = if let Some(pending) = slot.pending_done_args.take() {
                    pending
                } else if let Some(val) = item.get("arguments") {
                    let arg_bytes = if let Some(s) = val.as_str() {
                        s.len()
                    } else {
                        serde_json::to_string(val).map_or(0, |s| s.len())
                    };
                    self.accounting.charge_tool_args_replace(
                        slot.args_charged,
                        arg_bytes,
                        &self.limits,
                    )?;
                    slot.args_charged = arg_bytes;
                    if let Some(s) = val.as_str() {
                        parse_tool_args_strict(s, true)
                    } else if val.is_object() {
                        ToolCallArguments::Parsed(val.clone())
                    } else {
                        ToolCallArguments::InvalidRaw {
                            raw: val.to_string(),
                            error: "function_call arguments must be JSON object or JSON string"
                                .to_owned(),
                        }
                    }
                } else {
                    parse_tool_args_strict(&slot.args_buf, true)
                };
                let name = resolve_name(&slot.name, self.aliases.as_deref())?;
                slot.completed = true;
                self.saw_function_call = true;
                events.push(NormalizedStreamEvent::ToolCallComplete {
                    index: out_idx,
                    id: slot.call_id.clone(),
                    item_id: slot.item_id.clone(),
                    name,
                    arguments: args,
                    thought_signature: None,
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn on_response_completed(
        &mut self,
        payload: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        if self.terminal.is_some() {
            return Ok(());
        }
        if let Some(resp) = payload.get("response") {
            match resp.get("status").and_then(Value::as_str) {
                Some("incomplete") => {
                    self.on_response_incomplete(payload, events)?;
                    return Ok(());
                }
                Some("cancelled") => {
                    self.invalidate_open_slots("cancelled by response status", events)?;
                    self.emit_response_meta(resp, events)?;
                    self.terminal = Some(FinishReason::Incomplete);
                    events.push(NormalizedStreamEvent::Finish(FinishReason::Incomplete));
                    return Ok(());
                }
                Some("failed") => {
                    self.terminal = Some(FinishReason::Other);
                    events.push(parse_responses_error(payload));
                    return Ok(());
                }
                _ => {}
            }
            self.emit_response_meta(resp, events)?;
        }
        // Mark any still-open function_call slots InvalidRaw rather than silently ignoring them.
        self.invalidate_open_slots(
            "function_call did not complete before response.completed",
            events,
        )?;
        let reason = if self.saw_refusal {
            FinishReason::Refusal
        } else if self.saw_function_call {
            FinishReason::ToolCalls
        } else {
            FinishReason::Stop
        };
        self.terminal = Some(reason);
        events.push(NormalizedStreamEvent::Finish(reason));
        Ok(())
    }

    fn on_response_incomplete(
        &mut self,
        payload: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        if self.terminal.is_some() {
            return Ok(());
        }
        self.invalidate_open_slots("truncated by response.incomplete", events)?;
        let mut reason = FinishReason::Incomplete;
        if let Some(resp) = payload.get("response") {
            self.emit_response_meta(resp, events)?;
            reason = match resp
                .pointer("/incomplete_details/reason")
                .and_then(Value::as_str)
            {
                Some("max_output_tokens") => FinishReason::Length,
                Some("content_filter") => FinishReason::ContentFilter,
                _ => FinishReason::Incomplete,
            };
        }
        self.terminal = Some(reason);
        events.push(NormalizedStreamEvent::Finish(reason));
        Ok(())
    }

    fn invalidate_open_slots(
        &mut self,
        error_msg: &str,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        for (&idx, slot) in &mut self.items {
            if slot.is_function_call && !slot.completed {
                let id = if slot.call_id.is_empty() {
                    format!("incomplete-{idx}")
                } else {
                    slot.call_id.clone()
                };
                let name = if slot.name.is_empty() {
                    String::new()
                } else {
                    resolve_name(&slot.name, self.aliases.as_deref())?
                };
                slot.completed = true;
                events.push(NormalizedStreamEvent::ToolCallComplete {
                    index: idx,
                    id,
                    item_id: slot.item_id.clone(),
                    name,
                    arguments: ToolCallArguments::InvalidRaw {
                        raw: slot.args_buf.clone(),
                        error: error_msg.to_owned(),
                    },
                    thought_signature: None,
                });
            }
        }
        Ok(())
    }

    fn mark_function_call_slot(&mut self, idx: usize) -> Result<(), DecodeError> {
        let slot = self.items.entry(idx).or_default();
        if slot.is_reasoning {
            return Err(DecodeError::Protocol(format!(
                "Responses function_call collides with reasoning slot {idx}"
            )));
        }
        if !slot.is_function_call {
            if self.tool_call_count >= self.limits.max_tool_call_slots {
                return Err(DecodeError::LimitExceeded {
                    limit: "max_tool_call_slots",
                    max: self.limits.max_tool_call_slots,
                });
            }
            slot.is_function_call = true;
            self.tool_call_count += 1;
        }
        Ok(())
    }

    fn ensure_item_slot(&mut self, idx: usize) -> Result<(), DecodeError> {
        if !self.items.contains_key(&idx) {
            self.accounting.charge_content_block(&self.limits)?;
        }
        Ok(())
    }

    fn track_text_delta(&mut self, key: (usize, usize)) -> Result<(), DecodeError> {
        if self.saw_text_delta.insert(key)
            && self.saw_text_delta.len() > self.limits.max_content_blocks
        {
            return Err(DecodeError::LimitExceeded {
                limit: "max_content_blocks",
                max: self.limits.max_content_blocks,
            });
        }
        Ok(())
    }

    fn track_refusal_delta(&mut self, key: (usize, usize)) -> Result<(), DecodeError> {
        if self.saw_refusal_delta.insert(key)
            && self.saw_refusal_delta.len() > self.limits.max_content_blocks
        {
            return Err(DecodeError::LimitExceeded {
                limit: "max_content_blocks",
                max: self.limits.max_content_blocks,
            });
        }
        Ok(())
    }

    fn emit_response_meta(
        &mut self,
        resp: &Value,
        events: &mut Vec<NormalizedStreamEvent>,
    ) -> Result<(), DecodeError> {
        if let Some(id) = resp.get("id").and_then(Value::as_str)
            && !id.is_empty()
        {
            events.push(NormalizedStreamEvent::ContinuationUpdate {
                response_id: id.to_owned(),
            });
        }
        if let Some(usage) = resp.get("usage")
            && usage.is_object()
        {
            let raw_len = serde_json::to_string(usage).map_or(0, |s| s.len());
            self.accounting.charge_metadata(raw_len, &self.limits)?;
            events.push(NormalizedStreamEvent::Usage(parse_responses_usage(usage)));
        }
        Ok(())
    }
}

pub(super) fn require_reasoning_id(item: &Value) -> Result<(), DecodeError> {
    let ok = item
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if !ok {
        return Err(DecodeError::Protocol(
            "Responses reasoning item missing non-empty `id`".to_owned(),
        ));
    }
    Ok(())
}

fn require_output_index(payload: &Value) -> Result<usize, DecodeError> {
    payload
        .get("output_index")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| {
            DecodeError::Protocol("Responses event missing integer `output_index`".to_owned())
        })
}

fn pair_index(payload: &Value) -> (usize, usize) {
    let oi = payload
        .get("output_index")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(0);
    let ci = payload
        .get("content_index")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(0);
    (oi, ci)
}

fn bind_fc_identity(
    slot: &mut ResponsesItemState,
    seen_call_ids: &mut HashSet<String>,
    accounting: &mut DecoderAccounting,
    limits: &DecoderLimits,
    item_id: Option<&str>,
    call_id: Option<&str>,
    name: Option<&str>,
) -> Result<(), DecodeError> {
    if let Some(id) = item_id.filter(|s| !s.is_empty()) {
        if let Some(existing) = &slot.item_id {
            if existing != id {
                return Err(DecodeError::Protocol(format!(
                    "Responses function_call item_id mutated from `{existing}` to `{id}`"
                )));
            }
        } else {
            accounting.charge_metadata(id.len(), limits)?;
            slot.item_id = Some(id.to_owned());
        }
    }
    if let Some(cid) = call_id.filter(|s| !s.is_empty()) {
        if slot.call_id.is_empty() {
            if !seen_call_ids.insert(cid.to_owned()) {
                return Err(DecodeError::Protocol(format!(
                    "duplicate Responses call_id `{cid}`"
                )));
            }
            accounting.charge_metadata(cid.len(), limits)?;
            cid.clone_into(&mut slot.call_id);
        } else if slot.call_id != cid {
            return Err(DecodeError::Protocol(format!(
                "Responses function_call call_id mutated from `{}` to `{cid}`",
                slot.call_id
            )));
        }
    }
    if let Some(n) = name.filter(|s| !s.is_empty()) {
        if slot.name.is_empty() {
            accounting.charge_metadata(n.len(), limits)?;
            n.clone_into(&mut slot.name);
        } else if slot.name != n {
            return Err(DecodeError::Protocol(format!(
                "Responses function_call name mutated from `{}` to `{n}`",
                slot.name
            )));
        }
    }
    Ok(())
}

pub(super) fn resolve_name(
    wire: &str,
    aliases: Option<&ToolAliasMap>,
) -> Result<String, DecodeError> {
    match aliases {
        Some(map) => Ok(map.resolve_wire_strict(wire)?.to_owned()),
        None => Ok(wire.to_owned()),
    }
}

/// Decodes one parsed `OpenAI` Responses SSE event (stateless compat wrapper).
pub fn decode_sse_json(
    target: &ProviderTarget,
    event_name: Option<&str>,
    payload: &Value,
) -> Vec<NormalizedStreamEvent> {
    let mut decoder = ResponsesStreamDecoder::new(target.clone(), DecoderLimits::default());
    decoder
        .decode_event_value(event_name, payload)
        .unwrap_or_default()
}
