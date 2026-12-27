//! Cubic-bezier easing presets, unchanged from the previous motion module.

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
        if !t.is_finite() {
            return 0.0;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_pins_both_endpoints() {
        for preset in [
            EasingPreset::Linear,
            EasingPreset::Standard,
            EasingPreset::Enter,
            EasingPreset::Exit,
            EasingPreset::Emphasized,
        ] {
            assert!((preset.ease(0.0)).abs() < 1e-4, "{preset:?} at 0");
            assert!((preset.ease(1.0) - 1.0).abs() < 1e-4, "{preset:?} at 1");
        }
    }

    #[test]
    fn malformed_input_returns_a_finite_value() {
        assert!(EasingPreset::Standard.ease(f32::NAN).is_finite());
        assert!(EasingPreset::Standard.ease(f32::INFINITY).is_finite());
        assert!(EasingPreset::Enter.ease(-5.0).is_finite());
        assert!(EasingPreset::Enter.ease(5.0).is_finite());
    }
}
