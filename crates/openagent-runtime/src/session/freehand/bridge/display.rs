use crate::agent::AgentEvent;
use openagent_protocol::ToolCallRecord;
use serde_json::Value;

use super::ControlEvent;

pub(super) fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    let mut idx = max_bytes.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

pub(super) fn truncate_string_for_display(s: &mut String, max_bytes: usize) {
    const SUFFIX: &str = "... [truncated]";
    if s.len() <= max_bytes {
        return;
    }
    if max_bytes <= SUFFIX.len() {
        s.truncate(floor_char_boundary(s, max_bytes));
    } else {
        s.truncate(floor_char_boundary(s, max_bytes - SUFFIX.len()));
        s.push_str(SUFFIX);
    }
}

pub(super) fn truncate_harness_notice_for_display(
    event: AgentEvent,
    max_bytes: usize,
) -> (AgentEvent, bool) {
    let AgentEvent::HarnessNotice(mut notice) = event else {
        return (event, false);
    };
    if notice.message.len() <= max_bytes {
        return (AgentEvent::HarnessNotice(notice), false);
    }
    truncate_string_for_display(&mut notice.message, max_bytes);
    (AgentEvent::HarnessNotice(notice), true)
}

fn estimate_json_bytes(val: &Value) -> usize {
    match val {
        Value::Null => 4,
        Value::Bool(b) => {
            if *b {
                4
            } else {
                5
            }
        }
        Value::Number(_) => 16,
        Value::String(s) => s.len().saturating_add(2),
        Value::Array(arr) => arr
            .iter()
            .fold(2usize, |a, v| a.saturating_add(estimate_json_bytes(v))),
        Value::Object(map) => map.iter().fold(2usize, |a, (k, v)| {
            a.saturating_add(k.len())
                .saturating_add(4)
                .saturating_add(estimate_json_bytes(v))
        }),
    }
}

pub(super) fn estimate_tool_record_bytes(record: &ToolCallRecord) -> usize {
    let args = record.args.iter().fold(2usize, |a, (k, v)| {
        a.saturating_add(k.len())
            .saturating_add(4)
            .saturating_add(estimate_json_bytes(v))
    });
    record
        .id
        .as_str()
        .len()
        .saturating_add(record.name.len())
        .saturating_add(record.result.as_ref().map_or(0, String::len))
        .saturating_add(record.error.as_ref().map_or(0, String::len))
        .saturating_add(record.diff.as_ref().map_or(0, String::len))
        .saturating_add(record.server_name.as_ref().map_or(0, String::len))
        .saturating_add(args)
}

pub(super) fn truncate_tool_update_for_display(
    event: AgentEvent,
    max_bytes: usize,
) -> (AgentEvent, bool, Option<String>) {
    let AgentEvent::ToolUpdate {
        message_id,
        mut record,
    } = event
    else {
        return (event, false, None);
    };
    let msg_id = message_id.as_str().to_owned();
    let mut excess = estimate_tool_record_bytes(&record).saturating_sub(max_bytes);
    if excess == 0 {
        return (
            AgentEvent::ToolUpdate { message_id, record },
            false,
            Some(msg_id),
        );
    }
    for field in [&mut record.diff, &mut record.result, &mut record.error] {
        if excess == 0 {
            break;
        }
        if let Some(s) = field.as_mut() {
            let orig = s.len();
            truncate_string_for_display(s, orig.saturating_sub(excess));
            excess = excess.saturating_sub(orig.saturating_sub(s.len()));
        }
    }
    if estimate_tool_record_bytes(&record) > max_bytes {
        record.args.clear();
        record
            .args
            .insert("_truncated".to_owned(), Value::Bool(true));
    }
    let field_cap = (max_bytes / 4).max(64).min(max_bytes);
    if estimate_tool_record_bytes(&record) > max_bytes {
        truncate_string_for_display(&mut record.name, field_cap);
        if let Some(server_name) = record.server_name.as_mut() {
            truncate_string_for_display(server_name, field_cap);
        }
    }
    if estimate_tool_record_bytes(&record) > max_bytes {
        let mut id_owned = record.id.as_str().to_owned();
        truncate_string_for_display(&mut id_owned, field_cap);
        record.id = openagent_protocol::ToolCallId::new(id_owned);
    }
    (
        AgentEvent::ToolUpdate { message_id, record },
        true,
        Some(msg_id),
    )
}

pub(super) fn estimate_control_bytes(ctrl: &ControlEvent) -> usize {
    match ctrl {
        ControlEvent::ToolUpdate(AgentEvent::ToolUpdate { message_id, record }) => message_id
            .as_str()
            .len()
            .saturating_add(estimate_tool_record_bytes(record))
            .max(32),
        ControlEvent::MessageStart { message_id } | ControlEvent::MessageEnd { message_id, .. } => {
            message_id.len().saturating_add(32)
        }
        ControlEvent::Other(AgentEvent::HarnessNotice(n)) => n.message.len().saturating_add(32),
        ControlEvent::ToolUpdate(_) | ControlEvent::StateChange(_) | ControlEvent::Other(_) => 64,
    }
}
