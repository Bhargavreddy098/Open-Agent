use super::types::{
    AttemptError, AttemptState, ReplaySupport, RetryClass, RetryInitiator, ServerIdempotency,
};
use serde::{Deserialize, Serialize};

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

    /// Records a proven failure before any bytes reached the target.
    ///
    /// Only valid from [`AttemptState::Prepared`] with a zero dispatch count.
    /// A post-dispatch failure must use [`Self::mark_failed`] (when confirmed)
    /// or [`Self::mark_outcome_unknown`] (when ambiguous).
    ///
    /// # Errors
    ///
    /// Returns [`AttemptError::InvalidTransition`] when not prepared or when
    /// the dispatch count is non-zero.
    pub fn mark_failed_pre_dispatch(&mut self, now: i64) -> Result<(), AttemptError> {
        self.validate_transition(AttemptState::FailedPreDispatch)?;
        if self.dispatch_count != 0 {
            return Err(AttemptError::InvalidTransition {
                from: self.state,
                to: AttemptState::FailedPreDispatch,
            });
        }
        self.state = AttemptState::FailedPreDispatch;
        self.updated_at = now;
        Ok(())
    }

    /// Records a confirmed failure from an executed target.
    ///
    /// Only valid from [`AttemptState::Dispatched`] with `dispatch_count >= 1`.
    /// Failures before dispatch must use [`Self::mark_failed_pre_dispatch`].
    ///
    /// # Errors
    ///
    /// Returns [`AttemptError::InvalidTransition`] when not dispatched or when
    /// `dispatch_count == 0`.
    pub fn mark_failed(&mut self, now: i64) -> Result<(), AttemptError> {
        self.validate_transition(AttemptState::Failed)?;
        if self.dispatch_count == 0 {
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
    /// Only valid from [`AttemptState::Dispatched`].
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
    /// An [`AttemptState::FailedPreDispatch`] attempt (with a zero dispatch
    /// count) may always begin a retry. An [`AttemptState::OutcomeUnknown`]
    /// attempt may only begin a retry when this is an explicit
    /// [`RetryInitiator::UserInitiated`] request and
    /// [`RetryClass::may_retry_after_dispatch`] holds for the recorded
    /// idempotency key and target support. Post-dispatch
    /// [`AttemptState::Failed`] and [`AttemptState::Confirmed`] attempts are
    /// terminal.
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
            AttemptState::FailedPreDispatch if self.dispatch_count == 0 => {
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
            AttemptState::FailedPreDispatch
            | AttemptState::Failed
            | AttemptState::Prepared
            | AttemptState::Dispatched
            | AttemptState::Confirmed => Err(AttemptError::InvalidTransition {
                from: self.state,
                to: AttemptState::Prepared,
            }),
        }
    }

    /// Returns `true` when the attempt may be retried automatically without an
    /// explicit user-initiated retry request.
    ///
    /// Automatic retry is only permitted for attempts that never reached the
    /// target: [`AttemptState::Prepared`] and
    /// [`AttemptState::FailedPreDispatch`] with a zero dispatch count.
    /// In-flight, outcome-unknown, confirmed, and post-dispatch failed attempts
    /// are never replayed automatically.
    pub const fn allows_automatic_retry(&self) -> bool {
        match self.state {
            AttemptState::Prepared | AttemptState::FailedPreDispatch => self.dispatch_count == 0,
            AttemptState::Dispatched
            | AttemptState::OutcomeUnknown
            | AttemptState::Confirmed
            | AttemptState::Failed => false,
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
