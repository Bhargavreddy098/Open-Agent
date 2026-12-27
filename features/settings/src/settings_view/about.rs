use super::{SHORTCUTS, SettingsView};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{Context, FontWeight, IntoElement, ParentElement as _, Styled as _, div, px};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(super) fn render_shortcuts_section(cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let bg = card_surface(cx);

        v_flex()
            .gap_5()
            .child(Self::section_header("Keyboard shortcuts", None, cx))
            .child(
                v_flex()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .children(SHORTCUTS.iter().map(|(keys, desc)| {
                        h_flex()
                            .px_4()
                            .py_2p5()
                            .justify_between()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child(*desc),
                            )
                            .child(
                                div()
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(muted)
                                    .typography(TypeRole::Metadata)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(*keys),
                            )
                    })),
            )
    }

    pub(super) fn render_about_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);

        v_flex()
            .gap_5()
            .child(Self::section_header("About", None, cx))
            .child(
                v_flex()
                    .p_4()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .text_color(fg)
                            .child(format!("App Version: {}", self.app_version)),
                    )
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .text_color(muted_fg)
                            .child(format!("Local Conversation Store: {}", self.db_path)),
                    )
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .text_color(muted_fg)
                            .child(if self.keychain_active {
                                "API Key Storage: OS keychain"
                            } else {
                                "API Key Storage: In-memory only (OS keychain unavailable)"
                            }),
                    )
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .text_color(muted_fg)
                            .child(self.credential_warning.clone().unwrap_or_default()),
                    ),
            )
    }
}
