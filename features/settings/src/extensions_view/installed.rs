//! Installed plugins tab: local/Git install form and plugin list.

use crate::settings_view::SettingsView;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::PluginSource;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(super) fn render_installed_plugins_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;

        let on_local = self.extensions.on_install_local.clone();
        let on_git = self.extensions.on_install_git.clone();
        let local_plugins: Vec<_> = self
            .extensions
            .plugins
            .iter()
            .filter(|p| !matches!(p.source, PluginSource::OpenAiMarketplace { .. }))
            .collect();

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child("Install from Local Folder or Git Repository"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.extensions.install_source_input)),
                            )
                            .child(
                                div()
                                    .id("ext-install-src-btn")
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Install")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let raw = this
                                            .extensions
                                            .install_source_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if raw.is_empty() {
                                            this.extensions.status_msg = Some(
                                                "Enter a local plugin directory or Git URL."
                                                    .to_owned(),
                                            );
                                            cx.notify();
                                            return;
                                        }
                                        this.extensions
                                            .install_source_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        let is_git = raw.starts_with("https://")
                                            || raw.starts_with("http://")
                                            || raw.starts_with("git@");
                                        let cb = if is_git {
                                            on_git.clone()
                                        } else {
                                            on_local.clone()
                                        };
                                        if let Some(cb) = cb {
                                            window.defer(cx, move |window, cx| {
                                                cb(&raw, window, cx);
                                            });
                                        }
                                    })),
                            ),
                    ),
            )
            .children(
                local_plugins
                    .into_iter()
                    .map(|plugin| self.render_plugin_card(plugin, cx)),
            )
    }
}
