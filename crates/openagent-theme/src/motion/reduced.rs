//! The single source of truth for motion preference and its policy.

use gpui_kit::Animation;
use openagent_protocol::MotionPreference;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use super::easing::{ease_enter, ease_standard};
use super::presets::{MICRO_DURATION, STAGGER_MAX_INDEX, STAGGER_STEP};

static MOTION_PREFERENCE: AtomicU8 = AtomicU8::new(0);

/// Serialises tests that change the process-wide preference.
#[cfg(test)]
pub(crate) static PREF_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn encode(preference: MotionPreference) -> u8 {
    match preference {
        MotionPreference::Reduced => 1,
        MotionPreference::Off => 2,
        _ => 0,
    }
}

/// Stores the process-wide motion preference consulted by native primitives.
pub fn set_motion_preference(preference: MotionPreference) {
    MOTION_PREFERENCE.store(encode(preference), Ordering::Relaxed);
}

/// Returns the currently active process-wide motion preference.
pub fn motion_preference() -> MotionPreference {
    match MOTION_PREFERENCE.load(Ordering::Relaxed) {
        1 => MotionPreference::Reduced,
        2 => MotionPreference::Off,
        _ => MotionPreference::Full,
    }
}

/// Returns `true` when Full motion is enabled.
pub fn motion_is_full() -> bool {
    matches!(motion_preference(), MotionPreference::Full)
}

/// Returns `true` when Reduced motion is enabled.
pub fn motion_is_reduced() -> bool {
    matches!(motion_preference(), MotionPreference::Reduced)
}

/// Returns `true` when motion is turned Off.
pub fn motion_is_off() -> bool {
    matches!(motion_preference(), MotionPreference::Off)
}

/// Returns `true` only in Full mode when ambient loops may run.
pub fn motion_loops_enabled() -> bool {
    motion_is_full()
}

/// Returns `true` when staggered sibling delays should be applied.
pub fn motion_stagger_enabled() -> bool {
    motion_is_full()
}

/// Applies the active preference to a base transition duration.
pub fn motion_duration(base: Duration) -> Duration {
    match motion_preference() {
        MotionPreference::Reduced => base.min(MICRO_DURATION),
        MotionPreference::Off => Duration::ZERO,
        _ => base,
    }
}

/// Applies the active preference to a base duration expressed in milliseconds.
pub fn motion_duration_ms(base_ms: u64) -> Duration {
    motion_duration(Duration::from_millis(base_ms))
}

/// Converts a duration to whole milliseconds for IPC and formatting.
pub fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// Returns the stagger delay for a sibling index, clamped to the preset range.
pub fn motion_stagger(index: usize) -> Duration {
    if !motion_stagger_enabled() {
        return Duration::ZERO;
    }
    let step = u64::try_from(index.min(STAGGER_MAX_INDEX)).unwrap_or(0);
    STAGGER_STEP.saturating_mul(u32::try_from(step).unwrap_or(0))
}

/// Builds a one-shot reveal animation honoring the active preference.
pub fn reveal_animation(base: Duration) -> Animation {
    Animation::new(motion_duration(base)).with_easing(ease_enter())
}

/// Builds an ambient repeating animation, or `None` when loops are disabled.
pub fn ambient_animation(period: Duration) -> Option<Animation> {
    motion_loops_enabled().then(|| Animation::new(period).repeat_synced())
}

/// What a transition should do under the active preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReducedAction {
    /// Play the full transition.
    Full,
    /// Jump to the end state with no interpolation.
    Immediate,
    /// Jump to the end state and allow a short opacity-only fade.
    OpacityFade,
}

/// What kind of thing is moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionKind {
    /// Size, position, expand, collapse, layout reflow.
    Layout,
    /// An overlay, toast or dialog appearing or disappearing.
    Appearance,
    /// An ambient or looping animation.
    Loop,
}

/// Resolves the action for a motion kind under the given preference.
///
/// Layout changes never take a fade: an instant resize reads better than a
/// resizing panel that also fades. Appearance changes may fade. Loops stop.
pub const fn policy(kind: MotionKind, preference: MotionPreference) -> ReducedAction {
    match (kind, preference) {
        (MotionKind::Loop, MotionPreference::Full) => ReducedAction::Full,
        (MotionKind::Loop, _) => ReducedAction::Immediate,
        (_, MotionPreference::Full) => ReducedAction::Full,
        (MotionKind::Appearance, MotionPreference::Reduced) => ReducedAction::OpacityFade,
        _ => ReducedAction::Immediate,
    }
}

/// Resolves the action for a motion kind under the active preference.
pub fn active_action(kind: MotionKind) -> ReducedAction {
    policy(kind, motion_preference())
}

/// Duration of the optional reduced-motion opacity fade.
pub const REDUCED_FADE: Duration = Duration::from_millis(80);

/// The easing used by the reduced-motion fade.
pub fn reduced_fade_easing() -> impl Fn(f32) -> f32 + 'static {
    ease_standard()
}

/// Samples a reduced-motion opacity fade at elapsed seconds.
///
/// Returns `1.0` immediately for [`ReducedAction::Immediate`], and the eased
/// progress for [`ReducedAction::OpacityFade`].
pub fn reduced_opacity(action: ReducedAction, elapsed: Duration) -> f32 {
    match action {
        ReducedAction::OpacityFade => {
            let total = REDUCED_FADE.as_secs_f32().max(1e-6);
            let progress = (elapsed.as_secs_f32() / total).clamp(0.0, 1.0);
            reduced_fade_easing()(progress)
        }
        ReducedAction::Full | ReducedAction::Immediate => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_changes_are_immediate_when_reduced() {
        assert_eq!(
            policy(MotionKind::Layout, MotionPreference::Reduced),
            ReducedAction::Immediate
        );
        assert_eq!(
            policy(MotionKind::Layout, MotionPreference::Off),
            ReducedAction::Immediate
        );
    }

    #[test]
    fn appearance_may_fade_when_reduced() {
        assert_eq!(
            policy(MotionKind::Appearance, MotionPreference::Reduced),
            ReducedAction::OpacityFade
        );
    }

    #[test]
    fn loops_stop_outside_full_motion() {
        assert_eq!(
            policy(MotionKind::Loop, MotionPreference::Full),
            ReducedAction::Full
        );
        assert_eq!(
            policy(MotionKind::Loop, MotionPreference::Reduced),
            ReducedAction::Immediate
        );
        assert_eq!(
            policy(MotionKind::Loop, MotionPreference::Off),
            ReducedAction::Immediate
        );
    }

    #[test]
    fn full_preference_runs_everything() {
        for kind in [MotionKind::Layout, MotionKind::Appearance, MotionKind::Loop] {
            assert_eq!(policy(kind, MotionPreference::Full), ReducedAction::Full);
        }
    }

    #[test]
    fn reduced_fade_is_immediate_for_immediate_action() {
        assert_eq!(reduced_opacity(ReducedAction::Immediate, REDUCED_FADE), 1.0);
        assert_eq!(reduced_opacity(ReducedAction::Full, Duration::ZERO), 1.0);
        let mid = reduced_opacity(ReducedAction::OpacityFade, REDUCED_FADE / 2);
        assert!((0.0..=1.0).contains(&mid));
    }

    #[test]
    fn durations_respect_the_preference() {
        let _guard = PREF_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_motion_preference(MotionPreference::Full);
        assert_eq!(
            motion_duration(super::super::presets::PANEL_DURATION).as_millis(),
            260
        );
        set_motion_preference(MotionPreference::Reduced);
        assert_eq!(
            motion_duration(super::super::presets::PANEL_DURATION).as_millis(),
            100
        );
        set_motion_preference(MotionPreference::Off);
        assert_eq!(
            motion_duration(super::super::presets::PANEL_DURATION).as_millis(),
            0
        );
        set_motion_preference(MotionPreference::Full);
    }

    #[test]
    fn stagger_is_clamped_and_only_runs_in_full_motion() {
        let _guard = PREF_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_motion_preference(MotionPreference::Full);
        assert_eq!(motion_stagger(0).as_millis(), 0);
        assert_eq!(motion_stagger(2).as_millis(), 48);
        assert_eq!(
            motion_stagger(usize::MAX).as_millis(),
            u128::from(STAGGER_MAX_INDEX as u64) * 24
        );
        set_motion_preference(MotionPreference::Reduced);
        assert_eq!(motion_stagger(2).as_millis(), 0);
        set_motion_preference(MotionPreference::Full);
    }
}
