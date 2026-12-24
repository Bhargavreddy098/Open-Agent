//! Centralized motion system shared by every native view.
//!
//! The module defines duration tiers, easing presets, spring configurations,
//! stagger timing, presence lifecycle helpers, and the process-wide
//! [`MotionPreference`] consulted by the theme motion primitives.
//!
//! Preference semantics:
//! - [`MotionPreference::Full`]: all durations, stagger, springs, slides, and ambient loops.
//! - [`MotionPreference::Reduced`]: opacity-only transitions capped at
//!   [`MICRO_DURATION`]; ambient loops and spatial offsets are disabled.
//! - [`MotionPreference::Off`]: zero-duration state changes; helpers return static UI.

use gpui_kit::{Animation, SpringConfig};
use openagent_protocol::MotionPreference;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// Micro-interaction duration (100 ms) for hover, press, and toggles.
pub const MICRO_DURATION: Duration = Duration::from_millis(100);
/// Component duration (180 ms) for cards, messages, and menu items.
pub const COMPONENT_DURATION: Duration = Duration::from_millis(180);
/// Panel duration (260 ms) for sidebars, inspectors, and sheets.
pub const PANEL_DURATION: Duration = Duration::from_millis(260);
/// Page duration (300 ms) for view and workspace switches.
pub const PAGE_DURATION: Duration = Duration::from_millis(300);
/// Cinematic duration (500 ms) for onboarding and stage beats.
pub const CINEMATIC_DURATION: Duration = Duration::from_millis(500);

/// Base delay between staggered siblings in Full motion mode.
pub const STAGGER_STEP: Duration = Duration::from_millis(24);
/// Maximum stagger index considered by [`motion_stagger`].
pub const STAGGER_MAX_INDEX: usize = 10;

/// Named duration tiers for the native motion system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionDuration {
    /// Hover, press, and toggle feedback (80-120 ms).
    Micro,
    /// Component-level enter/exit (150-220 ms).
    #[default]
    Component,
    /// Sidebar, inspector, and sheet transitions (200-300 ms).
    Panel,
    /// Workspace and settings page switches (250-350 ms).
    Page,
    /// Welcome and cinematic beats (400-600 ms).
    Cinematic,
}

impl MotionDuration {
    /// Returns the unmodified Full-motion duration for this tier.
    pub const fn base(self) -> Duration {
        match self {
            Self::Micro => MICRO_DURATION,
            Self::Component => COMPONENT_DURATION,
            Self::Panel => PANEL_DURATION,
            Self::Page => PAGE_DURATION,
            Self::Cinematic => CINEMATIC_DURATION,
        }
    }

    /// Returns the duration after applying the active [`MotionPreference`].
    pub fn resolved(self) -> Duration {
        motion_duration(self.base())
    }

    /// Returns the milliseconds after applying the active [`MotionPreference`].
    pub fn resolved_ms(self) -> u64 {
        duration_ms(self.resolved())
    }
}

/// Cubic-bezier easing presets mirrored by the bundled web motion stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EasingPreset {
    /// Linear interpolation.
    Linear,
    /// Symmetric ease-in-out for reversible state changes.
    #[default]
    Standard,
    /// Fast-out deceleration curve for enter transitions.
    Enter,
    /// Fast-in acceleration curve for exit transitions.
    Exit,
    /// Confident curve for larger surfaces and the 3D stage.
    Emphasized,
}

impl EasingPreset {
    /// Returns the `(x1, y1, x2, y2)` cubic-bezier control points.
    pub const fn curve(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Linear => (0.0, 0.0, 1.0, 1.0),
            Self::Standard => (0.2, 0.0, 0.0, 1.0),
            Self::Enter => (0.0, 0.0, 0.2, 1.0),
            Self::Exit => (0.4, 0.0, 1.0, 1.0),
            Self::Emphasized => (0.16, 1.0, 0.3, 1.0),
        }
    }

    /// Evaluates the easing curve at normalized progress `t` (clamped to `0..=1`).
    pub fn ease(self, t: f32) -> f32 {
        if matches!(self, Self::Linear) {
            return t.clamp(0.0, 1.0);
        }
        let (x1, y1, x2, y2) = self.curve();
        let x = f64::from(t.clamp(0.0, 1.0));
        let mut low = 0.0_f64;
        let mut high = 1.0_f64;
        for _ in 0..20 {
            let mid = f64::midpoint(low, high);
            let estimate = cubic_bezier_component(mid, f64::from(x1), f64::from(x2));
            if estimate < x {
                low = mid;
            } else {
                high = mid;
            }
        }
        let u = f64::midpoint(low, high);
        // The curve stays within 0..=1 for these presets, so the cast is exact
        // enough for rendering interpolation.
        #[allow(clippy::cast_possible_truncation)]
        let value = cubic_bezier_component(u, f64::from(y1), f64::from(y2)) as f32;
        value.clamp(0.0, 1.0)
    }
}

fn cubic_bezier_component(t: f64, p1: f64, p2: f64) -> f64 {
    let inv = 1.0 - t;
    3.0 * inv * inv * t * p1 + 3.0 * inv * t * t * p2 + t * t * t
}

/// Returns the standard symmetric easing closure.
pub fn ease_standard() -> impl Fn(f32) -> f32 + 'static {
    |t| EasingPreset::Standard.ease(t)
}

/// Returns the enter (deceleration) easing closure.
pub fn ease_enter() -> impl Fn(f32) -> f32 + 'static {
    |t| EasingPreset::Enter.ease(t)
}

/// Returns the exit (acceleration) easing closure.
pub fn ease_exit() -> impl Fn(f32) -> f32 + 'static {
    |t| EasingPreset::Exit.ease(t)
}

/// Returns the emphasized easing closure for large surfaces.
pub fn ease_emphasized() -> impl Fn(f32) -> f32 + 'static {
    |t| EasingPreset::Emphasized.ease(t)
}

/// Critically damped, quick-settling spring for controls and selection pills.
pub const fn spring_snappy() -> SpringConfig {
    SpringConfig::new(460.0, 36.0, 1.0)
}

/// Slightly softer spring for panels and cards.
pub const fn spring_gentle() -> SpringConfig {
    SpringConfig::new(260.0, 28.0, 1.0)
}

/// Precision spring with minimal overshoot for the 3D stage and indicators.
pub const fn spring_precise() -> SpringConfig {
    SpringConfig::new(620.0, 48.0, 1.0)
}

static MOTION_PREFERENCE: AtomicU8 = AtomicU8::new(0);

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

/// Lifecycle phase for interruptible enter/exit presence transitions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresencePhase {
    /// Content is fading or sliding in.
    #[default]
    Entering,
    /// Content is fully visible and idle.
    Present,
    /// Content is animating out but remains mounted.
    Exiting,
    /// Content has finished exiting and may be unmounted.
    Exited,
}

/// Small deterministic presence state machine for interruptible enter/exit transitions.
#[derive(Clone, Debug)]
pub struct MotionPresence {
    visible: bool,
    phase: PresencePhase,
    elapsed: Duration,
    enter_duration: Duration,
    exit_duration: Duration,
}

impl MotionPresence {
    /// Creates presence state that starts in the requested visibility state.
    pub fn new(visible: bool) -> Self {
        Self {
            visible,
            phase: if visible {
                PresencePhase::Present
            } else {
                PresencePhase::Exited
            },
            elapsed: Duration::ZERO,
            enter_duration: motion_duration(COMPONENT_DURATION),
            exit_duration: motion_duration(MICRO_DURATION),
        }
    }

    /// Updates the desired visibility, reversing any in-flight transition.
    pub fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.elapsed = Duration::ZERO;
        self.phase = if visible {
            if self.enter_duration.is_zero() {
                PresencePhase::Present
            } else {
                PresencePhase::Entering
            }
        } else if self.exit_duration.is_zero() {
            PresencePhase::Exited
        } else {
            PresencePhase::Exiting
        };
    }

    /// Advances the transition clock by `delta`.
    pub fn advance(&mut self, delta: Duration) {
        match self.phase {
            PresencePhase::Entering => {
                self.elapsed = self.elapsed.saturating_add(delta);
                if self.elapsed >= self.enter_duration {
                    self.phase = PresencePhase::Present;
                }
            }
            PresencePhase::Exiting => {
                self.elapsed = self.elapsed.saturating_add(delta);
                if self.elapsed >= self.exit_duration {
                    self.phase = PresencePhase::Exited;
                }
            }
            PresencePhase::Present | PresencePhase::Exited => {}
        }
    }

    /// Returns the current lifecycle phase.
    pub fn phase(&self) -> PresencePhase {
        self.phase
    }

    /// Returns whether the element should still be mounted.
    pub fn is_mounted(&self) -> bool {
        self.phase != PresencePhase::Exited
    }

    /// Returns normalized progress of the active phase (`0.0..=1.0`).
    pub fn progress(&self) -> f32 {
        let target = match self.phase {
            PresencePhase::Entering => self.enter_duration,
            PresencePhase::Exiting => self.exit_duration,
            PresencePhase::Present => return 1.0,
            PresencePhase::Exited => return 0.0,
        };
        if target.is_zero() {
            return f32::from(u8::from(matches!(
                self.phase,
                PresencePhase::Present | PresencePhase::Entering
            )));
        }
        #[allow(clippy::cast_precision_loss)]
        let ratio = self.elapsed.as_secs_f32() / target.as_secs_f32();
        ratio.clamp(0.0, 1.0)
    }

    /// Returns the eased opacity for the current lifecycle phase.
    pub fn opacity(&self) -> f32 {
        match self.phase {
            PresencePhase::Entering => EasingPreset::Enter.ease(self.progress()),
            PresencePhase::Present => 1.0,
            PresencePhase::Exiting => 1.0 - EasingPreset::Exit.ease(self.progress()),
            PresencePhase::Exited => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static PREF_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn easing_presets_hit_endpoints_and_stay_monotonic() {
        for preset in [
            EasingPreset::Linear,
            EasingPreset::Standard,
            EasingPreset::Enter,
            EasingPreset::Exit,
            EasingPreset::Emphasized,
        ] {
            assert!(preset.ease(0.0).abs() < 0.001);
            assert!((preset.ease(1.0) - 1.0).abs() < 0.001);
            let mut previous = 0.0;
            for step in 1..=10 {
                #[allow(clippy::cast_precision_loss)]
                let t = step as f32 / 10.0;
                let value = preset.ease(t);
                assert!(value + 0.002 >= previous, "{preset:?} regressed at {t}");
                previous = value;
            }
        }
    }

    #[test]
    fn preference_scales_duration_stagger_and_loops() {
        let _guard = PREF_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_motion_preference(MotionPreference::Full);
        assert!(motion_loops_enabled());
        assert_eq!(MotionDuration::Panel.resolved(), PANEL_DURATION);
        assert_eq!(motion_stagger(3), STAGGER_STEP * 3);
        assert!(ambient_animation(PANEL_DURATION).is_some());

        set_motion_preference(MotionPreference::Reduced);
        assert!(!motion_loops_enabled());
        assert_eq!(MotionDuration::Panel.resolved(), MICRO_DURATION);
        assert_eq!(motion_stagger(3), Duration::ZERO);
        assert!(ambient_animation(PANEL_DURATION).is_none());

        set_motion_preference(MotionPreference::Off);
        assert_eq!(MotionDuration::Cinematic.resolved(), Duration::ZERO);

        set_motion_preference(MotionPreference::Full);
    }

    #[test]
    fn presence_is_interruptible_and_reverses_cleanly() {
        let _guard = PREF_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_motion_preference(MotionPreference::Full);
        let mut presence = MotionPresence::new(false);
        assert_eq!(presence.phase(), PresencePhase::Exited);
        presence.set_visible(true);
        assert_eq!(presence.phase(), PresencePhase::Entering);
        presence.advance(MICRO_DURATION);
        assert!(presence.opacity() > 0.5 && presence.opacity() < 1.0);
        presence.set_visible(false);
        assert_eq!(presence.phase(), PresencePhase::Exiting);
        presence.advance(MICRO_DURATION);
        assert_eq!(presence.phase(), PresencePhase::Exited);
        assert!(!presence.is_mounted());

        set_motion_preference(MotionPreference::Off);
        let mut instant = MotionPresence::new(false);
        instant.set_visible(true);
        assert_eq!(instant.phase(), PresencePhase::Present);
        assert_eq!(instant.opacity(), 1.0);
        set_motion_preference(MotionPreference::Full);
    }
}
