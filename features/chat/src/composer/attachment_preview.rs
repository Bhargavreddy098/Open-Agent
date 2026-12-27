//! Attachment chip rendering with file-type icons, readable sizes, and removal.

use super::AttachedFile;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::tokens::SM;
use std::path::PathBuf;

/// Renders a full attachment chip: icon, filename (ellipsized), size, and a remove action.
///
/// `on_remove` is wired directly onto the chip's remove icon button.
pub fn attachment_chip(
    id: impl Into<ElementId>,
    att: &AttachedFile,
    cx: &App,
    on_remove: impl Fn(&PathBuf, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let danger = cx.theme().colors.danger;
    let hover_bg = cx.theme().list_hover;
    let mono = cx.theme().mono_font_family.clone();

    let remove_path = att.path().clone();
    let size_label = super::format_bytes(att.size_bytes());
    let (icon, tone) = openagent_theme::file_icon_for(&att.path().display().to_string());

    h_flex()
        .id(id)
        .gap(px(8.))
        .items_center()
        .pl(px(8.))
        .pr(px(10.))
        .py(px(8.))
        .rounded(SM)
        .border_1()
        .border_color(border)
        .bg(cx.theme().muted.opacity(0.65))
        .typography(TypeRole::Compact)
        .text_color(fg)
        .hover(move |s| s.bg(hover_bg))
        .child(Icon::new(icon).size(px(13.)).text_color(tone.color(cx)))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .font_weight(FontWeight::MEDIUM)
                .child(att.name().clone()),
        )
        .child(
            div()
                .font_family(mono)
                .typography(TypeRole::ToolOutput)
                .text_color(muted_fg)
                .child(size_label),
        )
        .child(
            div()
                .p_0p5()
                .rounded(px(4.))
                .text_color(muted_fg)
                .hover(move |s| s.text_color(danger).bg(danger.opacity(0.1)))
                .child(Icon::new(IconName::X).size(px(11.5)))
                .id(ElementId::from(format!(
                    "comp-att-remove-{}",
                    att.path().display()
                )))
                .on_click(move |_, window, cx| {
                    on_remove(&remove_path, window, cx);
                }),
        )
}
