//! Subagent tool definitions, call signatures, and response parsing.

use super::super::{BTreeMap, Value, tool_definitions_json};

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
