//! Subagent tool definitions, call signatures, batch validation, and response parsing.

use super::super::persistence::{ToolMessageMetadata, ToolOutcomeKind};
use super::super::{
    BTreeMap, SubagentExecCtx, SubagentId, Value, append_tool_message_with_outcome,
    atomic_write_json, new_id, tool_definitions_json,
};
use super::runner::SubagentModelTurn;
use std::collections::BTreeSet;
use std::path::Path;

pub(super) fn build_subagent_assistant_message(
    ctx: &SubagentExecCtx<'_>,
    turn: &SubagentModelTurn,
    include_tools: bool,
) -> Value {
    let tool_calls = if include_tools {
        turn.tool_calls.as_slice()
    } else {
        &[]
    };
    let mut msg = if tool_calls.is_empty() {
        serde_json::json!({ "role": "assistant", "content": turn.content })
    } else {
        serde_json::json!({
            "role": "assistant",
            "content": if turn.content.is_empty() { Value::Null } else { Value::String(turn.content.clone()) },
            "tool_calls": tool_calls,
        })
    };
    let conn = turn.served_connection_id.as_deref().or_else(|| {
        ctx.parent
            .gateway
            .as_ref()
            .and_then(|g| g.connection_id.as_deref())
    });
    let model = turn
        .served_model_id
        .as_deref()
        .or(Some(ctx.parent.model.as_str()));
    if !turn.opaque_blocks.is_empty()
        && let Ok(val) = serde_json::to_value(&turn.opaque_blocks)
        && let Some(obj) = msg.as_object_mut()
    {
        obj.insert("opaque_blocks".to_owned(), val);
    }
    if !turn.output_blocks.is_empty()
        && let Ok(val) = serde_json::to_value(&turn.output_blocks)
        && let Some(obj) = msg.as_object_mut()
    {
        obj.insert("output_blocks".to_owned(), val);
    }
    let canonical = if turn.output_blocks.is_empty() {
        crate::gateway::transport::synthesize_flat_canonical_blocks(
            &turn.opaque_blocks,
            "",
            &turn.content,
            tool_calls,
            conn,
            model,
        )
    } else {
        crate::gateway::transport::output_blocks_to_canonical_checked(
            &turn.output_blocks,
            conn,
            model,
        )
    };
    crate::gateway::transport::insert_canonical_blocks(&mut msg, canonical);
    msg
}

pub(super) enum SubagentBatchOutcome {
    Validated(Vec<(String, String, BTreeMap<String, Value>, String)>),
    RetryTurn,
    Fail {
        activity: &'static str,
        error: String,
    },
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare_subagent_tool_batch(
    ctx: &SubagentExecCtx<'_>,
    sub_id: &SubagentId,
    sub_turn: usize,
    model_turn: &mut SubagentModelTurn,
    msgs: &mut Vec<Value>,
    child_transcript_path: &Path,
) -> SubagentBatchOutcome {
    let tool_calls = std::mem::take(&mut model_turn.tool_calls);
    let mut used_sub_ids: BTreeSet<String> = tool_calls
        .iter()
        .filter_map(|tc| tc.get("id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let mut normalized_tool_calls: Vec<Value> = Vec::with_capacity(tool_calls.len());
    let mut materialized_ids: Vec<String> = Vec::with_capacity(tool_calls.len());
    for mut tc in tool_calls {
        let call_id = tc
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || {
                    let mut candidate = new_id("tc");
                    let mut suffix = 1usize;
                    while !used_sub_ids.insert(candidate.clone()) {
                        candidate = format!("{}_{suffix}", new_id("tc"));
                        suffix = suffix.saturating_add(1);
                    }
                    candidate
                },
                str::to_owned,
            );
        if let Some(obj) = tc.as_object_mut() {
            obj.insert("id".to_owned(), Value::String(call_id.clone()));
        }
        materialized_ids.push(call_id);
        normalized_tool_calls.push(tc);
    }
    model_turn.tool_calls = normalized_tool_calls;

    let mut tool_names: Vec<String> = Vec::with_capacity(model_turn.tool_calls.len());
    let mut raw_args_vec: Vec<String> = Vec::with_capacity(model_turn.tool_calls.len());
    for tc in &model_turn.tool_calls {
        let func = tc.get("function");
        let tool_name = func
            .and_then(|f| f.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let Some(Value::String(args_raw)) = func.and_then(|f| f.get("arguments")) else {
            return SubagentBatchOutcome::Fail {
                activity: "Invalid tool arguments",
                error: format!("Subagent rejected non-string arguments for tool `{tool_name}`."),
            };
        };
        tool_names.push(tool_name);
        raw_args_vec.push(args_raw.clone());
    }
    let batch_refs: Vec<super::super::BatchToolCallRef<'_>> = materialized_ids
        .iter()
        .zip(tool_names.iter())
        .zip(raw_args_vec.iter())
        .map(|((id, name), arguments)| super::super::BatchToolCallRef {
            id: id.as_str(),
            name: name.as_str(),
            arguments: arguments.as_str(),
            raw_arguments: None,
        })
        .collect();
    let max_slots = crate::gateway::limits::DecoderLimits::default().max_tool_call_slots;
    match super::super::validate_tool_batch(&batch_refs, max_slots) {
        Ok(parsed_maps) => SubagentBatchOutcome::Validated(
            materialized_ids
                .iter()
                .zip(tool_names.iter())
                .zip(parsed_maps)
                .zip(raw_args_vec.iter())
                .map(|(((id, name), map), raw)| (id.clone(), name.clone(), map, raw.clone()))
                .collect(),
        ),
        Err(super::super::BatchValidationError::Structural(error)) => SubagentBatchOutcome::Fail {
            activity: "Invalid tool batch",
            error,
        },
        Err(super::super::BatchValidationError::Arguments { bad_slot, error }) => {
            let child_logical_turn_id = i64::try_from(sub_turn).unwrap_or(0).saturating_add(1);
            msgs.push(build_subagent_assistant_message(ctx, model_turn, true));
            if let Err(err) = atomic_write_json(child_transcript_path, &Value::Array(msgs.clone()))
            {
                return SubagentBatchOutcome::Fail {
                    activity: "Transcript write failed",
                    error: format!("Failed to persist subagent transcript: {err}"),
                };
            }
            let mut arr = Value::Array(std::mem::take(msgs));
            for (idx, (tid, tname)) in materialized_ids.iter().zip(tool_names.iter()).enumerate() {
                let text = if idx == bad_slot {
                    error.clone()
                } else {
                    format!("Batch rejected before dispatch: {error}")
                };
                if let Err(err) = append_tool_message_with_outcome(
                    &mut arr,
                    tid,
                    &text,
                    ToolMessageMetadata {
                        name: tname,
                        is_error: true,
                        outcome: ToolOutcomeKind::ValidationFailed,
                        attempt_id: None,
                        run_id: Some(ctx.policy_run_id),
                        agent_scope: Some(sub_id.as_str()),
                        logical_turn_id: Some(child_logical_turn_id),
                    },
                ) {
                    return SubagentBatchOutcome::Fail {
                        activity: "Transcript error",
                        error: err,
                    };
                }
            }
            if let Err(err) = atomic_write_json(child_transcript_path, &arr) {
                return SubagentBatchOutcome::Fail {
                    activity: "Transcript write failed",
                    error: format!("Failed to persist subagent transcript: {err}"),
                };
            }
            *msgs = arr.as_array().cloned().unwrap_or_default();
            SubagentBatchOutcome::RetryTurn
        }
    }
}

#[cfg(test)]
pub(crate) fn subagent_tool_definitions() -> Value {
    subagent_tool_definitions_for_mode(false)
}

pub(crate) fn subagent_tool_definitions_for_mode(is_write: bool) -> Value {
    let mut defs = tool_definitions_json();
    if let Some(items) = defs.as_array_mut() {
        items.retain(|item| {
            item.get("function")
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                == Some("bash")
        });
        if !is_write && let Some(func) = items.first_mut().and_then(|item| item.get_mut("function"))
        {
            func["description"] = Value::String(
                "Run a read-only bash command via `bash -lc` in the assigned workspace directory under the active permission policy. Mutating commands are blocked; returns combined stdout and stderr plus exit code."
                    .to_owned(),
            );
        }
    }
    defs
}

pub(crate) fn subagent_tool_call_signature(
    tool_name: &str,
    args: &BTreeMap<String, Value>,
) -> String {
    serde_json::to_string(&(tool_name, args)).unwrap_or_else(|_| tool_name.to_owned())
}

pub(crate) fn parse_subagent_message(
    payload: &Value,
) -> (
    String,
    Option<String>,
    Vec<Value>,
    Option<crate::gateway::FinishReason>,
) {
    let Some(choice) = payload
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter().enumerate().find_map(|(pos, c)| {
                let idx = c.get("index").and_then(Value::as_u64).unwrap_or(pos as u64);
                (idx == 0).then_some(c)
            })
        })
    else {
        return (String::new(), None, Vec::new(), None);
    };
    let mut finish_reason = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .map(|s| match s {
            "stop" => crate::gateway::FinishReason::Stop,
            "tool_calls" | "function_call" => crate::gateway::FinishReason::ToolCalls,
            "length" => crate::gateway::FinishReason::Length,
            "content_filter" => crate::gateway::FinishReason::ContentFilter,
            "refusal" => crate::gateway::FinishReason::Refusal,
            _ => crate::gateway::FinishReason::Incomplete,
        });
    let Some(message) = choice.get("message") else {
        return (String::new(), None, Vec::new(), finish_reason);
    };
    let content = message
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let refusal = message
        .get("refusal")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if refusal.is_some()
        && matches!(
            finish_reason,
            None | Some(
                crate::gateway::FinishReason::Stop | crate::gateway::FinishReason::ToolCalls
            )
        )
    {
        finish_reason = Some(crate::gateway::FinishReason::Refusal);
    }
    let tool_calls = message
        .get("tool_calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    (content, refusal, tool_calls, finish_reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_subagent_bash_desc_does_not_claim_os_user_perms() {
        let defs = subagent_tool_definitions();
        let desc = defs[0]["function"]["description"].as_str().unwrap_or("");
        assert!(
            !desc.contains("current OS user permissions"),
            "read-only subagent bash description must not claim full OS user permissions: {desc}"
        );
    }
}
