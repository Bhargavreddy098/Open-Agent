//! List rows, menus, dropdown triggers and segmented controls.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::v_flex;
use gpui_kit::{
    App, CursorStyle, Div, ElementId, Hsla, InteractiveElement as _, ParentElement as _,
    SharedString, Stateful, Styled as _, div, px,
};

use crate::elevated_shadow;
use crate::tokens::SM;
use crate::typography::{TypeRole, TypographyExt};

/// Elevated menu surface.
pub fn menu_surface(cx: &App) -> Div {
    v_flex()
        .rounded(SM)
        .bg(cx.theme().popover)
        .shadow(elevated_shadow(cx))
        .overflow_hidden()
}

/// A dropdown trigger surface.
pub fn dropdown_trigger(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let foreground = cx.theme().foreground;
    let secondary = cx.theme().muted_foreground;
    let hover = cx.theme().list_hover;
    let surface = cx.theme().popover;
    let ring = super::hairline_shadow(cx);
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .h(px(32.))
        .px(px(10.))
        .rounded(SM)
        .bg(surface)
        .shadow(ring)
        .typography(TypeRole::Input)
        .text_color(secondary)
        .hover(move |style| style.bg(hover).text_color(foreground))
}

/// A dropdown menu row.
pub fn menu_item(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let foreground = cx.theme().foreground;
    let hover = cx.theme().list_hover;
    div()
        .id(id.into())
        .w_full()
        .px(px(8.))
        .py(px(6.))
        .rounded(SM)
        .typography(TypeRole::Input)
        .text_color(foreground)
        .hover(move |style| style.bg(hover))
}

/// A single list row.
pub fn ListRow(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let hover = theme.list_hover;
    let foreground = theme.foreground;
    div()
        .id(id.into())
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(28.))
        .px(px(8.))
        .rounded(SM)
        .typography(TypeRole::Compact)
        .text_color(foreground)
        .bg(if selected {
            theme.list_active
        } else {
            theme.background
        })
        .cursor(CursorStyle::PointingHand)
        .hover(move |style| style.bg(hover))
        .child(label.into())
}

/// One segment of a [`Segmented`] control.
pub struct SegmentedItem {
    /// Visible label.
    pub label: SharedString,
    /// Whether the segment is selected.
    pub selected: bool,
}

impl SegmentedItem {
    /// Builds a segment.
    pub fn new(label: impl Into<SharedString>, selected: bool) -> SegmentedItem {
        SegmentedItem {
            label: label.into(),
            selected,
        }
    }
}

/// A compact segmented selector. Returns a row of segments in order.
pub fn Segmented(items: Vec<SegmentedItem>, cx: &App) -> Div {
    let theme = cx.theme();
    let selected_bg: Hsla = theme.secondary;
    let idle_fg: Hsla = theme.muted_foreground;
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded(SM)
        .bg(theme.accent)
        .children(items.into_iter().map(move |item| {
            let background = if item.selected {
                selected_bg
            } else {
                theme.accent
            };
            div()
                .flex()
                .items_center()
                .justify_center()
                .h(px(24.))
                .px(px(10.))
                .rounded(SM)
                .bg(background)
                .text_color(if item.selected {
                    theme.foreground
                } else {
                    idle_fg
                })
                .typography(TypeRole::Button)
                .child(item.label)
        }))
}
