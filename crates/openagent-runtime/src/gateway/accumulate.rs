//! Bounded event accumulator and ordered `OutputBlock` completion model.
//!
//! Preserves exact arrival order and 1:1 signature ownership (Safeguard #1),
//! enforces [`ToolExecutionEligibility`] across all terminal states (Safeguard #2),
//! and accounts decoded payload bytes with delta-adjusted tool-slot replacement
//! (Safeguard #4). Zero dependencies on `crate::gateway::client`.

use crate::gateway::decoder::{
    DecoderAccounting, ToolBlockReason, ToolExecutionEligibility, parse_tool_args_strict,
};
use crate::gateway::limits::{DecodeError, DecoderLimits};
use crate::gateway::{FinishReason, NormalizedStreamEvent, NormalizedUsage, ToolCallArguments};
use openagent_protocol::messages::OpaqueBlock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Completed tool call normalized from streaming deltas or non-streaming JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompletedToolCall {
    /// Zero-based tool call index within the turn.
    pub(crate) index: usize,
    /// Stable provider tool call ID (`call_id` on Responses).
    pub(crate) id: String,
    /// Optional Responses API item ID (`fc_...`) distinct from `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) item_id: Option<String>,
    /// Canonical original tool name (post-alias resolution).
    pub(crate) name: String,
    /// Strictly validated tool arguments (`InvalidRaw` must never execute).
    pub(crate) arguments: ToolCallArguments,
    /// Optional Gemini `thoughtSignature` bound to this exact tool call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) thought_signature: Option<String>,
}

/// Ordered canonical output block emitted by a provider turn (Safeguard #1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub(crate) enum OutputBlock {
    /// Assistant text block with optional owning `thoughtSignature`.
    Text {
        /// Accumulated assistant text.
        text: String,
        /// Optional signature attached directly to this text block.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thought_signature: Option<String>,
    },
    /// Visible reasoning / thinking trace.
    Reasoning(String),
    /// Model refusal text.
    Refusal(String),
    /// Completed tool call in arrival order.
    ToolCall(CompletedToolCall),
    /// Opaque provider block preserved verbatim for scoped replay.
    Opaque(OpaqueBlock),
}

/// Fully accumulated response produced by [`EventAccumulator::finalize`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AccumulatedCompletion {
    /// Authoritative ordered content blocks.
    pub(crate) blocks: Vec<OutputBlock>,
    /// Concatenated assistant text convenience view.
    pub(crate) text: String,
    /// Concatenated reasoning convenience view.
    pub(crate) reasoning: String,
    /// Completed tool calls in deterministic index order.
    pub(crate) tool_calls: Vec<CompletedToolCall>,
    /// Opaque blocks preserved verbatim.
    pub(crate) opaque_blocks: Vec<OpaqueBlock>,
    /// Concatenated refusal text, if any.
    pub(crate) refusal: Option<String>,
    /// Merged token usage.
    pub(crate) usage: NormalizedUsage,
    /// Optional provider response identifier.
    pub(crate) response_id: Option<String>,
    /// Final semantic finish reason.
    pub(crate) finish_reason: FinishReason,
    /// Whether any tool calls in this response are safe to execute.
    pub(crate) execution_eligibility: ToolExecutionEligibility,
}

#[derive(Default)]
struct ToolSlot {
    id: String,
    item_id: Option<String>,
    name: String,
    args_buf: String,
    args_charged: usize,
    completed: Option<CompletedToolCall>,
    thought_signature: Option<String>,
}

/// Bounded per-request accumulator folding [`NormalizedStreamEvent`]s into
/// ordered [`OutputBlock`]s and [`ToolExecutionEligibility`].
pub(crate) struct EventAccumulator {
    limits: DecoderLimits,
    accounting: DecoderAccounting,
    blocks: Vec<OutputBlock>,
    text: String,
    last_text_delta_len: usize,
    reasoning: String,
    refusal: String,
    opaque_blocks: Vec<OpaqueBlock>,
    slots: BTreeMap<usize, ToolSlot>,
    slot_to_block: BTreeMap<usize, usize>,
    usage: NormalizedUsage,
    response_id: Option<String>,
    finish_reason: Option<FinishReason>,
    saw_done: bool,
    saw_inline_error: bool,
    saw_malformed_fc: bool,
    saw_cancelled: bool,
    saw_refusal: bool,
}

impl EventAccumulator {
    /// Creates an empty accumulator governed by `limits`.
    pub(crate) fn new(limits: DecoderLimits) -> Self {
        Self {
            limits,
            accounting: DecoderAccounting::default(),
            blocks: Vec::new(),
            text: String::new(),
            last_text_delta_len: 0,
            reasoning: String::new(),
            refusal: String::new(),
            opaque_blocks: Vec::new(),
            slots: BTreeMap::new(),
            slot_to_block: BTreeMap::new(),
            usage: NormalizedUsage::default(),
            response_id: None,
            finish_reason: None,
            saw_done: false,
            saw_inline_error: false,
            saw_malformed_fc: false,
            saw_cancelled: false,
            saw_refusal: false,
        }
    }

    /// Marks the stream cancelled so finalization blocks all tool execution.
    pub(crate) fn mark_cancelled(&mut self) {
        self.saw_cancelled = true;
    }

    /// Folds one normalized event into the accumulator, enforcing [`DecoderLimits`].
    pub(crate) fn push(&mut self, event: NormalizedStreamEvent) -> Result<(), DecodeError> {
        match event {
            NormalizedStreamEvent::TextDelta(t) => {
                if t.is_empty() {
                    return Ok(());
                }
                let appends_existing = matches!(
                    self.blocks.last(),
                    Some(OutputBlock::Text {
                        thought_signature: None,
                        ..
                    })
                );
                if self.accounting.total_decoded_bytes.saturating_add(t.len())
                    > self.limits.max_total_decoded_bytes
                {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_total_decoded_bytes",
                        max: self.limits.max_total_decoded_bytes,
                    });
                }
                if !appends_existing
                    && self.accounting.content_blocks >= self.limits.max_content_blocks
                {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_content_blocks",
                        max: self.limits.max_content_blocks,
                    });
                }
                self.accounting.charge_decoded(t.len(), &self.limits)?;
                if !appends_existing {
                    self.accounting.charge_content_block(&self.limits)?;
                }
                self.text.push_str(&t);
                self.last_text_delta_len = t.len();
                if let Some(OutputBlock::Text {
                    text,
                    thought_signature: None,
                }) = self.blocks.last_mut()
                {
                    text.push_str(&t);
                } else {
                    self.blocks.push(OutputBlock::Text {
                        text: t,
                        thought_signature: None,
                    });
                }
            }
            NormalizedStreamEvent::TextSignature {
                block_index,
                signature,
            } => {
                if signature.trim().is_empty() {
                    return Ok(());
                }
                let should_split = block_index == self.blocks.len()
                    && self.last_text_delta_len > 0
                    && matches!(
                        self.blocks.last(),
                        Some(OutputBlock::Text {
                            text,
                            thought_signature: None,
                        }) if self.last_text_delta_len < text.len()
                            && text.is_char_boundary(text.len() - self.last_text_delta_len)
                    );
                if should_split {
                    if self.accounting.content_blocks >= self.limits.max_content_blocks {
                        return Err(DecodeError::LimitExceeded {
                            limit: "max_content_blocks",
                            max: self.limits.max_content_blocks,
                        });
                    }
                    self.accounting
                        .charge_metadata(signature.len(), &self.limits)?;
                    self.accounting.charge_content_block(&self.limits)?;
                    if let Some(OutputBlock::Text { text, .. }) = self.blocks.last_mut() {
                        let split_at = text.len() - self.last_text_delta_len;
                        let tail = text.split_off(split_at);
                        self.blocks.push(OutputBlock::Text {
                            text: tail,
                            thought_signature: Some(signature),
                        });
                    }
                    self.last_text_delta_len = 0;
                    return Ok(());
                }
                self.accounting
                    .charge_metadata(signature.len(), &self.limits)?;
                self.last_text_delta_len = 0;
                match self.blocks.get_mut(block_index) {
                    Some(OutputBlock::Text {
                        thought_signature, ..
                    }) => {
                        if let Some(existing) = thought_signature.as_deref()
                            && existing != signature
                        {
                            return Err(DecodeError::Protocol(format!(
                                "conflicting TextSignature on block_index {block_index}"
                            )));
                        }
                        *thought_signature = Some(signature);
                    }
                    _ => {
                        return Err(DecodeError::Protocol(format!(
                            "TextSignature block_index {block_index} does not match an OutputBlock::Text"
                        )));
                    }
                }
            }
            NormalizedStreamEvent::ReasoningDelta(r) => {
                if r.is_empty() {
                    self.last_text_delta_len = 0;
                    return Ok(());
                }
                let appends_existing =
                    matches!(self.blocks.last(), Some(OutputBlock::Reasoning(_)));
                if !appends_existing
                    && self.accounting.content_blocks >= self.limits.max_content_blocks
                {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_content_blocks",
                        max: self.limits.max_content_blocks,
                    });
                }
                self.accounting.charge_reasoning(r.len(), &self.limits)?;
                if !appends_existing {
                    self.accounting.charge_content_block(&self.limits)?;
                }
                self.last_text_delta_len = 0;
                self.reasoning.push_str(&r);
                if let Some(OutputBlock::Reasoning(existing)) = self.blocks.last_mut() {
                    existing.push_str(&r);
                } else {
                    self.blocks.push(OutputBlock::Reasoning(r));
                }
            }
            NormalizedStreamEvent::RefusalDelta(r) => {
                if r.is_empty() {
                    self.last_text_delta_len = 0;
                    return Ok(());
                }
                let appends_existing = matches!(self.blocks.last(), Some(OutputBlock::Refusal(_)));
                if !appends_existing
                    && self.accounting.content_blocks >= self.limits.max_content_blocks
                {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_content_blocks",
                        max: self.limits.max_content_blocks,
                    });
                }
                self.accounting.charge_decoded(r.len(), &self.limits)?;
                if !appends_existing {
                    self.accounting.charge_content_block(&self.limits)?;
                }
                self.last_text_delta_len = 0;
                self.saw_refusal = true;
                self.refusal.push_str(&r);
                if let Some(OutputBlock::Refusal(existing)) = self.blocks.last_mut() {
                    existing.push_str(&r);
                } else {
                    self.blocks.push(OutputBlock::Refusal(r));
                }
            }
            NormalizedStreamEvent::OpaqueBlockComplete(ob) => {
                self.last_text_delta_len = 0;
                let raw_len = json_byte_len(&ob.raw_json);
                self.accounting.charge_metadata(raw_len, &self.limits)?;
                self.accounting.charge_opaque(&self.limits)?;
                self.accounting.charge_content_block(&self.limits)?;
                self.opaque_blocks.push(ob.clone());
                self.blocks.push(OutputBlock::Opaque(ob));
            }
            NormalizedStreamEvent::ToolCallDelta {
                index,
                id,
                item_id,
                name,
                arguments_delta,
                thought_signature,
            } => {
                if !self.slots.contains_key(&index)
                    && self.slots.len() >= self.limits.max_tool_call_slots
                {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_tool_call_slots",
                        max: self.limits.max_tool_call_slots,
                    });
                }
                let slot = self.slots.entry(index).or_default();
                if slot.completed.is_some() {
                    return Err(DecodeError::Protocol(format!(
                        "received ToolCallDelta for already-completed slot {index}"
                    )));
                }
                if let Some(new_id) = id
                    && !new_id.is_empty()
                {
                    if !slot.id.is_empty() && slot.id != new_id {
                        return Err(DecodeError::Protocol(format!(
                            "tool call slot {index} id mutated from `{}` to `{new_id}`",
                            slot.id
                        )));
                    }
                    slot.id = new_id;
                }
                if let Some(iid) = item_id
                    && !iid.is_empty()
                {
                    if let Some(existing) = &slot.item_id
                        && existing != &iid
                    {
                        return Err(DecodeError::Protocol(format!(
                            "tool call slot {index} item_id mutated from `{existing}` to `{iid}`"
                        )));
                    }
                    slot.item_id = Some(iid);
                }
                if let Some(new_name) = name
                    && !new_name.is_empty()
                {
                    if !slot.name.is_empty() && !slot.args_buf.is_empty() && slot.name != new_name {
                        return Err(DecodeError::Protocol(format!(
                            "tool call slot {index} name mutated from `{}` to `{new_name}` after arguments started",
                            slot.name
                        )));
                    }
                    slot.name = new_name;
                }
                if let Some(sig) = thought_signature
                    && !sig.is_empty()
                {
                    self.accounting.charge_metadata(sig.len(), &self.limits)?;
                    slot.thought_signature = Some(sig);
                }
                if !arguments_delta.is_empty() {
                    let next_len = slot.args_charged.saturating_add(arguments_delta.len());
                    self.accounting.charge_tool_args_replace(
                        slot.args_charged,
                        next_len,
                        &self.limits,
                    )?;
                    slot.args_charged = next_len;
                    slot.args_buf.push_str(&arguments_delta);
                }
            }
            NormalizedStreamEvent::ToolCallComplete {
                index,
                id,
                item_id,
                name,
                arguments,
                thought_signature,
            } => {
                if !self.slots.contains_key(&index)
                    && self.slots.len() >= self.limits.max_tool_call_slots
                {
                    return Err(DecodeError::LimitExceeded {
                        limit: "max_tool_call_slots",
                        max: self.limits.max_tool_call_slots,
                    });
                }
                let new_bytes = tool_args_len(&arguments);
                let old_bytes = self.slots.get(&index).map_or(0, |s| s.args_charged);
                self.accounting
                    .charge_tool_args_replace(old_bytes, new_bytes, &self.limits)?;
                if let Some(sig) = &thought_signature
                    && !sig.is_empty()
                {
                    self.accounting.charge_metadata(sig.len(), &self.limits)?;
                }
                let completed = CompletedToolCall {
                    index,
                    id: id.clone(),
                    item_id: item_id.clone(),
                    name: name.clone(),
                    arguments,
                    thought_signature: thought_signature.clone(),
                };
                let slot = self.slots.entry(index).or_default();
                if !slot.id.is_empty() && slot.id != id {
                    return Err(DecodeError::Protocol(format!(
                        "tool call slot {index} id mutated on completion from `{}` to `{id}`",
                        slot.id
                    )));
                }
                if let Some(existing) = &slot.item_id
                    && let Some(new_iid) = &item_id
                    && existing != new_iid
                {
                    return Err(DecodeError::Protocol(format!(
                        "tool call slot {index} item_id mutated on completion from `{existing}` to `{new_iid}`"
                    )));
                }
                if !slot.name.is_empty() && !slot.args_buf.is_empty() && slot.name != name {
                    return Err(DecodeError::Protocol(format!(
                        "tool call slot {index} name mutated on completion from `{}` to `{name}`",
                        slot.name
                    )));
                }
                slot.id = id;
                slot.item_id = item_id;
                slot.name = name;
                slot.args_buf.clear();
                slot.args_charged = new_bytes;
                slot.thought_signature = thought_signature;
                slot.completed = Some(completed.clone());

                if let Some(&block_idx) = self.slot_to_block.get(&index) {
                    if let Some(existing) = self.blocks.get_mut(block_idx) {
                        *existing = OutputBlock::ToolCall(completed);
                    }
                } else {
                    self.accounting.charge_content_block(&self.limits)?;
                    let block_idx = self.blocks.len();
                    self.last_text_delta_len = 0;
                    self.blocks.push(OutputBlock::ToolCall(completed));
                    self.slot_to_block.insert(index, block_idx);
                }
            }
            NormalizedStreamEvent::Usage(u) => {
                let raw_len = json_byte_len(&u.raw_json);
                self.accounting.charge_metadata(raw_len, &self.limits)?;
                self.usage
                    .merge_from_bounded(&u, self.limits.max_metadata_bytes)?;
            }
            NormalizedStreamEvent::ContinuationUpdate { response_id } => {
                if !response_id.is_empty() {
                    self.response_id = Some(response_id);
                }
            }
            NormalizedStreamEvent::Finish(reason) => {
                // Safeguard #2: a later restrictive finish reason must override an earlier Stop/ToolCalls.
                match self.finish_reason {
                    None => self.finish_reason = Some(reason),
                    Some(FinishReason::Stop | FinishReason::ToolCalls)
                        if !matches!(reason, FinishReason::Stop | FinishReason::ToolCalls) =>
                    {
                        self.finish_reason = Some(reason);
                    }
                    Some(_) => {}
                }
            }
            NormalizedStreamEvent::StreamDone => {
                self.saw_done = true;
            }
            NormalizedStreamEvent::InlineError { code, .. } => {
                self.saw_inline_error = true;
                if matches!(
                    code.as_deref(),
                    Some("MALFORMED_FUNCTION_CALL" | "UNEXPECTED_TOOL_CALL")
                ) {
                    self.saw_malformed_fc = true;
                }
            }
            NormalizedStreamEvent::ExtensionEvent { .. } => {
                self.accounting.charge_extension(&self.limits)?;
            }
        }
        Ok(())
    }

    /// Finalizes accumulated state, moves owned buffers out without double copying,
    /// and computes [`ToolExecutionEligibility`] over the final terminal state.
    pub(crate) fn finalize(mut self, terminated_cleanly: bool) -> AccumulatedCompletion {
        let finish_reason = self.finish_reason.unwrap_or(if self.saw_done {
            FinishReason::Incomplete
        } else {
            FinishReason::Other
        });
        let clean_finish = terminated_cleanly
            && self.finish_reason.is_some()
            && matches!(finish_reason, FinishReason::Stop | FinishReason::ToolCalls);

        let mut used_ids: BTreeSet<String> = self
            .slots
            .values()
            .filter_map(|slot| {
                let raw = slot
                    .completed
                    .as_ref()
                    .map_or(slot.id.as_str(), |done| done.id.as_str());
                let trimmed = raw.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            })
            .collect();

        let mut tool_calls = Vec::with_capacity(self.slots.len());
        let mut has_invalid_args = false;
        for (idx, mut slot) in self.slots {
            let tc = if let Some(mut done) = slot.completed.take() {
                if done.id.trim().is_empty() {
                    done.id = allocate_synth_tool_id(idx, &mut used_ids);
                    if let Some(&block_idx) = self.slot_to_block.get(&idx)
                        && let Some(OutputBlock::ToolCall(block_tc)) =
                            self.blocks.get_mut(block_idx)
                    {
                        block_tc.id.clone_from(&done.id);
                    }
                }
                done
            } else {
                let id = if slot.id.trim().is_empty() {
                    allocate_synth_tool_id(idx, &mut used_ids)
                } else {
                    slot.id
                };
                CompletedToolCall {
                    index: idx,
                    id,
                    item_id: slot.item_id,
                    name: slot.name,
                    arguments: parse_tool_args_strict(&slot.args_buf, clean_finish),
                    thought_signature: slot.thought_signature,
                }
            };
            if !matches!(&tc.arguments, ToolCallArguments::Parsed(Value::Object(_))) {
                has_invalid_args = true;
            }
            if !self.slot_to_block.contains_key(&idx) {
                self.blocks.push(OutputBlock::ToolCall(tc.clone()));
            }
            tool_calls.push(tc);
        }

        let execution_eligibility = compute_eligibility(EligibilityInputs {
            cancelled: self.saw_cancelled,
            malformed_fc: self.saw_malformed_fc,
            inline_error: self.saw_inline_error,
            terminated_cleanly,
            explicit_finish: self.finish_reason,
            effective_finish: finish_reason,
            has_invalid_args,
            saw_refusal: self.saw_refusal,
        });

        let refusal = (!self.refusal.is_empty()).then_some(self.refusal);
        AccumulatedCompletion {
            blocks: self.blocks,
            text: self.text,
            reasoning: self.reasoning,
            tool_calls,
            opaque_blocks: self.opaque_blocks,
            refusal,
            usage: self.usage,
            response_id: self.response_id,
            finish_reason,
            execution_eligibility,
        }
    }
}

#[derive(Clone, Copy)]
struct EligibilityInputs {
    cancelled: bool,
    malformed_fc: bool,
    inline_error: bool,
    terminated_cleanly: bool,
    explicit_finish: Option<FinishReason>,
    effective_finish: FinishReason,
    has_invalid_args: bool,
    saw_refusal: bool,
}

fn compute_eligibility(inp: EligibilityInputs) -> ToolExecutionEligibility {
    if inp.cancelled {
        ToolExecutionEligibility::Blocked(ToolBlockReason::Cancelled)
    } else if inp.malformed_fc {
        ToolExecutionEligibility::Blocked(ToolBlockReason::MalformedFunctionCall)
    } else if inp.inline_error {
        ToolExecutionEligibility::Blocked(ToolBlockReason::ProviderError)
    } else if !inp.terminated_cleanly {
        ToolExecutionEligibility::Blocked(ToolBlockReason::UnexpectedEof)
    } else if inp.explicit_finish.is_none() {
        ToolExecutionEligibility::Blocked(ToolBlockReason::MissingTerminalEvent)
    } else if inp.saw_refusal {
        ToolExecutionEligibility::Blocked(ToolBlockReason::Refusal)
    } else {
        match inp.effective_finish {
            FinishReason::ContentFilter => {
                ToolExecutionEligibility::Blocked(ToolBlockReason::ContentFiltered)
            }
            FinishReason::Refusal => ToolExecutionEligibility::Blocked(ToolBlockReason::Refusal),
            FinishReason::Stop | FinishReason::ToolCalls if !inp.has_invalid_args => {
                ToolExecutionEligibility::Eligible
            }
            FinishReason::Stop | FinishReason::ToolCalls => {
                ToolExecutionEligibility::Blocked(ToolBlockReason::InvalidArguments)
            }
            FinishReason::Length
            | FinishReason::Incomplete
            | FinishReason::PauseTurn
            | FinishReason::Other => {
                ToolExecutionEligibility::Blocked(ToolBlockReason::IncompleteOutput)
            }
        }
    }
}

fn allocate_synth_tool_id(idx: usize, used_ids: &mut BTreeSet<String>) -> String {
    let base = format!("synth_{idx}");
    if used_ids.insert(base.clone()) {
        return base;
    }
    let mut suffix = 1usize;
    loop {
        let candidate = format!("{base}_{suffix}");
        if used_ids.insert(candidate.clone()) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

struct CountingWriter(usize);

impl std::io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn json_byte_len(val: &Value) -> usize {
    let mut writer = CountingWriter(0);
    serde_json::to_writer(&mut writer, val).map_or(0, |()| writer.0)
}

fn tool_args_len(args: &ToolCallArguments) -> usize {
    match args {
        ToolCallArguments::Parsed(val) => json_byte_len(val),
        ToolCallArguments::InvalidRaw { raw, .. } => raw.len(),
    }
}

#[cfg(test)]
#[path = "accumulate_tests.rs"]
mod tests;
