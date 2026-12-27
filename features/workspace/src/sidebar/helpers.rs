//! Shared callback aliases, palette snapshot, time formatting, and small button helpers.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, CursorStyle, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_protocol::{SessionId, WorkspaceId};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) type SessionCallback = Rc<dyn Fn(&SessionId, &mut Window, &mut App)>;
pub(super) type SessionRenameCallback = Rc<dyn Fn(&SessionId, &str, &mut Window, &mut App)>;
pub(super) type WorkspaceCallback = Rc<dyn Fn(&WorkspaceId, &mut Window, &mut App)>;
pub(super) type SimpleCallback = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy)]
pub(super) struct SidebarColors {
    pub(super) fg: Hsla,
    pub(super) muted_fg: Hsla,
    pub(super) border: Hsla,
    pub(super) bg: Hsla,
    pub(super) hover_bg: Hsla,
    pub(super) active_bg: Hsla,
    pub(super) primary: Hsla,
    pub(super) primary_fg: Hsla,
    pub(super) success: Hsla,
    pub(super) warning: Hsla,
    pub(super) info: Hsla,
    pub(super) danger: Hsla,
}

pub(super) fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

pub(super) fn format_relative_time(updated_at_ms: u64, now_ms: u64) -> String {
    if updated_at_ms == 0 || now_ms <= updated_at_ms {
        return "now".to_owned();
    }
    let secs = (now_ms - updated_at_ms) / 1000;
    if secs < 60 {
        "now".to_owned()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

pub(super) fn action_icon_btn(
    id: ElementId,
    icon: IconName,
    color: Hsla,
    hover_color: Hsla,
    hover_bg: Hsla,
    on_click: SimpleCallback,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(19.))
        .rounded(px(4.))
        .flex_shrink_0()
        .cursor(CursorStyle::PointingHand)
        .text_color(color)
        .hover(move |s| s.bg(hover_bg).text_color(hover_color))
        .child(Icon::new(icon).size(px(11.5)))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
}

pub(super) fn nav_row(
    id: impl Into<ElementId>,
    icon: IconName,
    icon_color: Hsla,
    label: &'static str,
    active: bool,
    colors: SidebarColors,
    on_click: Option<SimpleCallback>,
) -> impl IntoElement {
    h_flex()
        .id(id.into())
        .w_full()
        .h(px(30.))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(px(8.))
        .cursor(CursorStyle::PointingHand)
        .when(active, |r| r.bg(colors.active_bg).text_color(colors.fg))
        .when(!active, |r| r.text_color(colors.fg))
        .hover(move |s| s.bg(colors.active_bg))
        .child(
            Icon::new(icon)
                .size(px(14.5))
                .flex_shrink_0()
                .text_color(icon_color),
        )
        .child(
            div()
                .typography(TypeRole::ChatMessage)
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .child(label),
        )
        .on_click(move |_, window, cx| {
            if let Some(cb) = &on_click {
                cb(window, cx);
            }
        })
}
