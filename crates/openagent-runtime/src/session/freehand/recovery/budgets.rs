//! Run-level recovery counters and RAII token-budget reservations (`P6`, `G5`).

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Default run-wide outbound send cap shared by the main agent and subagents (`G5`).
pub const DEFAULT_MAX_TOTAL_SENDS: u32 = 48;
/// Default run-wide emergency compaction cap.
pub const DEFAULT_MAX_COMPACTIONS: u32 = 3;
/// Default run-wide schema-strip recovery cap.
pub const DEFAULT_MAX_SCHEMA_RECOVERIES: u32 = 4;
/// Default run-wide cross-target fallback cap (spec §6/§19).
pub const DEFAULT_MAX_FALLBACKS: u32 = 6;
/// Default cumulative backoff wait cap per logical request (spec §6).
pub const DEFAULT_MAX_TOTAL_WAIT: Duration = Duration::from_secs(120);

/// Typed error returned when a [`RunRecoveryBudget`] counter hits its ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum RunBudgetError {
    /// Shared outbound send limit reached.
    TotalSendsExhausted {
        /// Sends already consumed.
        used: u32,
        /// Configured send ceiling.
        max: u32,
    },
    /// Compaction recovery limit reached.
    CompactionsExhausted {
        /// Compactions already consumed.
        used: u32,
        /// Configured compaction ceiling.
        max: u32,
    },
    /// Schema-strip recovery limit reached.
    SchemaRecoveriesExhausted {
        /// Schema recoveries already consumed.
        used: u32,
        /// Configured schema recovery ceiling.
        max: u32,
    },
    /// Cross-target fallback limit reached.
    FallbacksExhausted {
        /// Fallbacks already consumed.
        used: u32,
        /// Configured fallback ceiling.
        max: u32,
    },
}

impl fmt::Display for RunBudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TotalSendsExhausted { used, max } => {
                write!(f, "run total sends exhausted ({used}/{max})")
            }
            Self::CompactionsExhausted { used, max } => {
                write!(f, "run compactions exhausted ({used}/{max})")
            }
            Self::SchemaRecoveriesExhausted { used, max } => {
                write!(f, "run schema recoveries exhausted ({used}/{max})")
            }
            Self::FallbacksExhausted { used, max } => {
                write!(f, "run fallbacks exhausted ({used}/{max})")
            }
        }
    }
}

impl std::error::Error for RunBudgetError {}

/// Shared run-wide recovery counters bounding retries, compactions, schema strips, and fallbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunRecoveryBudget {
    /// Maximum total outbound sends across main agent and subagents.
    pub max_total_sends: u32,
    /// Maximum emergency compactions across the run.
    pub max_compactions: u32,
    /// Maximum schema-strip recoveries across the run.
    pub max_schema_recoveries: u32,
    /// Maximum cross-target fallbacks across the run.
    pub max_fallbacks: u32,
    /// Total outbound sends consumed so far.
    pub total_sends: u32,
    /// Compactions consumed so far.
    pub compactions: u32,
    /// Schema-strip recoveries consumed so far.
    pub schema_recoveries: u32,
    /// Fallbacks consumed so far.
    pub fallbacks: u32,
}

impl Default for RunRecoveryBudget {
    fn default() -> Self {
        Self {
            max_total_sends: DEFAULT_MAX_TOTAL_SENDS,
            max_compactions: DEFAULT_MAX_COMPACTIONS,
            max_schema_recoveries: DEFAULT_MAX_SCHEMA_RECOVERIES,
            max_fallbacks: DEFAULT_MAX_FALLBACKS,
            total_sends: 0,
            compactions: 0,
            schema_recoveries: 0,
            fallbacks: 0,
        }
    }
}

impl RunRecoveryBudget {
    /// Consumes one outbound send slot, returning the updated count.
    pub fn try_consume_send(&mut self) -> Result<u32, RunBudgetError> {
        if self.total_sends >= self.max_total_sends {
            return Err(RunBudgetError::TotalSendsExhausted {
                used: self.total_sends,
                max: self.max_total_sends,
            });
        }
        self.total_sends += 1;
        Ok(self.total_sends)
    }

    /// Consumes one emergency compaction slot, returning the updated count.
    pub fn try_consume_compaction(&mut self) -> Result<u32, RunBudgetError> {
        if self.compactions >= self.max_compactions {
            return Err(RunBudgetError::CompactionsExhausted {
                used: self.compactions,
                max: self.max_compactions,
            });
        }
        self.compactions += 1;
        Ok(self.compactions)
    }

    /// Consumes one schema-strip recovery slot, returning the updated count.
    pub fn try_consume_schema_recovery(&mut self) -> Result<u32, RunBudgetError> {
        if self.schema_recoveries >= self.max_schema_recoveries {
            return Err(RunBudgetError::SchemaRecoveriesExhausted {
                used: self.schema_recoveries,
                max: self.max_schema_recoveries,
            });
        }
        self.schema_recoveries += 1;
        Ok(self.schema_recoveries)
    }

    /// Consumes one cross-target fallback slot, returning the updated count.
    pub fn try_consume_fallback(&mut self) -> Result<u32, RunBudgetError> {
        if self.fallbacks >= self.max_fallbacks {
            return Err(RunBudgetError::FallbacksExhausted {
                used: self.fallbacks,
                max: self.max_fallbacks,
            });
        }
        self.fallbacks += 1;
        Ok(self.fallbacks)
    }

    /// Refunds one send slot (used only for proven local pre-write connect failures).
    pub(crate) const fn refund_send(&mut self) {
        self.total_sends = self.total_sends.saturating_sub(1);
    }

    /// Refunds one compaction slot (used only on proven local pre-write failures).
    pub(crate) const fn refund_compaction(&mut self) {
        self.compactions = self.compactions.saturating_sub(1);
    }

    /// Refunds one schema recovery slot (used only on proven local pre-write failures).
    pub(crate) const fn refund_schema_recovery(&mut self) {
        self.schema_recoveries = self.schema_recoveries.saturating_sub(1);
    }

    /// Refunds one fallback slot (used only on proven local pre-write failures).
    pub(crate) const fn refund_fallback(&mut self) {
        self.fallbacks = self.fallbacks.saturating_sub(1);
    }
}

/// Lifecycle phase of a [`BudgetReservation`] relative to wire dispatch (`P6`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchPhase {
    /// Request has not yet been handed to the network transport.
    PreDispatch,
    /// Request has crossed the network dispatch boundary; upstream spend is uncertain.
    PostDispatch,
}

/// Error returned when reserving tokens would exceed `max_session_tokens`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_field_names)] // Exact Task 4.7.3 ledger field names.
pub struct BudgetExceeded {
    /// Configured session ceiling (always `> 0` when this error is returned).
    pub max_session_tokens: u64,
    /// Tokens already committed from completed or reconciled requests.
    pub committed_tokens: u64,
    /// Tokens currently reserved by in-flight requests.
    pub reserved_tokens: u64,
    /// Tokens left uncertain after post-dispatch drops or crashes.
    pub outstanding_uncertain_tokens: u64,
    /// Tokens requested by the rejected reservation.
    pub requested_tokens: u64,
}

impl fmt::Display for BudgetExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "session token budget exceeded (requested={}, committed={}, reserved={}, uncertain={}, max={})",
            self.requested_tokens,
            self.committed_tokens,
            self.reserved_tokens,
            self.outstanding_uncertain_tokens,
            self.max_session_tokens
        )
    }
}

impl std::error::Error for BudgetExceeded {}

/// Immutable point-in-time view of a [`RunBudgetLedger`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_field_names)] // Exact Task 4.7.3 ledger field names.
pub struct BudgetSnapshot {
    /// Configured session ceiling (`0` means unlimited).
    pub max_session_tokens: u64,
    /// Committed token spend.
    pub committed_tokens: u64,
    /// Currently reserved token spend.
    pub reserved_tokens: u64,
    /// Uncertain post-dispatch token spend held conservatively.
    pub outstanding_uncertain_tokens: u64,
}

#[derive(Debug)]
#[allow(clippy::struct_field_names)] // Exact Task 4.7.3 ledger field names.
struct LedgerInner {
    max_session_tokens: u64,
    committed_tokens: u64,
    reserved_tokens: u64,
    outstanding_uncertain_tokens: u64,
}

/// Thread-safe session token ledger shared by the main agent and concurrent subagents (`P6`).
#[derive(Clone, Debug)]
pub struct RunBudgetLedger {
    inner: Arc<Mutex<LedgerInner>>,
}

impl RunBudgetLedger {
    /// Creates a new ledger. Passing `0` disables the ceiling (unlimited).
    #[must_use]
    pub fn new(max_session_tokens: u64) -> Self {
        Self {
            inner: Arc::new(Mutex::new(LedgerInner {
                max_session_tokens,
                committed_tokens: 0,
                reserved_tokens: 0,
                outstanding_uncertain_tokens: 0,
            })),
        }
    }

    /// Returns a consistent snapshot of current ledger counters.
    #[must_use]
    pub fn snapshot(&self) -> BudgetSnapshot {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        BudgetSnapshot {
            max_session_tokens: inner.max_session_tokens,
            committed_tokens: inner.committed_tokens,
            reserved_tokens: inner.reserved_tokens,
            outstanding_uncertain_tokens: inner.outstanding_uncertain_tokens,
        }
    }

    /// Reserves `estimated_tokens` if within `max_session_tokens` (or always when `0` = unlimited).
    pub fn reserve(&self, estimated_tokens: u64) -> Result<BudgetReservation, BudgetExceeded> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.max_session_tokens > 0 {
            let projected = inner
                .committed_tokens
                .checked_add(inner.reserved_tokens)
                .and_then(|v| v.checked_add(inner.outstanding_uncertain_tokens))
                .and_then(|v| v.checked_add(estimated_tokens));
            if projected.is_none_or(|total| total > inner.max_session_tokens) {
                return Err(BudgetExceeded {
                    max_session_tokens: inner.max_session_tokens,
                    committed_tokens: inner.committed_tokens,
                    reserved_tokens: inner.reserved_tokens,
                    outstanding_uncertain_tokens: inner.outstanding_uncertain_tokens,
                    requested_tokens: estimated_tokens,
                });
            }
        }
        inner.reserved_tokens = inner.reserved_tokens.saturating_add(estimated_tokens);
        drop(inner);
        Ok(BudgetReservation {
            ledger: Arc::clone(&self.inner),
            reserved: estimated_tokens,
            phase: DispatchPhase::PreDispatch,
            dispatch_signal: None,
            reconciled: false,
        })
    }
}

/// RAII token reservation bound to a single outbound request (`P6`).
#[must_use = "budget reservation must be reconciled or will auto-reconcile on drop"]
#[derive(Debug)]
pub struct BudgetReservation {
    ledger: Arc<Mutex<LedgerInner>>,
    reserved: u64,
    phase: DispatchPhase,
    dispatch_signal: Option<Arc<AtomicBool>>,
    reconciled: bool,
}

impl BudgetReservation {
    /// Returns the current dispatch phase, incorporating any bound pre-wire transport signal.
    #[must_use]
    pub fn phase(&self) -> DispatchPhase {
        if self.phase == DispatchPhase::PostDispatch
            || self
                .dispatch_signal
                .as_ref()
                .is_some_and(|sig| sig.load(Ordering::Acquire))
        {
            DispatchPhase::PostDispatch
        } else {
            DispatchPhase::PreDispatch
        }
    }

    /// Binds an authoritative pre-wire transport signal so unwinds/drops reflect
    /// whether bytes actually crossed into `send_with_deadlines`.
    pub(crate) fn bind_dispatch_signal(&mut self, signal: Arc<AtomicBool>) {
        self.dispatch_signal = Some(signal);
    }

    /// Returns the token amount held by this reservation.
    #[must_use]
    pub const fn reserved(&self) -> u64 {
        self.reserved
    }

    /// Returns `true` after an explicit reconciliation method has been called.
    #[must_use]
    pub const fn is_reconciled(&self) -> bool {
        self.reconciled
    }

    /// Transitions the reservation from [`DispatchPhase::PreDispatch`] to [`DispatchPhase::PostDispatch`].
    pub fn mark_dispatched(&mut self) {
        self.phase = DispatchPhase::PostDispatch;
    }

    /// Releases reserved tokens and commits `actual_tokens` (pass `0` for HTTP 400/422/404).
    pub fn reconcile_observed(&mut self, actual_tokens: u64) {
        if self.reconciled {
            return;
        }
        let mut inner = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        inner.reserved_tokens = inner.reserved_tokens.saturating_sub(self.reserved);
        inner.committed_tokens = inner.committed_tokens.saturating_add(actual_tokens);
        self.reconciled = true;
    }

    /// Releases reserved tokens and commits `observed_tokens.max(floor_tokens)`.
    pub fn reconcile_partial(&mut self, observed_tokens: u64, floor_tokens: u64) {
        self.reconcile_observed(observed_tokens.max(floor_tokens));
    }

    /// Releases reserved tokens and commits `estimated_tokens`.
    pub fn reconcile_estimated(&mut self, estimated_tokens: u64) {
        self.reconcile_observed(estimated_tokens);
    }
}

impl Drop for BudgetReservation {
    fn drop(&mut self) {
        if self.reconciled {
            return;
        }
        let mut inner = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        inner.reserved_tokens = inner.reserved_tokens.saturating_sub(self.reserved);
        let dispatched = self.phase == DispatchPhase::PostDispatch
            || self
                .dispatch_signal
                .as_ref()
                .is_some_and(|sig| sig.load(Ordering::Acquire));
        if dispatched {
            inner.outstanding_uncertain_tokens = inner
                .outstanding_uncertain_tokens
                .saturating_add(self.reserved);
        }
        self.reconciled = true;
    }
}
