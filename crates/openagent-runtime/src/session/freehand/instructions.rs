//! Instruction bundle assembly, context cache compilation, and origin labeling.

use super::FREEHAND_SYSTEM_PROMPT;
use super::config::FreehandTurnConfig;
use super::policy::trust_level_of;
use super::transcript::atomic_write_json;
use openagent_protocol::policy::{ContentOrigin, InstructionBundle};
use serde_json::Value;
use std::path::Path;

/// Assembles the trusted instruction bundle inputs for one run.
///
/// The harness system prompt, pre-built memory block, and workspace
/// instructions (trust-labeled from the persisted record) form the immutable
/// [`InstructionBundle`] that the request compiler prepends. Policy summary
/// names the trust ceiling and permission mode for request-time visibility.
pub(super) fn expected_trusted_inputs(
    config: &FreehandTurnConfig,
) -> crate::instructions::ExpectedTrustedInputs {
    let workspace_instructions = config
        .workspace_instructions
        .as_deref()
        .and_then(|raw| {
            crate::instructions::workspace_instructions_from_file(
                "AGENTS.md",
                raw,
                trust_level_of(&config.workspace_trust),
            )
        })
        .into_iter()
        .collect();
    crate::instructions::ExpectedTrustedInputs {
        bundle_id: format!("bundle-{}", config.session_id.as_str()),
        version: 1,
        system_prompt: FREEHAND_SYSTEM_PROMPT.to_owned(),
        global_memory: config.memory_context.clone().unwrap_or_default(),
        workspace_instructions,
        pinned_skills: Vec::new(),
        policy_summary: format!(
            "workspace {}; permission mode {}",
            config.workspace_trust.level().label(),
            config.permission_mode.label()
        ),
    }
}

/// Persists the run's instruction bundle next to the transcript as a
/// hash-addressed session sidecar.
///
/// Identical content keeps the previous sidecar version; a memory or
/// workspace-instruction change bumps the version. The transcript file itself
/// is never rewritten by a bundle change.
pub(super) fn persist_run_instruction_bundle(
    config: &FreehandTurnConfig,
    session_dir: &Path,
) -> Result<InstructionBundle, String> {
    let expected = expected_trusted_inputs(config);
    let bundle_path = session_dir.join("instruction-bundle.json");
    let previous = std::fs::read_to_string(&bundle_path)
        .ok()
        .and_then(|text| serde_json::from_str::<InstructionBundle>(&text).ok());
    let bundle = crate::instructions::versioned_bundle(previous.as_ref(), &expected.assemble());
    let encoded =
        serde_json::to_value(&bundle).map_err(|e| format!("serialize instruction bundle: {e}"))?;
    atomic_write_json(&bundle_path, &encoded)?;
    Ok(bundle)
}

/// Compiles provider request messages for one model turn.
///
/// The trusted bundle's system messages come first, followed by the
/// conversation messages with every transcript `system`/`developer` entry
/// removed: trusted instructions are injected from the immutable bundle and are
/// never sourced from the model-editable transcript. Tool outputs, MCP results,
/// file contents, and subagent results are wrapped with their trusted
/// [`ContentOrigin`] label so the model sees them as untrusted data rather than
/// authority. If compilation fails (an unexpected conversation shape), the
/// legacy bundle compilation is tried next and finally the unmodified transcript
/// is sent unchanged, matching the pre-bundle request behavior.
pub(super) fn prepare_compile_inputs(
    bundle: &InstructionBundle,
    transcript: &Value,
    revision: u64,
    run_id: &str,
) -> (Value, Vec<crate::harness::MessageOrigin>) {
    let source_messages = crate::instructions::transcript_messages(transcript).unwrap_or(&[]);
    let conversation: Vec<Value> = source_messages
        .iter()
        .filter(|message| {
            !matches!(
                message.get("role").and_then(Value::as_str),
                Some("system" | "developer")
            )
        })
        .cloned()
        .collect();
    let origins = message_origins(&conversation, run_id);
    let envelope =
        crate::instructions::new_v2_transcript(bundle.bundle_id(), revision, &conversation);
    (envelope, origins)
}

pub(super) fn compile_with_context_cache(
    cache: &mut crate::harness::ContextCache,
    bundle: &InstructionBundle,
    envelope: &Value,
    origins: &[crate::harness::MessageOrigin],
    revision: u64,
    original_transcript: &Value,
) -> Value {
    let misses_before = cache.misses();
    match cache.get_or_compile_with_revision(bundle, envelope, &[], origins, Some(revision)) {
        Ok(compiled) => {
            let messages = Value::Array(compiled.messages.clone());
            let notices = compiled.notices.clone();
            if cache.misses() > misses_before {
                for notice in &notices {
                    tracing::warn!(notice = %notice, "request compiler notice");
                }
            }
            messages
        }
        Err(err) => {
            tracing::warn!(error = %err, "untrusted-origin request compilation failed; retrying legacy request path");
            let conversation = crate::instructions::transcript_messages(envelope)
                .map_or_else(Vec::new, <[Value]>::to_vec);
            match crate::instructions::compile_request_messages(bundle, &Value::Array(conversation))
            {
                Ok(messages) => Value::Array(messages),
                Err(fallback_err) => {
                    tracing::warn!(error = %fallback_err, "transcript did not compile into the request; sending it unchanged");
                    original_transcript.clone()
                }
            }
        }
    }
}

#[cfg(test)]
pub(super) fn compiled_request_messages_cached(
    cache: &mut crate::harness::ContextCache,
    bundle: &InstructionBundle,
    transcript: &Value,
    revision: u64,
    run_id: &str,
) -> Value {
    let (envelope, origins) = prepare_compile_inputs(bundle, transcript, revision, run_id);
    compile_with_context_cache(cache, bundle, &envelope, &origins, revision, transcript)
}

#[cfg(test)]
pub(super) fn compiled_request_messages(
    bundle: &InstructionBundle,
    transcript: &Value,
    run_id: &str,
) -> Value {
    let mut cache = crate::harness::ContextCache::new();
    let revision = if crate::instructions::is_v2_transcript(transcript) {
        crate::instructions::transcript_revision(transcript).unwrap_or(1)
    } else {
        1
    };
    compiled_request_messages_cached(&mut cache, bundle, transcript, revision, run_id)
}

/// Builds trusted origin tags for the conversation messages passed to the
/// request compiler.
///
/// Only tool-role messages receive an entry: `spawn_subagent` results carry the
/// [`ContentOrigin::Subagent`] origin keyed by their stable tool-call id, every
/// other tool result (including MCP `mcp__<server>__<tool>` calls) carries
/// [`ContentOrigin::AgentTool`], and an unmatched tool message falls back to
/// [`ContentOrigin::External`]. User and assistant messages get no entry so the
/// user's own input stays verbatim and the model's replay is unchanged.
pub(super) fn message_origins(
    conversation: &[Value],
    run_id: &str,
) -> Vec<crate::harness::MessageOrigin> {
    conversation
        .iter()
        .enumerate()
        .filter_map(|(index, message)| {
            if message.get("role").and_then(Value::as_str) != Some("tool") {
                return None;
            }
            let tool_call_id = message
                .get("tool_call_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let origin = if tool_call_id.is_empty() {
                ContentOrigin::External
            } else {
                match tool_name_for_call(conversation, tool_call_id) {
                    Some(name) if name == "spawn_subagent" => ContentOrigin::Subagent {
                        run_id: tool_call_id.to_owned(),
                    },
                    Some(_) => ContentOrigin::AgentTool {
                        run_id: run_id.to_owned(),
                        tool_call_id: tool_call_id.to_owned(),
                    },
                    None => ContentOrigin::External,
                }
            };
            Some(crate::harness::MessageOrigin::new(index, origin))
        })
        .collect()
}

/// Finds the tool name of `tool_call_id` in the conversation's assistant
/// `tool_calls`, accepting both the `function.name` and flat `name` shapes.
pub(super) fn tool_name_for_call(conversation: &[Value], tool_call_id: &str) -> Option<String> {
    for message in conversation {
        if message.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(calls) = message.get("tool_calls").and_then(Value::as_array) else {
            continue;
        };
        for call in calls {
            if call.get("id").and_then(Value::as_str) != Some(tool_call_id) {
                continue;
            }
            let name = call
                .get("function")
                .and_then(|function| function.get("name"))
                .and_then(Value::as_str)
                .or_else(|| call.get("name").and_then(Value::as_str));
            if let Some(name) = name {
                return Some(name.to_owned());
            }
        }
    }
    None
}
