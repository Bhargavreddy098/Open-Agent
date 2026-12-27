//! Sidebar top chrome: brand header, search box, primary navigation, and Local/Cloud toggle.

use super::SidebarView;
use super::helpers::{SidebarColors, SimpleCallback, nav_row};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::ExecutionEnv;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{card_shadow, openagent_mark};

impl SidebarView {
    pub(super) fn render_header(
        colors: SidebarColors,
        on_settings_brand: Option<SimpleCallback>,
        on_toggle_sidebar: Option<SimpleCallback>,
    ) -> impl IntoElement {
        h_flex()
            .px_1()
            .justify_between()
            .items_center()
            .child(
                h_flex()
                    .id("sidebar-brand-menu")
                    .gap_2()
                    .px_1()
                    .py_1()
                    .items_center()
                    .rounded(px(8.))
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(colors.active_bg))
                    .child(
                        div()
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .bg(colors.primary)
                            .child(openagent_mark(px(12.), colors.primary_fg)),
                    )
                    .child(
                        div()
                            .typography(TypeRole::ChatMessage)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.fg)
                            .child("openagent"),
                    )
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(12.5))
                            .text_color(colors.muted_fg),
                    )
                    .on_click(move |_, window, cx| {
                        if let Some(cb) = &on_settings_brand {
                            cb(window, cx);
                        }
                    }),
            )
            .child(
                div()
                    .id("sidebar-collapse-btn")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(px(8.))
                    .cursor(CursorStyle::PointingHand)
                    .text_color(colors.muted_fg)
                    .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                    .child(Icon::new(IconName::PanelLeft).size(px(15.)))
                    .on_click(move |_, window, cx| {
                        if let Some(cb) = &on_toggle_sidebar {
                            cb(window, cx);
                        }
                    }),
            )
    }

    pub(super) fn render_search_box(
        &self,
        colors: SidebarColors,
        on_palette: Option<SimpleCallback>,
    ) -> impl IntoElement {
        let kbd_hint = if cfg!(target_os = "macos") {
            "⌘K"
        } else {
            "Ctrl+K"
        };

        h_flex()
            .mx_0p5()
            .h(px(32.))
            .px_2()
            .gap_2()
            .items_center()
            .rounded(px(8.))
            .bg(colors.bg)
            .border_1()
            .border_color(colors.border)
            .child(
                Icon::new(IconName::Search)
                    .size(px(14.))
                    .text_color(colors.muted_fg),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.search_input).appearance(false)),
            )
            .child(
                div()
                    .id("sidebar-search-shortcut")
                    .px_1()
                    .py_0p5()
                    .rounded(px(6.))
                    .bg(colors.hover_bg)
                    .typography(TypeRole::Metadata)
                    .text_color(colors.muted_fg)
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                    .child(kbd_hint)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        if let Some(cb) = &on_palette {
                            cb(window, cx);
                        }
                    }),
            )
    }

    pub(super) fn render_primary_nav(
        &self,
        colors: SidebarColors,
        on_new: Option<SimpleCallback>,
        on_folder: Option<SimpleCallback>,
        on_integrations: Option<SimpleCallback>,
    ) -> impl IntoElement {
        v_flex()
            .gap_0p5()
            .child(nav_row(
                "sidebar-new-session",
                IconName::Plus,
                colors.muted_fg,
                "New chat",
                self.active_session.is_none(),
                colors,
                on_new,
            ))
            .child(nav_row(
                "sidebar-nav-folders",
                IconName::Folder,
                colors.info,
                "Folders",
                false,
                colors,
                on_folder,
            ))
            .child(nav_row(
                "sidebar-nav-integrations",
                IconName::LayoutGrid,
                colors.muted_fg,
                "Integrations",
                false,
                colors,
                on_integrations,
            ))
    }

    pub(super) fn render_env_toggle(
        is_cloud: bool,
        colors: SidebarColors,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .w_full()
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(colors.active_bg)
            .child(
                h_flex()
                    .id("sidebar-env-local")
                    .flex_1()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor(CursorStyle::PointingHand)
                    .when(!is_cloud, |el| {
                        el.bg(colors.bg).shadow(card_shadow()).text_color(colors.fg)
                    })
                    .when(is_cloud, |el| el.text_color(colors.muted_fg))
                    .child(
                        Icon::new(IconName::Laptop)
                            .size(px(13.))
                            .text_color(colors.success),
                    )
                    .child(
                        div()
                            .typography(TypeRole::Navigation)
                            .font_weight(FontWeight::MEDIUM)
                            .child("Local"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.env_filter = ExecutionEnv::Local;
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .id("sidebar-env-cloud")
                    .flex_1()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor(CursorStyle::PointingHand)
                    .when(is_cloud, |el| {
                        el.bg(colors.bg).shadow(card_shadow()).text_color(colors.fg)
                    })
                    .when(!is_cloud, |el| el.text_color(colors.muted_fg))
                    .child(
                        Icon::new(IconName::Cloud)
                            .size(px(13.))
                            .text_color(colors.info),
                    )
                    .child(
                        div()
                            .typography(TypeRole::Navigation)
                            .font_weight(FontWeight::MEDIUM)
                            .child("Cloud"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.env_filter = ExecutionEnv::Cloud;
                        cx.notify();
                    })),
            )
    }
}
