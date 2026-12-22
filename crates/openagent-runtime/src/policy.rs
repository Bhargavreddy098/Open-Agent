//! Pure workspace policy resolution: trust, rules, grants, permission mode, and
//! sandbox capabilities to one [`openagent_protocol::policy`] value.
//!
//! Phase 1.1 of `docs/refactor-plan.md`: the resolver is pure and owns the
//! deterministic precedence table. It never reads sandbox state, and sandbox
//! backends never read trust or settings.

// Implementation is added by the Phase 1.1 policy-resolver slice.
