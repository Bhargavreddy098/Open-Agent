mod instructions;
mod trust;

use super::{
    ContentOrigin, InstructionBundle, PinnedSkill, TrustLevel, WorkspaceInstructions, WorkspaceRoot,
};

pub(super) trait JsonExt<T> {
    fn json_err(self) -> Result<T, String>;
}

impl<T> JsonExt<T> for Result<T, serde_json::Error> {
    fn json_err(self) -> Result<T, String> {
        self.map_err(|err| err.to_string())
    }
}

pub(super) fn temp_root() -> Result<WorkspaceRoot, String> {
    WorkspaceRoot::new(std::env::temp_dir())
}

pub(super) fn sample_instruction(trust: TrustLevel) -> WorkspaceInstructions {
    WorkspaceInstructions::new(
        "Follow repository conventions.",
        trust,
        ContentOrigin::FileContent {
            path: "AGENTS.md".to_owned(),
        },
    )
}

pub(super) fn sample_bundle(
    system_prompt: &str,
    instruction_trust: TrustLevel,
    skills: Vec<PinnedSkill>,
) -> InstructionBundle {
    InstructionBundle::new(
        "bundle-1",
        3,
        system_prompt,
        "Global memory.",
        vec![sample_instruction(instruction_trust)],
        skills,
        "Sandbox required; network denied.",
    )
}
