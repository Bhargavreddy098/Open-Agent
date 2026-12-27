//! `load_skill` extension tool handler.

use super::super::config::{FreehandExtensions, FreehandTurnConfig};
use super::super::formatting::build_tool_record;
use super::super::policy::skill_usable_for_trust;
use crate::agent::AgentEvent;
use crate::skills::{MAX_LOADED_SKILL_CHARS, list_skill_resources, read_skill_resource};
use openagent_protocol::{MessageId, SkillMode, ToolCallId, ToolStatus};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::mpsc::Sender;
use std::time::Instant;

pub(crate) fn handle_load_skill_call(
    tool_id: &ToolCallId,
    msg_id: &MessageId,
    args_map: &BTreeMap<String, Value>,
    extensions: Option<&FreehandExtensions>,
    config: &FreehandTurnConfig,
    footer: &str,
    events: &Sender<AgentEvent>,
) -> (String, bool) {
    let running = build_tool_record(tool_id, "load_skill", args_map.clone(), ToolStatus::Running);
    let _ = events.send(AgentEvent::ToolUpdate {
        message_id: msg_id.clone(),
        record: running,
    });
    let started = Instant::now();
    let skill_id = args_map
        .get("skill_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let resource = args_map.get("resource").and_then(Value::as_str);

    let outcome = (|| -> Result<String, String> {
        let Some(ext) = extensions else {
            return Err("No skills are configured in this session.".to_owned());
        };
        if skill_id.is_empty() {
            return Err("`load_skill` requires a non-empty `skill_id`.".to_owned());
        }
        let Some(skill) = ext.skills.iter().find(|s| {
            s.id == skill_id
                && s.enabled
                && !matches!(s.mode, SkillMode::Disabled)
                && skill_usable_for_trust(s, config)
        }) else {
            return Err(format!("Enabled skill `{skill_id}` not found."));
        };
        let body = read_skill_resource(skill, resource, MAX_LOADED_SKILL_CHARS)?;
        let resources = list_skill_resources(skill);
        let res_note = if resource.is_none_or(|r| r.trim().is_empty()) && !resources.is_empty() {
            format!("\n\nAvailable resources: {}", resources.join(", "))
        } else {
            String::new()
        };
        Ok(format!(
            "### Loaded Skill: {} ({}){}\n\n{}{res_note}",
            skill.name,
            skill.id,
            resource
                .filter(|r| !r.trim().is_empty())
                .map(|r| format!(" / {r}"))
                .unwrap_or_default(),
            body
        ))
    })();

    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match outcome {
        Ok(content) => {
            let mut done = build_tool_record(
                tool_id,
                "load_skill",
                args_map.clone(),
                ToolStatus::Completed,
            );
            done.duration_ms = Some(duration_ms);
            done.result = Some(content.chars().take(400).collect());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: done,
            });
            (format!("{content}\n\n{footer}"), true)
        }
        Err(err) => {
            let mut failed =
                build_tool_record(tool_id, "load_skill", args_map.clone(), ToolStatus::Error);
            failed.duration_ms = Some(duration_ms);
            failed.error = Some(err.clone());
            let _ = events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            (format!("load_skill error: {err}\n\n{footer}"), false)
        }
    }
}
