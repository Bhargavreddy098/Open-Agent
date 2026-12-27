use openagent_protocol::policy::ContentOrigin;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// A provider-agnostic tool schema passed through request compilation verbatim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSchema {
    /// Tool name exposed to the model.
    pub name: String,
    /// Human-readable tool description.
    pub description: String,
    /// JSON Schema describing the tool arguments object.
    pub parameters: Value,
}

impl ToolSchema {
    /// Creates a tool schema from its parts.
    pub fn new(name: impl Into<String>, description: impl Into<String>, parameters: Value) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters,
        }
    }
}

/// Origin of one transcript message, supplied by the harness.
///
/// Origin labels are never read from the editable transcript: the model could
/// forge them. The caller supplies them from trusted runtime state, aligned by
/// the original index into the transcript's `messages` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageOrigin {
    /// Index of the message in the original transcript `messages` array.
    pub message_index: usize,
    /// Trusted provenance label for that message's content.
    pub origin: ContentOrigin,
}

impl MessageOrigin {
    /// Creates an origin tag for the transcript message at `message_index`.
    pub const fn new(message_index: usize, origin: ContentOrigin) -> Self {
        Self {
            message_index,
            origin,
        }
    }
}

/// Typed errors returned by request compilation, caching, and compaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HarnessError {
    /// The transcript is not a valid format v2 envelope (for example a legacy
    /// v1 bare message array, a missing field, or an unknown message role).
    InvalidTranscript(String),
    /// Provider message compilation failed after transcript sanitation.
    CompilationFailed(String),
    /// A post-compaction transcript failed the conversation-only guard.
    CompactionRejected(String),
    /// A [`ContextCache`](super::ContextCache) capacity of zero was requested.
    InvalidCacheCapacity(usize),
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTranscript(reason) => write!(f, "invalid transcript: {reason}"),
            Self::CompilationFailed(reason) => write!(f, "request compilation failed: {reason}"),
            Self::CompactionRejected(reason) => write!(f, "compaction rejected: {reason}"),
            Self::InvalidCacheCapacity(capacity) => {
                write!(f, "invalid context cache capacity: {capacity}")
            }
        }
    }
}

impl std::error::Error for HarnessError {}

/// A fully compiled provider request plus the metadata that produced it.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledRequest {
    /// Final message list: trusted bundle system messages followed by the
    /// sanitized, origin-labeled conversation messages.
    pub messages: Vec<Value>,
    /// Tool schemas passed through verbatim.
    pub tool_schemas: Vec<ToolSchema>,
    /// Identifier of the instruction bundle that supplied system messages.
    pub bundle_id: String,
    /// Version of the instruction bundle.
    pub bundle_version: u32,
    /// Content hash of the instruction bundle.
    pub bundle_content_hash: String,
    /// Effective transcript revision used for this request.
    pub transcript_revision: u64,
    /// Harness notices produced while compiling, such as stripped transcript
    /// system/developer messages.
    pub notices: Vec<String>,
}
