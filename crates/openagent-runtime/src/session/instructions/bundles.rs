//! Instruction bundle assembly, versioning, and persistence helpers.

use crate::store::PersistedData;
use openagent_protocol::policy::{
    ContentOrigin, InstructionBundle, PinnedSkill, TrustLevel, WorkspaceInstructions,
};
use serde::{Deserialize, Serialize};

/// Maximum number of superseded bundle versions retained per session.
pub const MAX_BUNDLE_HISTORY: usize = 8;

/// Stored instruction bundles for one session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionBundles {
    /// The current immutable bundle injected into provider requests.
    #[serde(default)]
    pub current: Option<InstructionBundle>,
    /// Superseded bundle versions, oldest first, bounded by [`MAX_BUNDLE_HISTORY`].
    #[serde(default)]
    pub history: Vec<InstructionBundle>,
}

/// The trusted inputs expected for a session, before bundle versioning.
///
/// Gathered by the harness from trusted sources only (the harness system
/// prompt, user settings memory, pinned skill hashes, and workspace
/// instructions with their trust level).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedTrustedInputs {
    /// Stable bundle identifier, e.g. `bundle-<session_id>`.
    pub bundle_id: String,
    /// First version number for a fresh bundle.
    pub version: u32,
    /// Harness system prompt.
    pub system_prompt: String,
    /// Global user memory text.
    pub global_memory: String,
    /// Workspace instruction entries with trust and origin.
    pub workspace_instructions: Vec<WorkspaceInstructions>,
    /// Pinned skills with content hashes.
    pub pinned_skills: Vec<PinnedSkill>,
    /// Human-readable effective policy summary.
    pub policy_summary: String,
}

impl ExpectedTrustedInputs {
    /// Assembles the immutable bundle described by these inputs.
    pub fn assemble(&self) -> InstructionBundle {
        InstructionBundle::new(
            self.bundle_id.clone(),
            self.version,
            self.system_prompt.clone(),
            self.global_memory.clone(),
            self.workspace_instructions.clone(),
            self.pinned_skills.clone(),
            self.policy_summary.clone(),
        )
    }
}

/// Builds workspace instruction entries from one workspace instruction file.
///
/// Returns `None` for blank content. The origin is `FileContent { path }` and
/// the trust level is the workspace's trust level.
pub fn workspace_instructions_from_file(
    path: &str,
    raw: &str,
    trust: TrustLevel,
) -> Option<WorkspaceInstructions> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(WorkspaceInstructions::new(
        trimmed,
        trust,
        ContentOrigin::FileContent {
            path: path.to_owned(),
        },
    ))
}

/// Returns the bundle to persist for a session: when `previous` has identical
/// content (every field except the version), the previous bundle is returned
/// unchanged so the version is stable; otherwise `candidate` is rebuilt with
/// `previous.version + 1` (or its own version when there is no previous
/// bundle).
pub fn versioned_bundle(
    previous: Option<&InstructionBundle>,
    candidate: &InstructionBundle,
) -> InstructionBundle {
    match previous {
        Some(previous) if same_bundle_content(previous, candidate) => previous.clone(),
        Some(previous) => rebuild_with_version(candidate, previous.version().saturating_add(1)),
        None => rebuild_with_version(candidate, candidate.version().max(1)),
    }
}

fn rebuild_with_version(candidate: &InstructionBundle, version: u32) -> InstructionBundle {
    InstructionBundle::new(
        candidate.bundle_id().to_owned(),
        version,
        candidate.system_prompt().to_owned(),
        candidate.global_memory().to_owned(),
        candidate.workspace_instructions().to_vec(),
        candidate.pinned_skills().to_vec(),
        candidate.policy_summary().to_owned(),
    )
}

fn same_bundle_content(a: &InstructionBundle, b: &InstructionBundle) -> bool {
    a.bundle_id() == b.bundle_id()
        && a.system_prompt() == b.system_prompt()
        && a.global_memory() == b.global_memory()
        && a.workspace_instructions() == b.workspace_instructions()
        && a.pinned_skills() == b.pinned_skills()
        && a.policy_summary() == b.policy_summary()
}

/// Records `candidate` as the current bundle for `session_id`.
///
/// When the existing current bundle has identical content, the existing bundle
/// (and its version) is kept and returned. Otherwise the new bundle gets
/// `previous.version + 1`, the superseded bundle moves into the bounded
/// history, and the new bundle becomes current. No transcript is touched:
/// memory changes create a new bundle version without rewriting the
/// transcript.
pub fn save_bundle(
    data: &mut PersistedData,
    session_id: &str,
    candidate: &InstructionBundle,
) -> InstructionBundle {
    let entry = data
        .instruction_bundles
        .entry(session_id.to_owned())
        .or_default();
    if let Some(current) = &entry.current {
        if same_bundle_content(current, candidate) {
            return current.clone();
        }
        let next_version = current.version().saturating_add(1);
        let next = rebuild_with_version(candidate, next_version);
        if let Some(previous) = entry.current.replace(next.clone()) {
            entry.history.push(previous);
            if entry.history.len() > MAX_BUNDLE_HISTORY {
                let overflow = entry.history.len() - MAX_BUNDLE_HISTORY;
                entry.history.drain(0..overflow);
            }
        }
        return next;
    }
    let first = rebuild_with_version(candidate, candidate.version().max(1));
    entry.current = Some(first.clone());
    first
}

/// Returns the current bundle for `session_id`, if one was persisted.
pub fn current_bundle<'a>(
    data: &'a PersistedData,
    session_id: &str,
) -> Option<&'a InstructionBundle> {
    data.instruction_bundles
        .get(session_id)
        .and_then(|entry| entry.current.as_ref())
}

/// Returns the retained bundle with `version` for `session_id`, searching the
/// current bundle and the history.
pub fn bundle_at_version<'a>(
    data: &'a PersistedData,
    session_id: &str,
    version: u32,
) -> Option<&'a InstructionBundle> {
    let entry = data.instruction_bundles.get(session_id)?;
    if let Some(current) = &entry.current
        && current.version() == version
    {
        return Some(current);
    }
    entry
        .history
        .iter()
        .find(|bundle| bundle.version() == version)
}

/// Returns the superseded bundle history for `session_id`, oldest first.
pub fn bundle_history<'a>(data: &'a PersistedData, session_id: &str) -> &'a [InstructionBundle] {
    data.instruction_bundles
        .get(session_id)
        .map_or(&[], |entry| entry.history.as_slice())
}
