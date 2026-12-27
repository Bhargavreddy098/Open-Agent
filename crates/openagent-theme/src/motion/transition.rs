//! Transition descriptions and layout interpolation.
//!
//! GPUI has no layout animation hook, so a transition here is a named shape
//! that a caller samples each frame: opacity, offset, scale or size. Nothing
//! in this module schedules frames.

use super::easing::EasingPreset;
use super::presets::Preset;
use super::tween::Curve;

/// What a transition changes as it runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Opacity only.
    Fade,
    /// Slide in from an offset, fading as it arrives.
    Slide {
        /// Horizontal distance in logical pixels.
        x: f32,
        /// Vertical distance in logical pixels.
        y: f32,
    },
    /// Scale from a factor towards one.
    Scale {
        /// Starting scale factor.
        from: f32,
    },
    /// Grow or shrink one dimension, with no fade.
    Layout,
}

/// An enter and exit transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    /// Shape of the transition.
    pub shape: Shape,
    /// Spring or tween used entering.
    pub enter: Curve,
    /// Spring or tween used exiting.
    pub exit: Curve,
    /// What kind of motion this is, which decides the reduced-motion result.
    pub kind: super::reduced::MotionKind,
}

impl Transition {
    /// A fade driven by a spring preset.
    pub fn fade(preset: Preset) -> Transition {
        Transition {
            shape: Shape::Fade,
            enter: Curve::Spring(preset.enter()),
            exit: Curve::Spring(preset.exit()),
            kind: super::reduced::MotionKind::Appearance,
        }
    }

    /// A slide and fade.
    pub fn slide(preset: Preset, x: f32, y: f32) -> Transition {
        Transition {
            shape: Shape::Slide { x, y },
            enter: Curve::Spring(preset.enter()),
            exit: Curve::Spring(preset.exit()),
            kind: super::reduced::MotionKind::Appearance,
        }
    }

    /// A scale in.
    pub fn scale(preset: Preset, from: f32) -> Transition {
        Transition {
            shape: Shape::Scale { from },
            enter: Curve::Spring(preset.enter()),
            exit: Curve::Spring(preset.exit()),
            kind: super::reduced::MotionKind::Appearance,
        }
    }

    /// A layout change driven by the reflow springs. No fade: layout changes
    /// are immediate under reduced motion.
    pub fn layout() -> Transition {
        Transition {
            shape: Shape::Layout,
            enter: Curve::Spring(super::presets::REFLOW.enter),
            exit: Curve::Spring(super::presets::REFLOW.exit),
            kind: super::reduced::MotionKind::Layout,
        }
    }

    /// A timed tween rather than a spring.
    #[must_use]
    pub fn tweened(mut self, duration: f32, easing: EasingPreset) -> Transition {
        self.enter = Curve::tween(duration, easing);
        self.exit = Curve::tween(duration, easing);
        self
    }

    /// Samples the enter transition at `elapsed` seconds.
    ///
    /// Returns opacity, offset and scale. Under reduced motion a layout
    /// transition resolves to its end state immediately and an appearance
    /// transition takes the optional short opacity fade.
    pub fn sample_enter(&self, elapsed: f32) -> Sample {
        if let Some(sample) = self.reduced_sample(true, elapsed) {
            sample
        } else {
            let (t, _) = self.enter.sample(0.0, 1.0, 0.0, elapsed);
            self.apply(t.clamp(0.0, 1.0))
        }
    }

    /// Samples the exit transition at `elapsed` seconds.
    pub fn sample_exit(&self, elapsed: f32) -> Sample {
        if let Some(sample) = self.reduced_sample(false, elapsed) {
            sample
        } else {
            let (t, _) = self.exit.sample(1.0, 0.0, 0.0, elapsed);
            self.apply(t.clamp(0.0, 1.0))
        }
    }

    fn apply(&self, progress: f32) -> Sample {
        match self.shape {
            Shape::Fade => Sample {
                opacity: progress,
                offset_x: 0.0,
                offset_y: 0.0,
                scale: 1.0,
            },
            Shape::Slide { x, y } => Sample {
                opacity: progress,
                offset_x: x * (1.0 - progress),
                offset_y: y * (1.0 - progress),
                scale: 1.0,
            },
            Shape::Scale { from } => Sample {
                opacity: progress,
                offset_x: 0.0,
                offset_y: 0.0,
                scale: from + (1.0 - from) * progress,
            },
            Shape::Layout => Sample {
                opacity: 1.0,
                offset_x: 0.0,
                offset_y: 0.0,
                scale: 1.0,
            },
        }
    }

    /// Resolves reduced-motion short-circuits.
    ///
    /// Layout changes jump immediately to their end state. Appearance changes
    /// under `Reduced` settle geometry immediately (`offset = 0`, `scale = 1`)
    /// and apply only the short opacity fade from [`super::reduced::reduced_opacity`].
    fn reduced_sample(&self, entering: bool, elapsed: f32) -> Option<Sample> {
        let action = super::reduced::active_action(self.kind);
        match action {
            super::reduced::ReducedAction::Full => None,
            super::reduced::ReducedAction::Immediate => Some(if entering {
                self.apply(1.0)
            } else {
                self.apply(0.0)
            }),
            super::reduced::ReducedAction::OpacityFade => {
                let secs = if elapsed.is_finite() {
                    elapsed.max(0.0)
                } else {
                    super::reduced::REDUCED_FADE.as_secs_f32()
                };
                let fade = super::reduced::reduced_opacity(
                    action,
                    std::time::Duration::from_secs_f32(secs),
                );
                Some(Sample {
                    opacity: if entering { fade } else { 1.0 - fade },
                    offset_x: 0.0,
                    offset_y: 0.0,
                    scale: 1.0,
                })
            }
        }
    }
}

/// One sampled frame of a transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// Layer opacity.
    pub opacity: f32,
    /// Horizontal offset in logical pixels.
    pub offset_x: f32,
    /// Vertical offset in logical pixels.
    pub offset_y: f32,
    /// Uniform scale.
    pub scale: f32,
}

/// Interpolates between two lengths.
pub fn interpolate(from: f32, to: f32, progress: f32) -> f32 {
    if !from.is_finite() || !to.is_finite() || !progress.is_finite() {
        return to;
    }
    from + (to - from) * progress.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::presets::Preset;
    use crate::motion::reduced::{PREF_LOCK, set_motion_preference};
    use openagent_protocol::MotionPreference;

    #[test]
    fn a_fade_runs_from_transparent_to_opaque() {
        let transition = Transition::fade(Preset::Glide);
        let mut elapsed = 0.0f32;
        let mut last = 0.0f32;
        for _ in 0..120 {
            elapsed += 1.0 / 60.0;
            let sample = transition.sample_enter(elapsed);
            assert!(sample.opacity >= last - 1e-4, "opacity went backwards");
            last = sample.opacity;
        }
        assert!((last - 1.0).abs() < 1e-3);
    }

    #[test]
    fn a_slide_keeps_its_offset_until_it_arrives() {
        let transition = Transition::slide(Preset::Snap, 0.0, 8.0);
        let start = transition.sample_enter(0.0);
        assert!((start.offset_y - 8.0).abs() < 1e-4);
        let end = transition.sample_enter(2.0);
        assert!(end.offset_y.abs() < 1e-3);
    }

    #[test]
    fn reduced_motion_makes_layout_changes_immediate() {
        let _guard = PREF_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_motion_preference(MotionPreference::Reduced);
        let layout = Transition::layout();
        assert_eq!(layout.sample_enter(0.0).opacity, 1.0);
        let appearance = Transition::fade(Preset::Glide);
        assert!(
            appearance.sample_enter(0.0).opacity < 0.05,
            "an appearance transition should still fade under reduced motion"
        );
        let slide = Transition::slide(Preset::Snap, 12.0, 24.0);
        let slide_sample = slide.sample_enter(0.0);
        assert_eq!(slide_sample.offset_x, 0.0);
        assert_eq!(slide_sample.offset_y, 0.0);
        assert_eq!(slide_sample.scale, 1.0);
        let scale = Transition::scale(Preset::Pop, 0.85);
        let scale_sample = scale.sample_enter(0.0);
        assert_eq!(scale_sample.scale, 1.0);
        let exit_sample = slide.sample_exit(0.0);
        assert!((exit_sample.opacity - 1.0).abs() < 1e-4);
        assert_eq!(exit_sample.offset_x, 0.0);
        assert_eq!(exit_sample.offset_y, 0.0);
        set_motion_preference(MotionPreference::Full);
    }

    #[test]
    fn interpolation_clamps_and_survives_bad_input() {
        assert_eq!(interpolate(0.0, 10.0, 0.5), 5.0);
        assert_eq!(interpolate(0.0, 10.0, 2.0), 10.0);
        assert_eq!(interpolate(0.0, 10.0, f32::NAN), 10.0);
        assert_eq!(interpolate(f32::NAN, 10.0, 0.5), 10.0);
    }
}
