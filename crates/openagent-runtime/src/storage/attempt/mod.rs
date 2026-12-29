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
//! Failures before dispatch produce [`AttemptState::FailedPreDispatch`] with a
//! zero dispatch count and may be retried; confirmed failures from an executed
//! target produce [`AttemptState::Failed`] with `dispatch_count >= 1` and are
//! never retried automatically.
//!
//! [`AttemptRecord`] is the pure in-memory state machine. Persistence layers
//! (for example `db.rs`) map its fields onto their own durable row type; this
//! module deliberately does not read a clock or touch storage.

mod record;
mod types;

pub use record::AttemptRecord;
pub use types::{
    AttemptError, AttemptState, ReplaySupport, RetryClass, RetryInitiator, ServerIdempotency,
};

#[cfg(test)]
mod tests;
