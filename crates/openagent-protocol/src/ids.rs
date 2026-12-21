//! Strongly-typed domain identifiers to prevent mixing raw string IDs.

use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! define_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Creates a new typed identifier from a string value.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// Returns the underlying string slice.
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Returns `true` when the identifier is empty.
            pub fn is_empty(&self) -> bool {
                self.0.is_empty()
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
    };
}

define_id!(
    /// Identifier for a conversation session.
    SessionId
);
define_id!(
    /// Identifier for an opened local workspace folder.
    WorkspaceId
);
define_id!(
    /// Identifier for a configured LLM provider connection.
    ProviderId
);
define_id!(
    /// Identifier for a chat message within a session.
    MessageId
);
define_id!(
    /// Identifier for a pending tool approval request.
    PermissionId
);
define_id!(
    /// Identifier for an individual tool invocation record.
    ToolCallId
);
define_id!(
    /// Identifier for a saved session checkpoint snapshot.
    CheckpointId
);
define_id!(
    /// Identifier for a parallel subagent execution.
    SubagentId
);
define_id!(
    /// Identifier for a saved automation or quick task.
    AutomationId
);
define_id!(
    /// Identifier for a lifecycle hook rule.
    HookId
);
