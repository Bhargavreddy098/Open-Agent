//! Provider-agnostic request compilation and in-memory context cache (Phase 6).
//!
//! This module implements the request compiler described in Phase 6 of
//! `docs/refactor-plan.md`. It builds a provider request from four trusted
//! pieces of harness state:
//!
//! 1. the immutable [`InstructionBundle`](openagent_protocol::policy::InstructionBundle)
//!    (trusted system instructions);
//! 2. the editable transcript v2 (`serde_json::Value` envelope);
//! 3. the tool schemas advertised to the provider ([`ToolSchema`]);
//! 4. origin tags supplied by the harness ([`MessageOrigin`]).
//!
//! Everything here is pure and in-memory: no function in this module reads the
//! filesystem, spawns a process, or touches a clock.
//!
//! # Tampering policy
//!
//! Trusted instructions are always compiled from the bundle at request time
//! through [`crate::instructions::compile_request_messages`]. A transcript that is
//! not a valid format v2 envelope (including a legacy v1 bare array) is
//! rejected with [`HarnessError::InvalidTranscript`].
//!
//! Any `system` or `developer` role found inside the transcript's `messages`
//! is untrusted, model-editable content. The compiler **strips** those
//! messages, records a diagnostic notice for each one in
//! [`CompiledRequest::notices`], and still injects the trusted bundle. They are
//! never forwarded to the provider as system or developer messages, and even a
//! transcript message whose text matches the harness system prompt is not
//! adopted as trusted.
//!
//! # Origin labels
//!
//! Only [`ContentOrigin::User`](openagent_protocol::policy::ContentOrigin::User) is a
//! trusted authority. Tool-role messages and any message carrying an explicit non-user
//! origin tag are wrapped in a visible `<<<UNTRUSTED_ORIGIN [...] ... UNTRUSTED_ORIGIN>>>`
//! marker in the compiled message content; when content is not textual, a structured
//! `untrustedOrigin` field is attached instead. Plain `user` messages keep
//! their verbatim content, and plain `assistant` replay (the model's own
//! earlier output, with no explicit non-user origin) is left untouched.
//!
//! # Context cache
//!
//! [`ContextCache`] caches compiled requests in memory keyed by the transcript
//! revision (from the transcript's `revision` field or a caller-supplied
//! override), the bundle id/version/content hash, the tool-schema digest, and
//! the origin-tag digest. Any change to one of those inputs is a cache miss.
//! The cache is bounded by [`DEFAULT_CONTEXT_CACHE_CAPACITY`] entries with
//! least-recently-used eviction.

mod cache;
mod compiler;
mod origin;
#[cfg(test)]
mod tests;
mod types;

/// Default maximum number of compiled requests retained by [`ContextCache`].
pub const DEFAULT_CONTEXT_CACHE_CAPACITY: usize = 8;

/// Prefix of the untrusted-origin marker wrapping non-user content.
pub const UNTRUSTED_ORIGIN_PREFIX: &str = "<<<UNTRUSTED_ORIGIN [";

/// Suffix of the untrusted-origin marker wrapping non-user content.
pub const UNTRUSTED_ORIGIN_SUFFIX: &str = "UNTRUSTED_ORIGIN>>>";

pub use cache::ContextCache;
pub use compiler::{
    compile_request, compile_request_with_revision, guard_compacted_transcript,
    starts_with_bundle_system_messages,
};
pub use types::{CompiledRequest, HarnessError, MessageOrigin, ToolSchema};
