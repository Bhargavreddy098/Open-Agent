//! Native motion engine: closed-form springs, one clamped clock, identity-keyed
//! retained animator, transition shapes and reduced-motion policy.
//!
//! Ported from the pinned Rune audit. The engine is pure: it samples values and
//! reports when it is idle. GPUI integration lives in [`crate::motion`]'s
//! declarative wrappers and in the development showcase.

/// Declarative GPUI motion wrappers, migrated to the shared engine.
mod widgets;
pub use widgets::*;

/// Retained, identity-keyed animator.
pub mod animator;
/// Monotonic clock with a large-delta clamp.
pub mod clock;
/// Cubic-bezier easing presets.
pub mod easing;
/// Animation identity: owner, element and property.
pub mod identity;
/// Interruptible enter and exit presence.
pub mod presence;
/// Spring presets from the audit plus duration tiers.
pub mod presets;
/// Motion preference and its policy.
pub mod reduced;
/// Closed-form spring physics.
pub mod spring;
/// Transition shapes and layout interpolation.
pub mod transition;
/// Curves: spring or timed tween.
pub mod tween;

pub use animator::{Animator, ExitState, SETTLE_EPSILON};
pub use clock::{Clock, MAX_DELTA};
pub use easing::{EasingPreset, ease_emphasized, ease_enter, ease_exit, ease_standard};
pub use identity::{MotionId, MotionProperty, OwnerId};
pub use presence::{MotionPresence, PresencePhase};
pub use presets::{
    CAMERA, CINEMATIC_DURATION, COMPONENT_DURATION, DRIFT, GLIDE, INSTANT, MICRO_DURATION, MORPH,
    MotionDuration, PAGE_DURATION, PANEL_DURATION, POP, Preset, REFLOW, SETTLE, SNAP,
    STAGGER_MAX_INDEX, STAGGER_STEP,
};
pub use reduced::{
    MotionKind, REDUCED_FADE, ReducedAction, active_action, ambient_animation, duration_ms,
    motion_duration, motion_duration_ms, motion_is_full, motion_is_off, motion_is_reduced,
    motion_loops_enabled, motion_preference, motion_stagger, motion_stagger_enabled, policy,
    reduced_opacity, reveal_animation, set_motion_preference,
};
pub use spring::{Spring, SpringPair, SpringTrack};
pub use transition::{Sample, Shape, Transition, interpolate};
pub use tween::Curve;
