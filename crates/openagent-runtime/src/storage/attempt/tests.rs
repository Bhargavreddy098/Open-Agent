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
        let support =
            ReplaySupport::from_parts(key.is_some_and(|value| !value.trim().is_empty()), server);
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
        .mark_failed_pre_dispatch(101)
        .map_err(|error| format!("mark_failed_pre_dispatch failed: {error}"))?;
    assert_eq!(attempt.state, AttemptState::FailedPreDispatch);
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
fn post_dispatch_failure_requires_dispatched_and_never_auto_retries() -> Result<(), String> {
    let mut pre = prepared(RetryClass::Safe, None);
    assert_eq!(
        pre.mark_failed(101),
        Err(AttemptError::InvalidTransition {
            from: AttemptState::Prepared,
            to: AttemptState::Failed,
        })
    );

    let mut attempt = dispatched(RetryClass::Safe, None)?;
    attempt
        .mark_failed(102)
        .map_err(|error| format!("mark_failed failed: {error}"))?;
    assert_eq!(attempt.state, AttemptState::Failed);
    assert_eq!(attempt.dispatch_count, 1);
    assert!(!attempt.allows_automatic_retry());
    assert_eq!(
        attempt.begin_retry(
            103,
            RetryInitiator::UserInitiated,
            ServerIdempotency::Supported
        ),
        Err(AttemptError::InvalidTransition {
            from: AttemptState::Failed,
            to: AttemptState::Prepared,
        })
    );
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
        dispatched_attempt.mark_failed_pre_dispatch(102),
        Err(AttemptError::InvalidTransition {
            from: AttemptState::Dispatched,
            to: AttemptState::FailedPreDispatch,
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
        .mark_failed_pre_dispatch(101)
        .map_err(|error| format!("mark_failed_pre_dispatch failed: {error}"))?;
    assert_eq!(
        failed.mark_dispatched(102),
        Err(AttemptError::InvalidTransition {
            from: AttemptState::FailedPreDispatch,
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
    assert_eq!(
        attempt.mark_failed_pre_dispatch(103),
        Err(AttemptError::InvalidTransition {
            from: AttemptState::OutcomeUnknown,
            to: AttemptState::FailedPreDispatch,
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
