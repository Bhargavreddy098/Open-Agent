//! Canonical conversation messages, opaque provider blocks, and continuation state (refactor-plan Phase 5).
//!
//! The canonical transcript stores portable content blocks (text, image, tool
//! call, tool result, and plain reasoning) alongside [`OpaqueBlock`] values
//! that preserve provider-specific payloads verbatim. Opaque blocks are bound
//! to the provider and API kind that produced them; [`ProviderCompatibility`]
//! controls when they may be forwarded to another target, and
//! [`prepare_conversation_for_provider`] omits incompatible blocks with typed
//! [`OmittedBlock`] notices while leaving the stored messages untouched.
//!
//! Provider-signed or encrypted reasoning (for example `Anthropic` `thinking`
//! blocks with signatures, `redacted_thinking` blocks, or `OpenAI` Responses
//! reasoning items) must be stored as [`OpaqueBlock`] values so signatures,
//! encrypted payloads, and unknown fields survive round trips without being
//! reconstructed. [`validate_replay`] refuses malformed provider state instead
//! of silently stripping required fields.

mod blocks;
mod compatibility;
mod continuation;
mod conversation;
mod opaque;
#[cfg(test)]
mod tests;

pub use blocks::{
    Base64ImageSource, BlockValidationError, ContentBlock, ImageBlock, ImageSource, ReasoningBlock,
    TextBlock, ToolCallBlock, ToolResultBlock, UrlImageSource,
};
pub use compatibility::{
    CompatibilityRule, OmittedBlock, PreparedConversation, ProviderCompatibility, TargetProvenance,
    prepare_conversation_for_provider, prepare_conversation_for_provider_with_provenance,
};
pub use continuation::{ContinuationState, ContinuationStateError};
pub use conversation::{
    CanonicalMessage, MessageValidationError, ReplayValidationError, validate_replay,
    validate_replay_strict, validate_replay_with_options,
};
pub use opaque::{ApiKind, CacheControl, CanonicalRole, OpaqueBlock, OpaqueBlockError};
