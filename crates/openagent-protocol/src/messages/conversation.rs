//! Canonical messages and replay validation checks.

use super::blocks::{BlockValidationError, ContentBlock};
use super::opaque::CanonicalRole;
use crate::ids::MessageId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// A canonical conversation message with ordered content blocks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanonicalMessage {
    /// Stable message identifier.
    pub id: MessageId,
    /// Author role.
    pub role: CanonicalRole,
    /// Ordered content blocks.
    pub blocks: Vec<ContentBlock>,
    /// Unknown message-level fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl CanonicalMessage {
    /// Creates a canonical message from its identifier, role, and blocks.
    pub fn new(id: impl Into<MessageId>, role: CanonicalRole, blocks: Vec<ContentBlock>) -> Self {
        Self {
            id: id.into(),
            role,
            blocks,
            extra: BTreeMap::new(),
        }
    }

    /// Validates required fields and opaque provider state on every block.
    pub fn validate(&self) -> Result<(), MessageValidationError> {
        if self.id.as_str().trim().is_empty() {
            return Err(MessageValidationError::EmptyMessageId);
        }
        for key in ["id", "role", "blocks"] {
            if self.extra.contains_key(key) {
                return Err(MessageValidationError::Block {
                    block_index: 0,
                    error: BlockValidationError::MetadataConflict {
                        field: "extra",
                        detail: format!("reserved message key `{key}` must not appear in extra"),
                    },
                });
            }
        }
        let mut tool_call_ids = BTreeSet::new();
        for (block_index, block) in self.blocks.iter().enumerate() {
            block
                .validate()
                .map_err(|error| MessageValidationError::Block { block_index, error })?;
            if let ContentBlock::ToolCall(call) = block {
                if !tool_call_ids.insert(call.id.as_str()) {
                    return Err(MessageValidationError::DuplicateToolCallId {
                        tool_call_id: call.id.as_str().to_owned(),
                    });
                }
            }
        }
        Ok(())
    }
}

/// Validation failure for a [`CanonicalMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageValidationError {
    /// The message identifier is empty.
    EmptyMessageId,
    /// A content block failed validation.
    Block {
        /// Index of the failing block in [`CanonicalMessage::blocks`].
        block_index: usize,
        /// Underlying block-local validation error.
        error: BlockValidationError,
    },
    /// Two tool call blocks in the message reuse an identifier.
    DuplicateToolCallId {
        /// Duplicated tool call identifier.
        tool_call_id: String,
    },
}

impl fmt::Display for MessageValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyMessageId => f.write_str("message id is empty"),
            Self::Block { block_index, error } => {
                write!(f, "message block {block_index} invalid: {error}")
            }
            Self::DuplicateToolCallId { tool_call_id } => {
                write!(f, "message reuses tool call id `{tool_call_id}`")
            }
        }
    }
}

impl std::error::Error for MessageValidationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Block { error, .. } = self {
            Some(error)
        } else {
            None
        }
    }
}

/// Replay validation failure for a canonical conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayValidationError {
    /// A message in the conversation failed local validation.
    Message {
        /// Index of the failing message in the conversation.
        message_index: usize,
        /// Underlying message validation error.
        error: MessageValidationError,
    },
    /// Two tool calls in the conversation reuse a tool call identifier.
    DuplicateToolCallId {
        /// Duplicated tool call identifier.
        tool_call_id: String,
    },
    /// A tool result references a tool call that has not appeared earlier.
    MissingToolCallForResult {
        /// Referenced tool call identifier.
        tool_call_id: String,
    },
    /// Two tool results answer the same tool call identifier.
    DuplicateToolResult {
        /// Duplicated tool call identifier.
        tool_call_id: String,
    },
    /// A tool result's optional `tool_name` disagrees with the originating tool call's name (Q8).
    ToolNameMismatch {
        /// Referenced tool call identifier.
        tool_call_id: String,
        /// Declared name from the originating [`ToolCallBlock::name`](super::blocks::ToolCallBlock::name).
        expected: String,
        /// Mismatched `tool_name` carried on the [`ToolResultBlock`](super::tool_result::ToolResultBlock).
        actual: String,
    },
    /// A tool call has no matching tool result (enforced by [`validate_replay_strict`]).
    OrphanedToolCall {
        /// Unanswered tool call identifier.
        tool_call_id: String,
    },
}

impl fmt::Display for ReplayValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Message {
                message_index,
                error,
            } => write!(f, "message {message_index} invalid: {error}"),
            Self::DuplicateToolCallId { tool_call_id } => {
                write!(f, "conversation reuses tool call id `{tool_call_id}`")
            }
            Self::MissingToolCallForResult { tool_call_id } => {
                write!(
                    f,
                    "tool result references unknown tool call `{tool_call_id}`"
                )
            }
            Self::DuplicateToolResult { tool_call_id } => {
                write!(
                    f,
                    "conversation contains duplicate tool result for `{tool_call_id}`"
                )
            }
            Self::ToolNameMismatch {
                tool_call_id,
                expected,
                actual,
            } => write!(
                f,
                "tool result `{tool_call_id}` has toolName `{actual}` but originating call used `{expected}`"
            ),
            Self::OrphanedToolCall { tool_call_id } => {
                write!(f, "tool call `{tool_call_id}` has no matching tool result")
            }
        }
    }
}

impl std::error::Error for ReplayValidationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Message { error, .. } = self {
            Some(error)
        } else {
            None
        }
    }
}

/// Validates canonical messages for replay to a provider.
///
/// Every message is checked for required block fields, opaque provider fields
/// (including `Anthropic` thinking signatures), unique tool call identifiers,
/// and tool result references that point at an earlier tool call. Missing
/// provider-required state is refused with a typed error instead of being
/// stripped or reconstructed.
pub fn validate_replay(messages: &[CanonicalMessage]) -> Result<(), ReplayValidationError> {
    validate_replay_with_options(messages, false)
}

/// Validates canonical messages for replay and additionally rejects orphaned tool calls (F-03).
pub fn validate_replay_strict(messages: &[CanonicalMessage]) -> Result<(), ReplayValidationError> {
    validate_replay_with_options(messages, true)
}

/// Validates canonical messages for replay with optional strict orphan-tool-call enforcement.
pub fn validate_replay_with_options(
    messages: &[CanonicalMessage],
    require_all_calls_answered: bool,
) -> Result<(), ReplayValidationError> {
    let mut seen_calls: BTreeMap<&str, &str> = BTreeMap::new();
    let mut seen_results: BTreeSet<&str> = BTreeSet::new();
    let mut call_order: Vec<&str> = Vec::new();
    for (message_index, message) in messages.iter().enumerate() {
        message
            .validate()
            .map_err(|error| ReplayValidationError::Message {
                message_index,
                error,
            })?;
        for block in &message.blocks {
            match block {
                ContentBlock::ToolCall(call) => {
                    if seen_calls
                        .insert(call.id.as_str(), call.name.as_str())
                        .is_some()
                    {
                        return Err(ReplayValidationError::DuplicateToolCallId {
                            tool_call_id: call.id.as_str().to_owned(),
                        });
                    }
                    call_order.push(call.id.as_str());
                }
                ContentBlock::ToolResult(result) => {
                    let Some(&expected_name) = seen_calls.get(result.tool_call_id.as_str()) else {
                        return Err(ReplayValidationError::MissingToolCallForResult {
                            tool_call_id: result.tool_call_id.as_str().to_owned(),
                        });
                    };
                    if let Some(actual_name) = result.tool_name.as_deref()
                        && actual_name != expected_name
                    {
                        return Err(ReplayValidationError::ToolNameMismatch {
                            tool_call_id: result.tool_call_id.as_str().to_owned(),
                            expected: expected_name.to_owned(),
                            actual: actual_name.to_owned(),
                        });
                    }
                    if !seen_results.insert(result.tool_call_id.as_str()) {
                        return Err(ReplayValidationError::DuplicateToolResult {
                            tool_call_id: result.tool_call_id.as_str().to_owned(),
                        });
                    }
                }
                ContentBlock::Text(_)
                | ContentBlock::Image(_)
                | ContentBlock::Reasoning(_)
                | ContentBlock::Refusal(_)
                | ContentBlock::Opaque(_) => {}
            }
        }
    }
    if require_all_calls_answered {
        for call_id in call_order {
            if !seen_results.contains(call_id) {
                return Err(ReplayValidationError::OrphanedToolCall {
                    tool_call_id: call_id.to_owned(),
                });
            }
        }
    }
    Ok(())
}
