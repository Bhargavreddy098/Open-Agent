mod cache;
mod compiler;

use super::ToolSchema;
use crate::instructions::{self, ExpectedTrustedInputs, workspace_instructions_from_file};
use openagent_protocol::policy::{InstructionBundle, PinnedSkill, TrustLevel};
use serde_json::{Value, json};

fn sample_bundle() -> Result<InstructionBundle, String> {
    let workspace =
        workspace_instructions_from_file("AGENTS.md", "Prefer small commits.", TrustLevel::Trusted)
            .ok_or_else(|| "workspace instructions must not be blank".to_owned())?;
    let inputs = ExpectedTrustedInputs {
        bundle_id: "bundle-session-1".to_owned(),
        version: 1,
        system_prompt: "HARNESS SYSTEM PROMPT".to_owned(),
        global_memory: "Remember the build uses Rust 2024.".to_owned(),
        workspace_instructions: vec![workspace],
        pinned_skills: vec![PinnedSkill::new("rust", "abc123")],
        policy_summary: "workspace trusted; sandbox host-process".to_owned(),
    };
    Ok(inputs.assemble())
}

fn bundle_prefix(bundle: &InstructionBundle) -> Result<Vec<Value>, String> {
    let empty = instructions::new_v2_transcript(bundle.bundle_id(), 0, &[]);
    instructions::compile_request_messages(bundle, &empty)
}

fn simple_transcript(bundle: &InstructionBundle, revision: u64) -> Value {
    instructions::new_v2_transcript(
        bundle.bundle_id(),
        revision,
        &[
            json!({ "role": "user", "content": format!("hello revision {revision}") }),
            json!({ "role": "assistant", "content": "hi" }),
        ],
    )
}

fn sample_tool(name: &str) -> ToolSchema {
    ToolSchema::new(
        name,
        "Run a shell command.",
        json!({
            "type": "object",
            "properties": { "command": { "type": "string" } },
            "required": ["command"],
            "additionalProperties": false
        }),
    )
}
