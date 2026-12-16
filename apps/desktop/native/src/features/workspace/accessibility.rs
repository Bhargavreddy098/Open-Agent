//! Contrast contract for the shell's semantic tokens.
//!
//! GPUI Kit's neutral theme is tuned for looks, not for WCAG. The shell paints
//! state text (`success`, `warning`, `danger`), secondary copy
//! (`muted_foreground`), control boundaries (`input`) and the focus indicator
//! (`ring`) with those tokens, so before the first frame the app raises each of
//! them to the smallest change that meets its contrast floor. `foreground`,
//! `background`, `muted`, `primary` and `primary_foreground` already pass and
//! are left alone.

use gpui_kit::component::Theme;
use gpui_kit::{Hsla, Rgba};

/// WCAG 2.2 SC 1.4.3 minimum contrast for body text (AA).
pub const TEXT_MIN: f32 = 4.5;

/// WCAG 2.2 SC 1.4.11 minimum contrast for focus indicators and the visual
/// boundary of a user-interface control.
pub const BOUNDARY_MIN: f32 = 3.0;

/// Lightness step used while searching for the nearest passing colour.
const LIGHTNESS_STEP: f32 = 0.005;

/// WCAG 2.2 contrast ratio between `foreground` and `background`.
///
/// `foreground` is composited over `background` first, so a translucent token
/// cannot report a ratio it does not achieve on screen.
pub fn contrast_ratio(foreground: Hsla, background: Hsla) -> f32 {
    let background = background.to_rgb();
    let foreground = foreground.to_rgb();
    let alpha = foreground.a.clamp(0.0, 1.0);
    let blended = Rgba {
        r: foreground.r * alpha + background.r * (1.0 - alpha),
        g: foreground.g * alpha + background.g * (1.0 - alpha),
        b: foreground.b * alpha + background.b * (1.0 - alpha),
        a: 1.0,
    };
    let first = relative_luminance(blended);
    let second = relative_luminance(background);
    let lighter = first.max(second);
    let darker = first.min(second);
    (lighter + 0.05) / (darker + 0.05)
}

/// WCAG relative luminance of an opaque colour.
fn relative_luminance(color: Rgba) -> f32 {
    fn channel(value: f32) -> f32 {
        if value <= 0.039_28 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// Returns the nearest colour to `color` that reaches `target` on every
/// background in `surfaces`.
///
/// Only lightness moves: hue and saturation are preserved, so a raised token
/// still reads as the same colour, and the adjustment stops at the first
/// passing step instead of overshooting.
fn at_least(color: Hsla, surfaces: &[Hsla], target: f32) -> Hsla {
    let passes = |candidate: Hsla| {
        surfaces
            .iter()
            .all(|surface| contrast_ratio(candidate, *surface) >= target)
    };
    if passes(color) {
        return color;
    }

    // Move away from the surfaces: darker on light surfaces, lighter on dark.
    let average = surfaces.iter().map(|surface| surface.l).sum::<f32>() / surfaces.len() as f32;
    let step = if average > 0.5 {
        -LIGHTNESS_STEP
    } else {
        LIGHTNESS_STEP
    };

    let mut lightness = color.l;
    while (0.0..=1.0).contains(&(lightness + step)) {
        lightness += step;
        let candidate = Hsla {
            h: color.h,
            s: color.s,
            l: lightness,
            a: color.a,
        };
        if passes(candidate) {
            return candidate;
        }
    }
    color
}

/// Raises every token the shell paints text or boundaries with to its floor.
pub fn apply_accessible_tokens(theme: &mut Theme) {
    let surfaces = [theme.background, theme.muted];

    theme.muted_foreground = at_least(theme.muted_foreground, &surfaces, TEXT_MIN);
    theme.danger = at_least(theme.danger, &surfaces, TEXT_MIN);
    theme.success = at_least(theme.success, &surfaces, TEXT_MIN);
    theme.warning = at_least(theme.warning, &surfaces, TEXT_MIN);
    theme.ring = at_least(theme.ring, &surfaces, BOUNDARY_MIN);
    theme.input = at_least(theme.input, &surfaces, BOUNDARY_MIN);
}

/// Every token pair the shell relies on, as `(label, token, surface, floor)`.
///
/// `border` is deliberately absent: it is used only for decorative dividers and
/// card outlines, never as the sole boundary of a control, so SC 1.4.11 does
/// not apply. Controls use `input` and the focus indicator uses `ring`.
pub fn audited_pairs(theme: &Theme) -> Vec<(&'static str, Hsla, Hsla, f32)> {
    vec![
        (
            "foreground on background",
            theme.foreground,
            theme.background,
            TEXT_MIN,
        ),
        (
            "foreground on muted row",
            theme.foreground,
            theme.muted,
            TEXT_MIN,
        ),
        (
            "muted_foreground on background",
            theme.muted_foreground,
            theme.background,
            TEXT_MIN,
        ),
        (
            "muted_foreground on muted row",
            theme.muted_foreground,
            theme.muted,
            TEXT_MIN,
        ),
        (
            "danger text on background",
            theme.danger,
            theme.background,
            TEXT_MIN,
        ),
        (
            "danger text on muted row",
            theme.danger,
            theme.muted,
            TEXT_MIN,
        ),
        (
            "success text on background",
            theme.success,
            theme.background,
            TEXT_MIN,
        ),
        (
            "success text on muted row",
            theme.success,
            theme.muted,
            TEXT_MIN,
        ),
        (
            "warning text on background",
            theme.warning,
            theme.background,
            TEXT_MIN,
        ),
        (
            "warning text on muted row",
            theme.warning,
            theme.muted,
            TEXT_MIN,
        ),
        (
            "primary_foreground on primary",
            theme.primary_foreground,
            theme.primary,
            TEXT_MIN,
        ),
        (
            "input boundary on background",
            theme.input,
            theme.background,
            BOUNDARY_MIN,
        ),
        (
            "input boundary on muted row",
            theme.input,
            theme.muted,
            BOUNDARY_MIN,
        ),
        (
            "focus ring on background",
            theme.ring,
            theme.background,
            BOUNDARY_MIN,
        ),
        (
            "focus ring on muted row",
            theme.ring,
            theme.muted,
            BOUNDARY_MIN,
        ),
    ]
}
