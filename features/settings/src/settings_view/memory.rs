use super::SettingsView;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(super) fn render_memory_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let on_save = self.on_save_memory.clone();
        v_flex()
            .gap_5()
            .child(Self::section_header(
                "Memory (AGENTS.md)",
                Some("Persistent instructions injected into every agent turn: global preferences plus project-specific AGENTS.md."),
                cx,
            ))
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Global memory"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_h(px(90.))
                                    .px_3()
                                    .py_2()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .child(Textarea::new(&self.global_memory_input).appearance(false)),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Project AGENTS.md"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_h(px(120.))
                                    .px_3()
                                    .py_2()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .child(Textarea::new(&self.project_memory_input).appearance(false)),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child(
                                        self.memory_status_msg
                                            .clone()
                                            .unwrap_or_default(),
                                    ),
                            )
                            .child(
                                div()
                                    .id("settings-save-memory")
                                    .px_4()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Save Memory")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let g = this.global_memory_input.read(cx).value().to_string();
                                        let p = this.project_memory_input.read(cx).value().to_string();
                                        if let Some(cb) = on_save.clone() {
                                            window.defer(cx, move |window, cx| {
                                                cb(&g, &p, window, cx);
                                            });
                                        }
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}
