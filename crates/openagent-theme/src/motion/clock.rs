//! Monotonic animation clock with a large-delta clamp.
//!
//! Callers pass an absolute time in seconds from one monotonic source. The
//! clock turns that into a clamped delta, so closed-form sampling and delta
//! clamping always agree on the same time base.

/// Largest frame delta the animator will advance, in seconds.
///
/// A stalled or backgrounded window clamps to this and resumes from the
/// clamped state instead of jumping to real time.
pub const MAX_DELTA: f64 = 0.1;

/// Turns absolute timestamps into clamped deltas.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    last: Option<f64>,
    elapsed: f64,
}

impl Clock {
    /// Creates a clock with no previous sample.
    pub const fn new() -> Clock {
        Clock {
            last: None,
            elapsed: 0.0,
        }
    }

    /// Advances the clock to `now_seconds` and returns the clamped delta in seconds.
    ///
    /// The first call returns zero. Non-finite or backwards timestamps also
    /// return zero and leave the clock where it was.
    pub fn tick(&mut self, now_seconds: f64) -> f32 {
        if !now_seconds.is_finite() {
            return 0.0;
        }
        let Some(last) = self.last else {
            self.last = Some(now_seconds);
            return 0.0;
        };
        if now_seconds <= last {
            return 0.0;
        }
        let delta = (now_seconds - last).min(MAX_DELTA);
        self.last = Some(now_seconds);
        self.elapsed += delta;
        #[allow(clippy::cast_possible_truncation)]
        let delta = delta as f32;
        delta
    }

    /// Total clamped time this clock has advanced, in seconds.
    pub const fn elapsed(&self) -> f64 {
        self.elapsed
    }

    /// Resets the clock so the next tick starts fresh.
    pub fn reset(&mut self) {
        self.last = None;
        self.elapsed = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_tick_returns_zero() {
        let mut clock = Clock::new();
        assert_eq!(clock.tick(10.0), 0.0);
        assert!((clock.tick(10.016) - 0.016).abs() < 1e-6);
    }

    #[test]
    fn a_large_delta_clamps_and_resumes_from_the_clamped_state() {
        let mut clock = Clock::new();
        clock.tick(0.0);
        // A two second stall clamps to the maximum delta.
        let delta = clock.tick(2.0);
        assert!((f64::from(delta) - MAX_DELTA).abs() < 1e-6);
        assert!((clock.elapsed() - MAX_DELTA).abs() < 1e-9);
        // The next normal frame advances by its real delta.
        let next = clock.tick(2.016);
        assert!((next - 0.016).abs() < 1e-6);
    }

    #[test]
    fn a_backwards_or_non_finite_timestamp_is_ignored() {
        let mut clock = Clock::new();
        clock.tick(1.0);
        assert_eq!(clock.tick(0.5), 0.0);
        assert_eq!(clock.tick(f64::NAN), 0.0);
        assert_eq!(clock.tick(f64::INFINITY), 0.0);
        assert!((clock.tick(1.016) - 0.016).abs() < 1e-6);
    }

    #[test]
    fn every_common_refresh_rate_advances_the_expected_amount() {
        for hz in [30u32, 60, 120, 144] {
            let mut clock = Clock::new();
            let step = 1.0 / f64::from(hz);
            clock.tick(0.0);
            let mut total = 0.0f64;
            for frame in 1..=hz {
                total += f64::from(clock.tick(f64::from(frame) * step));
            }
            assert!((total - 1.0).abs() < 0.01, "{hz} Hz advanced {total}");
        }
    }
}
