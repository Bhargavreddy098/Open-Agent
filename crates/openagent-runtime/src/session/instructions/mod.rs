//! Trusted instruction bundle assembly, persistence, and transcript v2 helpers.
//!
//! Phase 1 of `docs/refactor-plan.md` separates trusted instructions from the
//! editable transcript. An [`InstructionBundle`](openagent_protocol::policy::InstructionBundle) is immutable once built
//! (content-hashed by the protocol crate); the transcript stores conversation
//! messages only, and the request compiler prepends the bundle as system
//! messages at request time.
//!
//! Everything in this module is pure and IO-free: functions operate on
//! caller-supplied values and [`PersistedData`](crate::store::PersistedData), never on the filesystem or a
//! clock. File backup, atomic writes, and request transmission belong to the
//! Freehand harness that calls these helpers.
//!
//! # Transcript format v2
//!
//! ```json
//! { "version": 2, "bundleId": "bundle-<session>", "revision": 1, "messages": [ ... ] }
//! ```
//!
//! - `messages` holds conversation messages only: `user`, `assistant`, and
//!   `tool` roles. A `system` role inside `messages` is rejected by
//!   [`validate_conversation_messages`] and [`compile_request_messages`].
//! - `bundleId` names the trusted [`InstructionBundle`](openagent_protocol::policy::InstructionBundle) persisted for the
//!   session; the bundle is never stored inside the transcript.
//! - `revision` increases on every committed transcript write and is used for
//!   startup reconciliation.
//!
//! Format v1 is the legacy bare JSON array of provider-native messages, which
//! may contain `system` entries. [`migrate_transcript_v1`] extracts those
//! entries into an [`InstructionBundle`](openagent_protocol::policy::InstructionBundle) after verifying them against the
//! expected trusted inputs: a matching system prompt or harness memory message
//! is adopted; anything else is recorded as tampered and never adopted as
//! trusted instruction.
//!
//! # Untrusted workspace guidance
//!
//! Workspace instructions (`AGENTS.md`) carry their workspace trust level.
//! Trusted instructions compile into a system section labeled with
//! `WorkspaceInstructions::trust_label`. Untrusted guidance compiles into a
//! system message that explicitly labels the block as untrusted data rather
//! than instructions, so a hostile repository cannot read as system authority.

mod bundles;
mod transcript;

#[cfg(test)]
mod tests;

pub use bundles::{
    ExpectedTrustedInputs, MAX_BUNDLE_HISTORY, SessionBundles, bundle_at_version, bundle_history,
    current_bundle, save_bundle, versioned_bundle, workspace_instructions_from_file,
};
pub use transcript::{
    MEMORY_HASH_PREFIX, TRANSCRIPT_VERSION_V2, TamperedEntry, TranscriptMigration,
    compile_request_messages, is_v2_transcript, migrate_transcript_v1, new_v2_transcript,
    transcript_bundle_id, transcript_messages, transcript_revision, validate_conversation_messages,
    validate_v2_envelope,
};
