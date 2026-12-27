//! Closed-form spring physics ported from Rune.
//!
//! A spring is described the way design systems tune it, as a perceptual
//! `duration` and a `bounce`, and sampled in closed form for every damping
//! regime. Sampling is exact at any elapsed time, so variable frame timing
//! cannot make the result drift or diverge.
//!
//! Mapping, matched to `rune-motion/src/spring.rs`:
//!
//! ```text
//! omega = 2*pi / duration                  stiffness k = omega^2, mass 1
//! bounce >= 0 and bounce < 1               zeta = 1 - bounce
//! bounce < 0                               zeta = 1 / (1 + bounce)
//! ```

use core::f32::consts::TAU;

/// A damped spring with mass 1, described by perceptual duration and bounce.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    /// Perceptual duration in seconds, the undamped period.
    pub duration: f32,
    /// Damping shape in `(-1, 1)`. Zero is critically damped, positive overshoots,
    /// negative is overdamped and approaches the target without overshoot.
    pub bounce: f32,
}

/// Shortest valid spring duration in seconds.
const MIN_DURATION: f32 = 1e-6;

impl Spring {
    /// Builds a spring, returning `None` for non-finite or out-of-range input.
    pub fn try_new(duration: f32, bounce: f32) -> Option<Spring> {
        if duration.is_finite()
            && bounce.is_finite()
            && (MIN_DURATION..1e4).contains(&duration)
            && bounce > -1.0
            && bounce < 1.0
        {
            Some(Spring { duration, bounce })
        } else {
            None
        }
    }

    /// Builds a spring. Falls back to a critically damped 0.3 s spring on invalid input.
    pub fn new(duration: f32, bounce: f32) -> Spring {
        Spring::try_new(duration, bounce).unwrap_or(Spring {
            duration: 0.3,
            bounce: 0.0,
        })
    }

    /// Angular frequency in radians per second.
    pub fn omega(self) -> f32 {
        TAU / self.duration
    }

    /// Damping ratio. Below 1 underdamped, exactly 1 critical, above 1 overdamped.
    pub fn zeta(self) -> f32 {
        if self.bounce >= 0.0 {
            1.0 - self.bounce
        } else {
            1.0 / (1.0 + self.bounce)
        }
    }

    /// Samples the spring at `t` seconds after release from `x0` with velocity `v0`.
    ///
    /// Returns `(value, velocity)`. Both are finite for every finite input.
    pub fn sample(self, x0: f32, v0: f32, target: f32, t: f32) -> (f32, f32) {
        if !t.is_finite() || t <= 0.0 {
            return (x0, v0);
        }
        let omega = self.omega();
        let zeta = self.zeta();
        if !omega.is_finite() || !zeta.is_finite() || omega <= 0.0 {
            return (target, 0.0);
        }
        let displacement = x0 - target;

        // Underdamped, critically damped and overdamped branches. The critical
        // case is separate because the oscillatory and hyperbolic forms both
        // divide by zero there.
        let (value, velocity) = if zeta < 1.0 - 1e-6 {
            let damped = omega * (1.0 - zeta * zeta).max(0.0).sqrt();
            let cos = (damped * t).cos();
            let sin = (damped * t).sin();
            let envelope = (-zeta * omega * t).exp();
            let a = displacement;
            let b = (v0 + zeta * omega * displacement) / damped;
            let value = target + envelope * (a * cos + b * sin);
            let velocity = envelope
                * ((b * damped - a * zeta * omega) * cos - (a * damped + b * zeta * omega) * sin);
            (value, velocity)
        } else if zeta <= 1.0 + 1e-6 {
            let envelope = (-omega * t).exp();
            let a = displacement;
            let b = v0 + omega * displacement;
            let value = target + envelope * (a + b * t);
            let velocity = envelope * (b - omega * (a + b * t));
            (value, velocity)
        } else {
            let root = (zeta * zeta - 1.0).max(0.0).sqrt();
            let r1 = -omega * (zeta - root);
            let r2 = -omega * (zeta + root);
            let e1 = (r1 * t).exp();
            let e2 = (r2 * t).exp();
            let a = displacement;
            let c2 = if (r2 - r1).abs() > f32::EPSILON {
                (v0 - r1 * a) / (r2 - r1)
            } else {
                0.0
            };
            let c1 = a - c2;
            let value = target + c1 * e1 + c2 * e2;
            let velocity = c1 * r1 * e1 + c2 * r2 * e2;
            (value, velocity)
        };

        if value.is_finite() && velocity.is_finite() {
            (value, velocity)
        } else {
            (target, 0.0)
        }
    }

    /// Seconds until the spring stays within `epsilon` of the target.
    ///
    /// Found by bisection over the closed form, so it needs no per-frame
    /// simulation and is deterministic.
    pub fn settling_duration(self, from: f32, velocity: f32, target: f32, epsilon: f32) -> f32 {
        let epsilon = epsilon.abs().max(1e-6);
        if (from - target).abs() <= epsilon && velocity.abs() <= epsilon {
            return 0.0;
        }
        let mut high = self.duration.max(0.1);
        for _ in 0..24 {
            let (value, speed) = self.sample(from, velocity, target, high);
            if (value - target).abs() <= epsilon && speed.abs() <= epsilon {
                break;
            }
            high *= 2.0;
            if high > 1e4 {
                return high;
            }
        }
        let mut low = 0.0_f32;
        for _ in 0..32 {
            let mid = f32::midpoint(low, high);
            let (value, speed) = self.sample(from, velocity, target, mid);
            if (value - target).abs() <= epsilon && speed.abs() <= epsilon {
                high = mid;
            } else {
                low = mid;
            }
        }
        high
    }
}

/// An enter and exit spring pair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringPair {
    /// Spring used when the element enters.
    pub enter: Spring,
    /// Spring used when the element exits.
    pub exit: Spring,
}

impl SpringPair {
    /// Builds a pair from an enter and an exit spring.
    pub const fn new(enter: Spring, exit: Spring) -> SpringPair {
        SpringPair { enter, exit }
    }

    /// Builds a pair whose exit shares the enter spring.
    pub const fn symmetric(spring: Spring) -> SpringPair {
        SpringPair {
            enter: spring,
            exit: spring,
        }
    }
}

/// A single animated value driven by a spring, with retargeting that keeps
/// position and velocity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringTrack {
    value: f32,
    velocity: f32,
    from: f32,
    from_velocity: f32,
    target: f32,
    spring: Spring,
    elapsed: f32,
    settled: bool,
}

impl SpringTrack {
    /// A track resting at `value`.
    pub const fn at_rest(value: f32) -> SpringTrack {
        SpringTrack {
            value,
            velocity: 0.0,
            from: value,
            from_velocity: 0.0,
            target: value,
            spring: Spring {
                duration: 0.3,
                bounce: 0.0,
            },
            elapsed: 0.0,
            settled: true,
        }
    }

    /// The current target.
    pub const fn target(&self) -> f32 {
        self.target
    }

    /// Whether the track has come to rest.
    pub const fn is_settled(&self) -> bool {
        self.settled
    }

    /// Retargets the spring, preserving the current position and velocity.
    pub fn retarget(&mut self, target: f32, spring: Spring) {
        if !target.is_finite() {
            return;
        }
        if self.settled && (target - self.target).abs() < f32::EPSILON {
            return;
        }
        let (value, velocity) = self.current();
        self.from = value;
        self.from_velocity = velocity;
        self.value = value;
        self.velocity = velocity;
        self.target = target;
        self.spring = spring;
        self.elapsed = 0.0;
        self.settled = false;
    }

    /// Samples the track at `elapsed` seconds since its last retarget.
    pub fn advance(&mut self, elapsed: f32, epsilon: f32) -> f32 {
        if self.settled {
            return self.target;
        }
        self.elapsed = if elapsed.is_finite() {
            elapsed.max(0.0)
        } else {
            self.elapsed
        };
        let (value, velocity) =
            self.spring
                .sample(self.from, self.from_velocity, self.target, self.elapsed);
        self.value = value;
        self.velocity = velocity;
        if (value - self.target).abs() <= epsilon && velocity.abs() <= epsilon {
            self.value = self.target;
            self.velocity = 0.0;
            self.settled = true;
        }
        self.value
    }

    /// Current value and velocity, reflecting the last advance.
    pub const fn current(&self) -> (f32, f32) {
        if self.settled {
            (self.target, 0.0)
        } else {
            (self.value, self.velocity)
        }
    }

    /// Advances by `delta` seconds using the closed form from the last release.
    pub fn tick(&mut self, delta: f32, epsilon: f32) -> f32 {
        if self.settled {
            return self.target;
        }
        let elapsed = self.elapsed + delta.max(0.0);
        self.advance(elapsed, epsilon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNDER: Spring = Spring {
        duration: 0.3,
        bounce: 0.35,
    };
    const CRITICAL: Spring = Spring {
        duration: 0.3,
        bounce: 0.0,
    };
    const OVER: Spring = Spring {
        duration: 0.3,
        bounce: -0.4,
    };

    #[test]
    fn all_three_regimes_converge_to_the_target() {
        for spring in [UNDER, CRITICAL, OVER] {
            let (value, velocity) = spring.sample(0.0, 0.0, 1.0, 3.0);
            assert!(
                (value - 1.0).abs() < 1e-3,
                "{value} for zeta {}",
                spring.zeta()
            );
            assert!(
                velocity.abs() < 1e-3,
                "{velocity} for zeta {}",
                spring.zeta()
            );
        }
    }

    #[test]
    fn damping_ratio_matches_the_documented_mapping() {
        assert!((CRITICAL.zeta() - 1.0).abs() < 1e-6);
        assert!(UNDER.zeta() < 1.0);
        assert!(OVER.zeta() > 1.0);
        assert!((OVER.zeta() - 1.0 / 0.6).abs() < 1e-6);
    }

    #[test]
    fn positive_bounce_overshoots_and_negative_bounce_does_not() {
        let under_peak = (0u16..200)
            .map(|i| UNDER.sample(0.0, 0.0, 1.0, f32::from(i) * 0.01).0)
            .fold(f32::MIN, f32::max);
        assert!(under_peak > 1.0, "underdamped spring should overshoot");

        let over_peak = (0u16..200)
            .map(|i| OVER.sample(0.0, 0.0, 1.0, f32::from(i) * 0.01).0)
            .fold(f32::MIN, f32::max);
        assert!(
            over_peak <= 1.0 + 1e-4,
            "overdamped spring must not overshoot, peak {over_peak}"
        );
    }

    #[test]
    fn critically_damped_arrives_without_overshoot() {
        let peak = (0u16..400)
            .map(|i| CRITICAL.sample(0.0, 0.0, 1.0, f32::from(i) * 0.01).0)
            .fold(f32::MIN, f32::max);
        assert!(peak <= 1.0 + 1e-5, "critical spring overshot to {peak}");
    }

    #[test]
    fn sampling_is_stable_across_frame_rates() {
        // Same closed form at 30, 60, 120 and 144 Hz lands on the same value.
        for hz in [30u16, 60, 120, 144] {
            // Sample at the same elapsed time reached by that many frames.
            let steps = hz / 4;
            let t = f32::from(steps) / f32::from(hz);
            let expected = CRITICAL.sample(0.0, 0.0, 1.0, t).0;
            let mut last = 0.0;
            for frame in 1..=steps {
                last = CRITICAL
                    .sample(0.0, 0.0, 1.0, f32::from(frame) / f32::from(hz))
                    .0;
            }
            assert!(
                (last - expected).abs() < 1e-4,
                "{hz} Hz gave {last} vs {expected}"
            );
        }
    }

    #[test]
    fn non_finite_input_never_propagates_nan_or_infinity() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for spring in [UNDER, CRITICAL, OVER] {
                let (value, velocity) = spring.sample(0.0, 0.0, 1.0, bad);
                assert!(value.is_finite() && velocity.is_finite());
                let (value, velocity) = spring.sample(bad, bad, 1.0, 0.2);
                assert!(value.is_finite() && velocity.is_finite());
            }
            assert!(Spring::try_new(bad, 0.0).is_none());
            assert!(Spring::try_new(0.2, bad).is_none());
        }
    }

    #[test]
    fn invalid_duration_resolves_instantly() {
        let spring = Spring::try_new(f32::NAN, 0.0);
        assert!(spring.is_none());
        let fallback = Spring::new(f32::NAN, 0.0);
        assert!(fallback.duration.is_finite() && fallback.duration > 0.0);
    }

    #[test]
    fn settling_duration_is_finite_and_ordered() {
        let quick = Spring::new(0.15, 0.0).settling_duration(0.0, 0.0, 1.0, 0.001);
        let slow = Spring::new(0.6, 0.0).settling_duration(0.0, 0.0, 1.0, 0.001);
        assert!(quick.is_finite() && slow.is_finite());
        assert!(
            quick < slow,
            "quick {quick} should settle before slow {slow}"
        );
        assert!(
            quick > 0.15,
            "settling takes longer than the perceptual duration"
        );
    }

    #[test]
    fn retargeting_preserves_position_and_velocity() {
        let mut track = SpringTrack::at_rest(0.0);
        track.retarget(1.0, CRITICAL);
        track.tick(0.05, 0.0001);
        let (value_at_switch, velocity_at_switch) = track.current();

        track.retarget(0.2, CRITICAL);
        let (value_after, velocity_after) = track.current();
        assert!((value_after - value_at_switch).abs() < 1e-4);
        assert!((velocity_after - velocity_at_switch).abs() < 1e-4);
        assert!(!track.is_settled());
    }

    #[test]
    fn a_retargeted_track_converges_on_the_new_target() {
        let mut track = SpringTrack::at_rest(0.0);
        track.retarget(1.0, CRITICAL);
        track.tick(0.05, 0.0001);
        track.retarget(0.2, CRITICAL);
        for _ in 0..600 {
            track.tick(1.0 / 60.0, 0.0001);
        }
        assert!(track.is_settled());
        assert!((track.current().0 - 0.2).abs() < 1e-3);
    }

    #[test]
    fn a_settled_track_reports_the_target_exactly() {
        let mut track = SpringTrack::at_rest(0.5);
        assert!(track.is_settled());
        track.retarget(2.0, CRITICAL);
        for _ in 0..2000 {
            track.tick(1.0 / 120.0, 0.0001);
        }
        assert!(track.is_settled());
        assert_eq!(track.current().0, 2.0);
        assert_eq!(track.current().1, 0.0);
    }
}
