//! Buttons: one tonal contract, three sizes, four variants.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, CursorStyle, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div,
};

use super::ControlSize;
use crate::tokens::{HAIRLINE, MD, SM};
use crate::typography::{TypeRole, TypographyExt};

/// Button emphasis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ButtonVariant {
    /// Solid primary action.
    #[default]
    Primary,
    /// Quiet secondary action on an elevated surface.
    Secondary,
    /// Borderless hover-only action.
    Ghost,
    /// Outlined surface action.
    Outline,
    /// Destructive action.
    Destructive,
}

/// Resolved colours for a variant.
struct Palette {
    background: Hsla,
    hover: Hsla,
    foreground: Hsla,
}

fn palette(variant: ButtonVariant, cx: &App) -> Palette {
    let theme = cx.theme();
    match variant {
        ButtonVariant::Primary => Palette {
            background: theme.primary,
            hover: theme.colors.primary_hover,
            foreground: theme.primary_foreground,
        },
        ButtonVariant::Secondary => Palette {
            background: theme.secondary,
            hover: theme.colors.secondary_hover,
            foreground: theme.secondary_foreground,
        },
        ButtonVariant::Ghost => Palette {
            background: gpui_kit::transparent_black(),
            hover: theme.list_hover,
            foreground: theme.foreground,
        },
        ButtonVariant::Outline => Palette {
            background: theme.popover,
            hover: theme.list_hover,
            foreground: theme.foreground,
        },
        ButtonVariant::Destructive => Palette {
            background: theme.danger,
            hover: theme.danger,
            foreground: theme.danger_foreground,
        },
    }
}

fn uses_ring(variant: ButtonVariant) -> bool {
    matches!(variant, ButtonVariant::Destructive | ButtonVariant::Outline)
}

/// Builds a button. Attach `.on_click` at the call site.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    size: ControlSize,
    cx: &App,
) -> Stateful<Div> {
    let palette = palette(variant, cx);
    let label: SharedString = label.into();
    let mut element = div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .gap(px_gap())
        .h(size.height())
        .px(size.padding_x())
        .rounded(MD)
        .typography(TypeRole::Button)
        .text_color(palette.foreground)
        .bg(palette.background)
        .cursor(CursorStyle::PointingHand)
        .hover(move |style| style.bg(palette.hover))
        .active(move |style| style.opacity(0.86));

    if uses_ring(variant) {
        element = element.shadow(super::ring(cx));
    }
    if size == ControlSize::Large {
        element = element.rounded(crate::tokens::LG);
    }
    element.child(label)
}

fn px_gap() -> gpui_kit::Pixels {
    crate::tokens::XS
}

/// Builds a square icon button matching the button contract.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: impl IntoElement,
    variant: ButtonVariant,
    size: ControlSize,
    cx: &App,
) -> Stateful<Div> {
    let palette = palette(variant, cx);
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .size(size.height())
        .rounded(SM)
        .text_color(palette.foreground)
        .bg(palette.background)
        .cursor(CursorStyle::PointingHand)
        .hover(move |style| style.bg(palette.hover))
        .active(move |style| style.opacity(0.86))
        .border(HAIRLINE)
        .border_color(gpui_kit::transparent_black())
        .child(icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_and_destructive_variants_use_ring() {
        assert!(uses_ring(ButtonVariant::Destructive));
        assert!(uses_ring(ButtonVariant::Outline));
        assert!(!uses_ring(ButtonVariant::Primary));
        assert!(!uses_ring(ButtonVariant::Secondary));
        assert!(!uses_ring(ButtonVariant::Ghost));
        assert_eq!(ButtonVariant::default(), ButtonVariant::Primary);
    }
}
