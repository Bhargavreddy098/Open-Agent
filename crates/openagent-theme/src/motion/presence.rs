//! Interruptible enter and exit presence.

use std::time::Duration;

use super::easing::EasingPreset;
use super::presets::COMPONENT_DURATION;
use super::reduced::motion_duration;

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
            exit_duration: motion_duration(super::presets::MICRO_DURATION),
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
    pub const fn phase(&self) -> PresencePhase {
        self.phase
    }

    /// Returns whether the element should still be mounted.
    pub const fn is_mounted(&self) -> bool {
        !matches!(self.phase, PresencePhase::Exited)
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
    use crate::motion::presets::MICRO_DURATION;
    use crate::motion::reduced::{PREF_LOCK, set_motion_preference};
    use openagent_protocol::MotionPreference;

    fn full() {
        set_motion_preference(MotionPreference::Full);
    }

    #[test]
    fn presence_is_interruptible_and_reverses_cleanly() {
        let _guard = PREF_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        full();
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
    }

    #[test]
    fn off_preference_resolves_presence_instantly() {
        let _guard = PREF_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_motion_preference(MotionPreference::Off);
        let mut instant = MotionPresence::new(false);
        instant.set_visible(true);
        assert_eq!(instant.phase(), PresencePhase::Present);
        assert_eq!(instant.opacity(), 1.0);
        full();
    }

    #[test]
    fn an_exiting_element_stays_mounted_until_the_exit_finishes() {
        let _guard = PREF_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        full();
        let mut presence = MotionPresence::new(true);
        assert_eq!(presence.phase(), PresencePhase::Present);
        presence.set_visible(false);
        assert_eq!(presence.phase(), PresencePhase::Exiting);
        assert!(presence.is_mounted(), "unmounted before the exit finished");
        presence.advance(MICRO_DURATION);
        assert_eq!(presence.phase(), PresencePhase::Exited);
        assert!(!presence.is_mounted());
        full();
    }
}
