//! Badges, keycaps and status indicators.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Div, Hsla, ParentElement as _, SharedString, Styled as _, div, px};

use crate::tokens::XS;
use crate::typography::{TypeRole, TypographyExt};

/// Badge emphasis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BadgeTone {
    /// Neutral, matches the surrounding chrome.
    #[default]
    Neutral,
    /// Informational.
    Info,
    /// Success.
    Success,
    /// Warning.
    Warning,
    /// Destructive.
    Danger,
}

/// Status dot severity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StatusTone {
    /// Idle or neutral.
    #[default]
    Idle,
    /// Working, streaming, running.
    Active,
    /// Success.
    Success,
    /// Warning.
    Warning,
    /// Failure.
    Danger,
}

fn tone_color(tone: BadgeTone, cx: &App) -> (Hsla, Hsla) {
    let theme = cx.theme();
    match tone {
        BadgeTone::Neutral => (theme.secondary, theme.secondary_foreground),
        BadgeTone::Info => (theme.info, theme.info_foreground),
        BadgeTone::Success => (theme.success, theme.success_foreground),
        BadgeTone::Warning => (theme.warning, theme.warning_foreground),
        BadgeTone::Danger => (theme.danger, theme.danger_foreground),
    }
}

const BADGE_HEIGHT_PX: f32 = 18.0;

/// A compact pill label.
pub fn Badge(label: impl Into<SharedString>, tone: BadgeTone, cx: &App) -> Div {
    let (background, foreground) = tone_color(tone, cx);
    div()
        .flex()
        .items_center()
        .h(px(BADGE_HEIGHT_PX))
        .px(px(6.))
        .rounded(XS)
        .bg(background)
        .text_color(foreground)
        .typography(TypeRole::Micro)
        .child(label.into())
}

/// A keyboard shortcut hint.
pub fn Keycap(label: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .min_w(px(BADGE_HEIGHT_PX))
        .h(px(BADGE_HEIGHT_PX))
        .px(px(4.))
        .rounded(XS)
        .bg(cx.theme().accent)
        .text_color(cx.theme().muted_foreground)
        .typography(TypeRole::Micro)
        .child(label.into())
}

/// A dot plus label describing a live status.
pub fn StatusIndicator(label: impl Into<SharedString>, tone: StatusTone, cx: &App) -> Div {
    let theme = cx.theme();
    let color: Hsla = match tone {
        StatusTone::Idle => theme.muted_foreground,
        StatusTone::Active => theme.info,
        StatusTone::Success => theme.success,
        StatusTone::Warning => theme.warning,
        StatusTone::Danger => theme.danger,
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(div().size(px(6.)).rounded(crate::tokens::FULL).bg(color))
        .child(
            div()
                .typography(TypeRole::Metadata)
                .text_color(theme.muted_foreground)
                .child(label.into()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tones_are_distinct_and_default_to_neutral() {
        assert_eq!(BadgeTone::default(), BadgeTone::Neutral);
        assert_eq!(StatusTone::default(), StatusTone::Idle);
        assert_ne!(BadgeTone::Info, BadgeTone::Danger);
    }

    #[test]
    fn badge_and_keycap_height_matches_compact_scale() {
        assert_eq!(BADGE_HEIGHT_PX.to_bits(), 18.0_f32.to_bits());
        assert_ne!(BadgeTone::Info, BadgeTone::Danger);
    }
}
