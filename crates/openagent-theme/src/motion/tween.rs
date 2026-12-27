//! Curves: a spring or a timed tween, sampled at an elapsed time.

use super::easing::EasingPreset;
use super::spring::Spring;

/// A value curve. Timed tweens carry a duration and an easing preset, springs
/// carry damping shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// Closed-form spring.
    Spring(Spring),
    /// Timed interpolation.
    Tween {
        /// Duration in seconds.
        duration: f32,
        /// Easing applied to normalized progress.
        easing: EasingPreset,
    },
}

impl Curve {
    /// A tween of `duration` seconds with the given easing.
    pub const fn tween(duration: f32, easing: EasingPreset) -> Curve {
        Curve::Tween { duration, easing }
    }

    /// Whether the curve has finished at `t` seconds.
    pub fn is_done(self, t: f32) -> bool {
        match self {
            Curve::Tween { duration, .. } => !t.is_finite() || t >= duration,
            Curve::Spring(_) => false,
        }
    }

    /// Samples the curve from `from` to `to` at `t` seconds with start velocity `v0`.
    ///
    /// Springs must pass `v0` to stay continuous across a retarget. Tweens
    /// ignore it.
    pub fn sample(self, from: f32, to: f32, v0: f32, t: f32) -> (f32, f32) {
        match self {
            Curve::Spring(spring) => spring.sample(from, v0, to, t),
            Curve::Tween { duration, easing } => {
                if !duration.is_finite() || duration <= 0.0 {
                    return (to, 0.0);
                }
                let progress = if t.is_finite() {
                    (t / duration).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let eased = easing.ease(progress);
                let value = from + (to - from) * eased;
                (value, 0.0)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tween_reaches_the_target_at_its_duration() {
        let curve = Curve::tween(0.2, EasingPreset::Standard);
        assert_eq!(curve.sample(0.0, 1.0, 0.0, 0.2).0, 1.0);
        assert!(curve.is_done(0.2));
    }

    #[test]
    fn a_zero_or_invalid_duration_tween_jumps_to_the_target() {
        for duration in [0.0, -1.0, f32::NAN] {
            let curve = Curve::tween(duration, EasingPreset::Enter);
            assert_eq!(curve.sample(0.0, 5.0, 0.0, 0.1).0, 5.0);
        }
    }

    #[test]
    fn a_tween_samples_are_bounded_by_its_endpoints() {
        let curve = Curve::tween(0.3, EasingPreset::Standard);
        for i in 0u16..40 {
            let value = curve.sample(0.0, 1.0, 0.0, f32::from(i) * 0.01).0;
            assert!((0.0..=1.0).contains(&value), "{value} out of range");
        }
    }
}
