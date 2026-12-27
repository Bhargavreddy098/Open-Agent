use serde::{Deserialize, Serialize};
use std::fmt;

/// Whether a target server or provider configuration declares stable
/// idempotency-key support.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ServerIdempotency {
    /// The target does not declare idempotency-key support.
    Unsupported,
    /// The target supports stable idempotency keys.
    Supported,
}

impl ServerIdempotency {
    /// Returns `true` when the target declares idempotency-key support.
    pub const fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }
}

/// Combined idempotency inputs for a post-dispatch retry decision.
///
/// This replaces a pair of boolean flags so call sites name the two required
/// conditions explicitly: the attempt must record a stable idempotency key and
/// the target must declare idempotency-key support.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReplaySupport {
    /// Neither a stable idempotency key nor target support is available.
    None,
    /// A stable idempotency key is recorded, but the target does not declare
    /// support for idempotency keys.
    KeyOnly,
    /// The target declares idempotency-key support, but the attempt did not
    /// record a stable idempotency key.
    ServerOnly,
    /// Both a stable idempotency key and target support are present.
    StableKeyAndServer,
}

impl ReplaySupport {
    /// Combines recorded key presence with target server support.
    pub const fn from_parts(
        stable_idempotency_key: bool,
        server_support: ServerIdempotency,
    ) -> Self {
        match (stable_idempotency_key, server_support) {
            (true, ServerIdempotency::Supported) => Self::StableKeyAndServer,
            (true, ServerIdempotency::Unsupported) => Self::KeyOnly,
            (false, ServerIdempotency::Supported) => Self::ServerOnly,
            (false, ServerIdempotency::Unsupported) => Self::None,
        }
    }

    /// Returns `true` only when both a stable key and server support exist.
    pub const fn is_stable_key_and_server(self) -> bool {
        matches!(self, Self::StableKeyAndServer)
    }
}

/// Who requested a retry of an existing attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RetryInitiator {
    /// Runtime-initiated retry with no explicit user action.
    Automatic,
    /// Explicit user-initiated retry, such as the UI retry button after an
    /// outcome-unknown attempt.
    UserInitiated,
}

/// How safe it is to repeat a tool, MCP, or provider call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RetryClass {
    /// Repeating the call has no additional side effects.
    Safe,
    /// Repeating is safe only with a stable idempotency key understood by the
    /// target server or provider configuration.
    Idempotent,
    /// Repeating the call can duplicate a side effect and is never retried
    /// automatically after dispatch.
    NonIdempotent,
    /// The side-effect semantics are unknown; treat like non-idempotent.
    Unknown,
}

impl RetryClass {
    /// Returns the stable lowercase label used in diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Idempotent => "idempotent",
            Self::NonIdempotent => "nonIdempotent",
            Self::Unknown => "unknown",
        }
    }

    /// Returns `true` when the call may be dispatched again after it already
    /// reached the target.
    ///
    /// `support` records whether the attempt saved a non-empty stable
    /// idempotency key and whether the target server or provider configuration
    /// declares stable idempotency-key support. Both are required for
    /// [`Self::Idempotent`]. [`Self::Safe`] may always retry after dispatch;
    /// [`Self::NonIdempotent`] and [`Self::Unknown`] never may.
    pub const fn may_retry_after_dispatch(self, support: ReplaySupport) -> bool {
        match self {
            Self::Safe => true,
            Self::Idempotent => support.is_stable_key_and_server(),
            Self::NonIdempotent | Self::Unknown => false,
        }
    }
}

impl fmt::Display for RetryClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Lifecycle state of one attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AttemptState {
    /// Attempt is prepared but nothing has been sent to the target yet.
    Prepared,
    /// Dispatch was recorded before execution; bytes may have reached the
    /// target.
    Dispatched,
    /// Target confirmed completion.
    Confirmed,
    /// Transport or protocol failure after dispatch; the target may have
    /// executed the call.
    OutcomeUnknown,
    /// Failure before dispatch; nothing reached the target.
    Failed,
}

impl AttemptState {
    /// Returns the stable lowercase label used in diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::Dispatched => "dispatched",
            Self::Confirmed => "confirmed",
            Self::OutcomeUnknown => "outcomeUnknown",
            Self::Failed => "failed",
        }
    }

    /// Returns `true` when `self` may transition to `next`.
    ///
    /// [`AttemptState::Prepared`] moves to [`AttemptState::Dispatched`] or
    /// [`AttemptState::Failed`]. [`AttemptState::Dispatched`] moves to
    /// [`AttemptState::Confirmed`] or [`AttemptState::OutcomeUnknown`]; a
    /// post-dispatch failure is never recorded as a plain `Failed` state.
    /// [`AttemptState::Failed`] and [`AttemptState::OutcomeUnknown`] return to
    /// [`AttemptState::Prepared`] only through an explicit permitted retry.
    /// [`AttemptState::Confirmed`] is terminal.
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Prepared, Self::Dispatched | Self::Failed)
                | (Self::Dispatched, Self::Confirmed | Self::OutcomeUnknown)
                | (Self::Failed | Self::OutcomeUnknown, Self::Prepared)
        )
    }
}

impl fmt::Display for AttemptState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Errors from attempt state transitions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttemptError {
    /// The requested state transition is not allowed from the current state.
    InvalidTransition {
        /// Current attempt state.
        from: AttemptState,
        /// Requested state.
        to: AttemptState,
    },
    /// Automatic retry is not permitted for the attempt's state and class.
    RetryNotPermitted {
        /// Attempt class.
        class: RetryClass,
        /// Current attempt state.
        state: AttemptState,
    },
    /// The dispatch counter would overflow.
    DispatchCountOverflow,
}

impl fmt::Display for AttemptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTransition { from, to } => {
                write!(f, "invalid attempt transition from {from} to {to}")
            }
            Self::RetryNotPermitted { class, state } => {
                write!(
                    f,
                    "automatic retry is not permitted for {class} attempt in state {state}"
                )
            }
            Self::DispatchCountOverflow => f.write_str("attempt dispatch count overflowed"),
        }
    }
}

impl std::error::Error for AttemptError {}
