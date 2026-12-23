//! Retry classification and attempt records for tools, MCP calls, and
//! providers (refactor-plan Phase 3).
//!
//! Automatic retries are opt-in by classification. Before any bytes reach a
//! target, an attempt transitions from [`AttemptState::Prepared`] to
//! [`AttemptState::Dispatched`] via [`AttemptRecord::mark_dispatched`]. A
//! failure after dispatch is recorded as [`AttemptState::OutcomeUnknown`] and
//! is only retryable for [`RetryClass::Safe`], or for
//! [`RetryClass::Idempotent`] when a stable idempotency key is recorded and the
//! server or configuration supports idempotency keys. Non-idempotent and
//! unknown calls that reached the target are never replayed automatically.
//! Failures before dispatch produce [`AttemptState::Failed`] with a zero
//! dispatch count and may be retried.
//!
//! [`AttemptRecord`] is the pure in-memory state machine. Persistence layers
//! (for example `db.rs`) map its fields onto their own durable row type; this
//! module deliberately does not read a clock or touch storage.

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

/// Pure in-memory record of one tool, MCP, or provider attempt.
///
/// The record advances through [`AttemptState`] transitions using
/// caller-supplied timestamps. [`Self::mark_dispatched`] must be called and
/// committed before any bytes are sent to the target; every call increments
/// [`Self::dispatch_count`]. A caller that persists attempts maps these fields
/// onto its own durable row type without changing this state machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttemptRecord {
    /// Unique identifier of this attempt.
    pub attempt_id: String,
    /// Identifier of the run that owns this attempt.
    pub run_id: String,
    /// Tool-call identifier when the attempt executes a tool or MCP call.
    pub tool_call_id: Option<String>,
    /// Target tool, MCP method, or provider request identifier.
    pub target: String,
    /// Retry classification for the attempted call.
    pub retry_class: RetryClass,
    /// Current lifecycle state.
    pub state: AttemptState,
    /// Number of times dispatch has been recorded for this attempt.
    pub dispatch_count: u64,
    /// Stable idempotency key sent to the target, when one is available.
    pub idempotency_key: Option<String>,
    /// Caller-supplied timestamp when the attempt was prepared.
    pub created_at: i64,
    /// Caller-supplied timestamp of the most recent transition.
    pub updated_at: i64,
}

impl AttemptRecord {
    /// Constructs a new attempt in [`AttemptState::Prepared`] with a zero
    /// dispatch count and the supplied caller timestamp.
    pub fn prepare(
        attempt_id: impl Into<String>,
        run_id: impl Into<String>,
        tool_call_id: Option<String>,
        target: impl Into<String>,
        retry_class: RetryClass,
        idempotency_key: Option<String>,
        now: i64,
    ) -> Self {
        Self {
            attempt_id: attempt_id.into(),
            run_id: run_id.into(),
            tool_call_id,
            target: target.into(),
            retry_class,
            state: AttemptState::Prepared,
            dispatch_count: 0,
            idempotency_key,
            created_at: now,
            updated_at: now,
        }
    }

    /// Returns `true` when a non-empty stable idempotency key is recorded.
    pub fn has_stable_idempotency_key(&self) -> bool {
        self.idempotency_key
            .as_deref()
            .is_some_and(|key| !key.trim().is_empty())
    }

    /// Returns the recorded idempotency key when one is present and non-empty.
    pub fn stable_idempotency_key(&self) -> Option<&str> {
        self.idempotency_key
            .as_deref()
            .filter(|key| !key.trim().is_empty())
    }

    /// Combines this attempt's recorded key presence with target support.
    pub fn replay_support(&self, server_support: ServerIdempotency) -> ReplaySupport {
        ReplaySupport::from_parts(self.has_stable_idempotency_key(), server_support)
    }

    /// Records [`AttemptState::Dispatched`] before bytes reach the target and
    /// increments the dispatch count.
    ///
    /// # Errors
    ///
    /// Returns [`AttemptError::InvalidTransition`] from any state other than
    /// [`AttemptState::Prepared`], or [`AttemptError::DispatchCountOverflow`]
    /// when the dispatch counter cannot be incremented.
    pub fn mark_dispatched(&mut self, now: i64) -> Result<(), AttemptError> {
        self.validate_transition(AttemptState::Dispatched)?;
        let next_count = self
            .dispatch_count
            .checked_add(1)
            .ok_or(AttemptError::DispatchCountOverflow)?;
        self.dispatch_count = next_count;
        self.state = AttemptState::Dispatched;
        self.updated_at = now;
        Ok(())
    }

    /// Records that the target confirmed completion.
    ///
    /// # Errors
    ///
    /// Returns [`AttemptError::InvalidTransition`] unless the attempt is in
    /// [`AttemptState::Dispatched`].
    pub fn confirm(&mut self, now: i64) -> Result<(), AttemptError> {
        self.validate_transition(AttemptState::Confirmed)?;
        self.state = AttemptState::Confirmed;
        self.updated_at = now;
        Ok(())
    }

    /// Records a failure before any bytes reached the target.
    ///
    /// Only valid from [`AttemptState::Prepared`] with a zero dispatch count.
    /// A post-dispatch failure must use [`Self::mark_outcome_unknown`].
    ///
    /// # Errors
    ///
    /// Returns [`AttemptError::InvalidTransition`] when not prepared or when
    /// the dispatch count is non-zero.
    pub fn mark_failed(&mut self, now: i64) -> Result<(), AttemptError> {
        self.validate_transition(AttemptState::Failed)?;
        if self.dispatch_count != 0 {
            return Err(AttemptError::InvalidTransition {
                from: self.state,
                to: AttemptState::Failed,
            });
        }
        self.state = AttemptState::Failed;
        self.updated_at = now;
        Ok(())
    }

    /// Records that dispatch happened but the outcome is unknown.
    ///
    /// Only valid from [`AttemptState::Dispatched`]; post-dispatch failures are
    /// never recorded as [`AttemptState::Failed`].
    ///
    /// # Errors
    ///
    /// Returns [`AttemptError::InvalidTransition`] unless the attempt is in
    /// [`AttemptState::Dispatched`].
    pub fn mark_outcome_unknown(&mut self, now: i64) -> Result<(), AttemptError> {
        self.validate_transition(AttemptState::OutcomeUnknown)?;
        self.state = AttemptState::OutcomeUnknown;
        self.updated_at = now;
        Ok(())
    }

    /// Returns an attempt to [`AttemptState::Prepared`] for another dispatch.
    ///
    /// An [`AttemptState::Failed`] attempt (pre-dispatch failure with a zero
    /// dispatch count) may always begin a retry. An
    /// [`AttemptState::OutcomeUnknown`] attempt may only begin a retry when
    /// this is an explicit [`RetryInitiator::UserInitiated`] request and
    /// [`RetryClass::may_retry_after_dispatch`] holds for the recorded
    /// idempotency key and target support.
    ///
    /// # Errors
    ///
    /// Returns [`AttemptError::InvalidTransition`] from states that never
    /// retry, or [`AttemptError::RetryNotPermitted`] when a post-dispatch
    /// retry is not authorized for the attempt's class, key, or initiator.
    pub fn begin_retry(
        &mut self,
        now: i64,
        initiator: RetryInitiator,
        server_support: ServerIdempotency,
    ) -> Result<(), AttemptError> {
        match self.state {
            AttemptState::Failed => {
                self.state = AttemptState::Prepared;
                self.updated_at = now;
                Ok(())
            }
            AttemptState::OutcomeUnknown => {
                let explicit_user_request = initiator == RetryInitiator::UserInitiated;
                let class_permits = self
                    .retry_class
                    .may_retry_after_dispatch(self.replay_support(server_support));
                if explicit_user_request && class_permits {
                    self.state = AttemptState::Prepared;
                    self.updated_at = now;
                    Ok(())
                } else {
                    Err(AttemptError::RetryNotPermitted {
                        class: self.retry_class,
                        state: self.state,
                    })
                }
            }
            AttemptState::Prepared | AttemptState::Dispatched | AttemptState::Confirmed => {
                Err(AttemptError::InvalidTransition {
                    from: self.state,
                    to: AttemptState::Prepared,
                })
            }
        }
    }

    /// Returns `true` when the attempt may be retried automatically without an
    /// explicit user-initiated retry request.
    ///
    /// Automatic retry is only permitted for attempts that never reached the
    /// target: [`AttemptState::Prepared`] and a pre-dispatch
    /// [`AttemptState::Failed`] with a zero dispatch count. In-flight,
    /// outcome-unknown, and confirmed attempts are never replayed
    /// automatically; post-dispatch retry requires [`Self::begin_retry`] with
    /// [`RetryInitiator::UserInitiated`] and the class/idempotency rule.
    pub const fn allows_automatic_retry(&self) -> bool {
        match self.state {
            AttemptState::Prepared => true,
            AttemptState::Failed => self.dispatch_count == 0,
            AttemptState::Dispatched | AttemptState::OutcomeUnknown | AttemptState::Confirmed => {
                false
            }
        }
    }

    fn validate_transition(&self, to: AttemptState) -> Result<(), AttemptError> {
        if self.state.can_transition_to(to) {
            Ok(())
        } else {
            Err(AttemptError::InvalidTransition {
                from: self.state,
                to,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepared(class: RetryClass, key: Option<&str>) -> AttemptRecord {
        AttemptRecord::prepare(
            "attempt-1",
            "run-1",
            Some("tool-call-1".to_owned()),
            "bash",
            class,
            key.map(str::to_owned),
            100,
        )
    }

    fn dispatched(class: RetryClass, key: Option<&str>) -> Result<AttemptRecord, String> {
        let mut attempt = prepared(class, key);
        attempt
            .mark_dispatched(101)
            .map_err(|error| format!("mark_dispatched failed: {error}"))?;
        Ok(attempt)
    }

    fn outcome_unknown(class: RetryClass, key: Option<&str>) -> Result<AttemptRecord, String> {
        let mut attempt = dispatched(class, key)?;
        attempt
            .mark_outcome_unknown(102)
            .map_err(|error| format!("mark_outcome_unknown failed: {error}"))?;
        Ok(attempt)
    }

    #[test]
    fn dispatch_is_counted_before_any_outcome() -> Result<(), String> {
        let mut attempt = prepared(RetryClass::NonIdempotent, None);
        assert_eq!(attempt.state, AttemptState::Prepared);
        assert_eq!(attempt.dispatch_count, 0);
        attempt
            .mark_dispatched(101)
            .map_err(|error| format!("mark_dispatched failed: {error}"))?;
        assert_eq!(attempt.state, AttemptState::Dispatched);
        assert_eq!(attempt.dispatch_count, 1);
        assert_eq!(attempt.created_at, 100);
        assert_eq!(attempt.updated_at, 101);
        attempt
            .confirm(102)
            .map_err(|error| format!("confirm failed: {error}"))?;
        assert_eq!(attempt.dispatch_count, 1);
        assert_eq!(attempt.updated_at, 102);
        Ok(())
    }

    #[test]
    fn non_idempotent_and_unknown_never_retry_after_dispatch() -> Result<(), String> {
        for class in [RetryClass::NonIdempotent, RetryClass::Unknown] {
            for support in [
                ReplaySupport::None,
                ReplaySupport::KeyOnly,
                ReplaySupport::ServerOnly,
                ReplaySupport::StableKeyAndServer,
            ] {
                assert!(!class.may_retry_after_dispatch(support));
            }

            let mut attempt = outcome_unknown(class, Some("stable-key"))?;
            assert!(!attempt.allows_automatic_retry());
            let rejected = attempt.begin_retry(
                103,
                RetryInitiator::UserInitiated,
                ServerIdempotency::Supported,
            );
            assert_eq!(
                rejected,
                Err(AttemptError::RetryNotPermitted {
                    class,
                    state: AttemptState::OutcomeUnknown,
                })
            );
            assert_eq!(attempt.state, AttemptState::OutcomeUnknown);
            assert_eq!(attempt.dispatch_count, 1);
        }
        Ok(())
    }

    #[test]
    fn idempotent_retries_only_with_stable_key_and_server_support() -> Result<(), String> {
        let cases = [
            (None, ServerIdempotency::Unsupported, false),
            (None, ServerIdempotency::Supported, false),
            (Some(""), ServerIdempotency::Supported, false),
            (Some("   "), ServerIdempotency::Supported, false),
            (Some("stable-key"), ServerIdempotency::Unsupported, false),
            (Some("stable-key"), ServerIdempotency::Supported, true),
        ];
        for (key, server, expected) in cases {
            let support = ReplaySupport::from_parts(
                key.is_some_and(|value| !value.trim().is_empty()),
                server,
            );
            assert_eq!(
                RetryClass::Idempotent.may_retry_after_dispatch(support),
                expected
            );

            let mut attempt = outcome_unknown(RetryClass::Idempotent, key)?;
            let result = attempt.begin_retry(103, RetryInitiator::UserInitiated, server);
            if expected {
                assert_eq!(result, Ok(()));
                assert_eq!(attempt.state, AttemptState::Prepared);
                assert_eq!(attempt.updated_at, 103);
            } else {
                assert_eq!(
                    result,
                    Err(AttemptError::RetryNotPermitted {
                        class: RetryClass::Idempotent,
                        state: AttemptState::OutcomeUnknown,
                    })
                );
                assert_eq!(attempt.state, AttemptState::OutcomeUnknown);
            }
        }
        Ok(())
    }

    #[test]
    fn safe_may_retry_after_dispatch_only_on_explicit_user_request() -> Result<(), String> {
        assert!(RetryClass::Safe.may_retry_after_dispatch(ReplaySupport::None));
        assert!(RetryClass::Safe.may_retry_after_dispatch(ReplaySupport::KeyOnly));

        let mut automatic = outcome_unknown(RetryClass::Safe, None)?;
        assert!(!automatic.allows_automatic_retry());
        assert_eq!(
            automatic.begin_retry(
                103,
                RetryInitiator::Automatic,
                ServerIdempotency::Unsupported
            ),
            Err(AttemptError::RetryNotPermitted {
                class: RetryClass::Safe,
                state: AttemptState::OutcomeUnknown,
            })
        );
        assert_eq!(automatic.state, AttemptState::OutcomeUnknown);

        automatic
            .begin_retry(
                103,
                RetryInitiator::UserInitiated,
                ServerIdempotency::Unsupported,
            )
            .map_err(|error| format!("safe retry failed: {error}"))?;
        assert_eq!(automatic.state, AttemptState::Prepared);
        assert_eq!(automatic.dispatch_count, 1);
        automatic
            .mark_dispatched(104)
            .map_err(|error| format!("second dispatch failed: {error}"))?;
        assert_eq!(automatic.dispatch_count, 2);
        Ok(())
    }

    #[test]
    fn failure_before_dispatch_has_zero_count_and_may_retry() -> Result<(), String> {
        let mut attempt = prepared(RetryClass::NonIdempotent, None);
        attempt
            .mark_failed(101)
            .map_err(|error| format!("mark_failed failed: {error}"))?;
        assert_eq!(attempt.state, AttemptState::Failed);
        assert_eq!(attempt.dispatch_count, 0);
        assert_eq!(attempt.updated_at, 101);
        assert!(attempt.allows_automatic_retry());

        attempt
            .begin_retry(
                102,
                RetryInitiator::Automatic,
                ServerIdempotency::Unsupported,
            )
            .map_err(|error| format!("pre-dispatch retry failed: {error}"))?;
        assert_eq!(attempt.state, AttemptState::Prepared);
        assert_eq!(attempt.dispatch_count, 0);
        assert_eq!(attempt.updated_at, 102);
        Ok(())
    }

    #[test]
    fn invalid_transitions_are_rejected() -> Result<(), String> {
        let mut attempt = prepared(RetryClass::Safe, None);
        assert_eq!(
            attempt.confirm(101),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Prepared,
                to: AttemptState::Confirmed,
            })
        );
        assert_eq!(
            attempt.mark_outcome_unknown(101),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Prepared,
                to: AttemptState::OutcomeUnknown,
            })
        );
        assert_eq!(
            attempt.begin_retry(
                101,
                RetryInitiator::Automatic,
                ServerIdempotency::Unsupported
            ),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Prepared,
                to: AttemptState::Prepared,
            })
        );

        let mut dispatched_attempt = dispatched(RetryClass::Safe, None)?;
        assert_eq!(
            dispatched_attempt.mark_dispatched(102),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Dispatched,
                to: AttemptState::Dispatched,
            })
        );
        assert_eq!(
            dispatched_attempt.mark_failed(102),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Dispatched,
                to: AttemptState::Failed,
            })
        );
        assert_eq!(
            dispatched_attempt.begin_retry(
                102,
                RetryInitiator::UserInitiated,
                ServerIdempotency::Supported
            ),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Dispatched,
                to: AttemptState::Prepared,
            })
        );

        let mut confirmed = dispatched(RetryClass::Safe, None)?;
        confirmed
            .confirm(102)
            .map_err(|error| format!("confirm failed: {error}"))?;
        assert_eq!(
            confirmed.mark_dispatched(103),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Confirmed,
                to: AttemptState::Dispatched,
            })
        );
        assert_eq!(
            confirmed.mark_outcome_unknown(103),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Confirmed,
                to: AttemptState::OutcomeUnknown,
            })
        );
        assert_eq!(
            confirmed.begin_retry(
                103,
                RetryInitiator::UserInitiated,
                ServerIdempotency::Supported
            ),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Confirmed,
                to: AttemptState::Prepared,
            })
        );
        assert!(!confirmed.allows_automatic_retry());

        let mut failed = prepared(RetryClass::Safe, None);
        failed
            .mark_failed(101)
            .map_err(|error| format!("mark_failed failed: {error}"))?;
        assert_eq!(
            failed.mark_dispatched(102),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::Failed,
                to: AttemptState::Dispatched,
            })
        );
        Ok(())
    }

    #[test]
    fn dispatch_count_overflow_is_reported_without_transitioning() -> Result<(), String> {
        let mut attempt = prepared(RetryClass::Safe, None);
        attempt.dispatch_count = u64::MAX;
        assert_eq!(
            attempt.mark_dispatched(101),
            Err(AttemptError::DispatchCountOverflow)
        );
        assert_eq!(attempt.state, AttemptState::Prepared);
        assert_eq!(attempt.dispatch_count, u64::MAX);
        assert_eq!(attempt.updated_at, 100);

        attempt.dispatch_count = 0;
        attempt
            .mark_dispatched(101)
            .map_err(|error| format!("dispatch after reset failed: {error}"))?;
        assert_eq!(attempt.state, AttemptState::Dispatched);
        assert_eq!(attempt.dispatch_count, 1);
        Ok(())
    }

    #[test]
    fn outcome_unknown_is_preserved_and_never_becomes_failed() -> Result<(), String> {
        let mut attempt = outcome_unknown(RetryClass::Safe, Some("stable-key"))?;
        assert_eq!(attempt.state, AttemptState::OutcomeUnknown);
        assert_eq!(
            attempt.mark_failed(103),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::OutcomeUnknown,
                to: AttemptState::Failed,
            })
        );
        assert_eq!(attempt.state, AttemptState::OutcomeUnknown);
        assert_eq!(
            attempt.confirm(103),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::OutcomeUnknown,
                to: AttemptState::Confirmed,
            })
        );
        assert_eq!(
            attempt.mark_outcome_unknown(103),
            Err(AttemptError::InvalidTransition {
                from: AttemptState::OutcomeUnknown,
                to: AttemptState::OutcomeUnknown,
            })
        );
        assert_eq!(attempt.dispatch_count, 1);
        Ok(())
    }

    #[test]
    fn idempotency_key_presence_is_recorded_and_reported() -> Result<(), String> {
        let with_key = prepared(RetryClass::Idempotent, Some("  key-123  "));
        assert_eq!(with_key.idempotency_key.as_deref(), Some("  key-123  "));
        assert!(with_key.has_stable_idempotency_key());
        assert_eq!(with_key.stable_idempotency_key(), Some("  key-123  "));
        assert_eq!(
            with_key.replay_support(ServerIdempotency::Supported),
            ReplaySupport::StableKeyAndServer
        );
        assert_eq!(
            with_key.replay_support(ServerIdempotency::Unsupported),
            ReplaySupport::KeyOnly
        );

        let without_key = prepared(RetryClass::Idempotent, None);
        assert_eq!(without_key.idempotency_key, None);
        assert!(!without_key.has_stable_idempotency_key());
        assert_eq!(without_key.stable_idempotency_key(), None);
        assert_eq!(
            without_key.replay_support(ServerIdempotency::Supported),
            ReplaySupport::ServerOnly
        );
        assert_eq!(
            without_key.replay_support(ServerIdempotency::Unsupported),
            ReplaySupport::None
        );

        let blank_key = prepared(RetryClass::Idempotent, Some("   "));
        assert_eq!(blank_key.idempotency_key.as_deref(), Some("   "));
        assert!(!blank_key.has_stable_idempotency_key());
        assert_eq!(blank_key.stable_idempotency_key(), None);
        assert_eq!(
            blank_key.replay_support(ServerIdempotency::Supported),
            ReplaySupport::ServerOnly
        );

        let mut persisted = outcome_unknown(RetryClass::Idempotent, Some("stable-key"))?;
        assert_eq!(persisted.stable_idempotency_key(), Some("stable-key"));
        persisted
            .begin_retry(
                103,
                RetryInitiator::UserInitiated,
                ServerIdempotency::Supported,
            )
            .map_err(|error| format!("idempotent retry failed: {error}"))?;
        assert_eq!(persisted.stable_idempotency_key(), Some("stable-key"));
        Ok(())
    }
}
