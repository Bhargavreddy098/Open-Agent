//! Session column widths and composer geometry, taken from the pinned `OpenCode`
//! audit (`--container-session` and `session-view/composer/view.rs`).

use gpui_kit::{Pixels, px};

/// Default session column width in pixels.
pub const SESSION_DEFAULT: f32 = 744.0;
/// Focused session column width in pixels.
pub const SESSION_FOCUSED: f32 = 488.0;
/// Wide session column width in pixels.
pub const SESSION_WIDE: f32 = 1000.0;

/// Composer corner radius, 10 px.
pub const COMPOSER_RADIUS: Pixels = px(10.0);
/// Composer left padding, 16 px.
pub const COMPOSER_PAD_LEFT: Pixels = px(16.0);
/// Composer right padding, 12 px.
pub const COMPOSER_PAD_RIGHT: Pixels = px(12.0);
/// Composer top padding, 16 px.
pub const COMPOSER_PAD_TOP: Pixels = px(16.0);
/// Composer bottom padding, 8 px.
pub const COMPOSER_PAD_BOTTOM: Pixels = px(8.0);
/// Composer gutter against the viewport edge, 12 px.
pub const COMPOSER_GUTTER: Pixels = px(12.0);
/// Smallest composer input height, one line plus padding.
pub const COMPOSER_MIN_HEIGHT: Pixels = px(48.0);
/// Largest composer input height before it scrolls.
pub const COMPOSER_MAX_HEIGHT: Pixels = px(220.0);

/// How wide the session column should be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SessionWidth {
    /// Focused reading, 488 px.
    Focused,
    /// The default session column, 744 px.
    #[default]
    Default,
    /// Wide sessions, 1000 px.
    Wide,
}

impl SessionWidth {
    /// The unconstrained width for this setting.
    /// The next mode in the cycle Default `->` Focused `->` Wide `->` Default.
    #[must_use]
    pub const fn next(self) -> SessionWidth {
        match self {
            SessionWidth::Default => SessionWidth::Focused,
            SessionWidth::Focused => SessionWidth::Wide,
            SessionWidth::Wide => SessionWidth::Default,
        }
    }

    /// Short label for the control.
    pub const fn label(self) -> &'static str {
        match self {
            SessionWidth::Focused => "Focused",
            SessionWidth::Default => "Default",
            SessionWidth::Wide => "Wide",
        }
    }

    /// The unconstrained width for this setting.
    pub const fn width(self) -> f32 {
        match self {
            SessionWidth::Focused => SESSION_FOCUSED,
            SessionWidth::Default => SESSION_DEFAULT,
            SessionWidth::Wide => SESSION_WIDE,
        }
    }
}

/// Resolves the session column width against the available viewport width.
///
/// The column never exceeds the available space minus the gutter on both
/// sides, so narrow windows shrink the column instead of clipping it.
#[allow(clippy::cast_possible_truncation)]
pub fn session_column(width: SessionWidth, available: f64) -> f32 {
    let available = if available.is_finite() && available > 0.0 {
        available as f32
    } else {
        return width.width();
    };
    let gutter = COMPOSER_GUTTER.as_f32() * 2.0;
    width.width().min((available - gutter).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_widths_match_the_audited_values() {
        assert_eq!(SessionWidth::Focused.width(), 488.0);
        assert_eq!(SessionWidth::Default.width(), 744.0);
        assert_eq!(SessionWidth::Wide.width(), 1000.0);
    }

    #[test]
    fn a_wide_viewport_uses_the_requested_width() {
        assert_eq!(session_column(SessionWidth::Default, 1400.0), 744.0);
        assert_eq!(session_column(SessionWidth::Wide, 1400.0), 1000.0);
    }

    #[test]
    fn a_narrow_viewport_shrinks_the_column_instead_of_clipping() {
        assert_eq!(session_column(SessionWidth::Default, 600.0), 576.0);
        assert_eq!(session_column(SessionWidth::Wide, 600.0), 576.0);
    }

    #[test]
    fn the_mode_cycle_returns_to_the_start() {
        let mut mode = SessionWidth::Default;
        for _ in 0..3 {
            mode = mode.next();
        }
        assert_eq!(mode, SessionWidth::Default);
        assert_eq!(SessionWidth::Default.next(), SessionWidth::Focused);
        assert_eq!(SessionWidth::Focused.label(), "Focused");
    }

    #[test]
    fn an_invalid_viewport_falls_back_to_the_requested_width() {
        assert_eq!(session_column(SessionWidth::Default, f64::NAN), 744.0);
    }
}
