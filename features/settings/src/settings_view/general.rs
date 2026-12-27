use super::SettingsView;
use super::widgets::toggle_switch;
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{MotionPreference, ThemeAppearance};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;
use openagent_theme::format_tokens;

impl SettingsView {
    pub(super) fn render_usage_overview(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let total_cost = self.usage.total_cost_usd;
        let metrics = [
            ("Total tokens", format_tokens(self.usage.total_tokens)),
            ("Total cost", format!("${total_cost:.4}")),
            (
                "Cached tokens",
                format_tokens(self.usage.total_cached_tokens),
            ),
            ("Sessions", self.usage.total_sessions.to_string()),
        ];

        v_flex()
            .p_4()
            .gap_3()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .typography(TypeRole::ChatMessage)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child("Usage overview"),
                    )
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .text_color(muted_fg)
                            .child("Cumulative token and cost totals persisted across sessions."),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(metrics.into_iter().map(|(label, value)| {
                        v_flex()
                            .flex_1()
                            .min_w(px(120.))
                            .px_3()
                            .py_2p5()
                            .gap_0p5()
                            .rounded(px(6.))
                            .bg(muted)
                            .child(
                                div()
                                    .typography(TypeRole::Metadata)
                                    .text_color(muted_fg)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Title)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(value),
                            )
                    })),
            )
            .child(
                div()
                    .typography(TypeRole::Compact)
                    .text_color(muted_fg)
                    .child(format!(
                        "{} requests · {} input · {} output",
                        self.usage.total_requests,
                        format_tokens(self.usage.total_input_tokens),
                        format_tokens(self.usage.total_output_tokens)
                    )),
            )
    }

    pub(super) fn render_general_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);

        v_flex()
            .gap_6()
            .child(Self::section_header(
                "General",
                Some("Core workflow defaults and host bash execution limits."),
                cx,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_fg)
                            .child("Composer"),
                    )
                    .child(
                        v_flex()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .px_4()
                                    .py_3()
                                    .justify_between()
                                    .items_center()
                                    .gap_4()
                                    .border_b_1()
                                    .border_color(border)
                                    .child(
                                        v_flex()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .typography(TypeRole::ChatMessage)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(fg)
                                                    .child("Send on Enter"),
                                            )
                                            .child(
                                                div()
                                                    .typography(TypeRole::Compact)
                                                    .text_color(muted_fg)
                                                    .child("Use Shift+Enter for a newline"),
                                            ),
                                    )
                                    .child(toggle_switch(
                                        "setting-send-on-enter",
                                        self.settings.send_on_enter,
                                        cx,
                                        |this, window, cx| {
                                            this.settings.send_on_enter =
                                                !this.settings.send_on_enter;
                                            this.emit_settings(window, cx);
                                            cx.notify();
                                        },
                                    )),
                            )
                            .child(
                                h_flex()
                                    .px_4()
                                    .py_3()
                                    .justify_between()
                                    .items_center()
                                    .gap_4()
                                    .child(
                                        v_flex()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .typography(TypeRole::ChatMessage)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(fg)
                                                    .child("Auto-scroll transcript"),
                                            )
                                            .child(
                                                div()
                                                    .typography(TypeRole::Compact)
                                                    .text_color(muted_fg)
                                                    .child("Keep latest streaming output in view"),
                                            ),
                                    )
                                    .child(toggle_switch(
                                        "setting-auto-scroll",
                                        self.settings.auto_scroll,
                                        cx,
                                        |this, window, cx| {
                                            this.settings.auto_scroll = !this.settings.auto_scroll;
                                            this.emit_settings(window, cx);
                                            cx.notify();
                                        },
                                    )),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_fg)
                            .child("Execution & budgets"),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child("Direct host bash timeout, session budgets, output cap, and per-million-token pricing."),
                            )
                            .child(
                                Form::new()
                                    .child(
                                        Field::new()
                                            .label("Default timeout (seconds, 1..=86400)")
                                            .child(Input::new(&self.freehand_timeout_input)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Max session tokens")
                                            .child(Input::new(&self.freehand_max_tokens_input)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Max session cost USD (optional)")
                                            .child(Input::new(&self.freehand_max_cost_input)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Input USD per Mtok")
                                            .child(Input::new(&self.freehand_input_price_input)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Cached input USD per Mtok")
                                            .child(Input::new(&self.freehand_cached_price_input)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Output USD per Mtok")
                                            .child(Input::new(&self.freehand_output_price_input)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Max output bytes")
                                            .child(Input::new(&self.freehand_max_output_input)),
                                    ),
                            ),
                    ),
            )
            .child(self.render_usage_overview(cx))
    }

    pub(super) fn render_appearance_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let on_theme = self.on_theme_change.clone();
        let on_motion = self.on_motion_change.clone();

        v_flex()
            .gap_5()
            .child(Self::section_header("Appearance", None, cx))
            .child(
                v_flex()
                    .p_4()
                    .gap_4()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Theme"),
                            )
                            .child(h_flex().gap_2().children(
                                [
                                    ThemeAppearance::Light,
                                    ThemeAppearance::Dark,
                                    ThemeAppearance::System,
                                ]
                                .into_iter()
                                .map(|mode| {
                                    let selected = self.settings.theme == mode;
                                    let cb = on_theme.clone();
                                    div()
                                        .id(ElementId::from(format!(
                                            "theme-mode-{}",
                                            mode.label()
                                        )))
                                        .flex_1()
                                        .py_2p5()
                                        .px_3()
                                        .text_center()
                                        .rounded(px(10.))
                                        .border_1()
                                        .typography(TypeRole::ChatMessage)
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(selected, |el| {
                                            el.border_color(fg).bg(active_bg).text_color(fg)
                                        })
                                        .when(!selected, |el| {
                                            el.border_color(border)
                                                .text_color(muted_fg)
                                                .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        })
                                        .child(mode.label())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.settings.theme = mode;
                                            if let Some(handler) = cb.clone() {
                                                window.defer(cx, move |window, cx| {
                                                    handler(mode, window, cx);
                                                });
                                            }
                                            this.emit_settings(window, cx);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Motion"),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child(
                                        "Full animates transitions, slides, springs, and ambient indicators. Reduced keeps short opacity fades. Off disables animation entirely.",
                                    ),
                            )
                            .child(h_flex().gap_2().children(
                                [
                                    MotionPreference::Full,
                                    MotionPreference::Reduced,
                                    MotionPreference::Off,
                                ]
                                .into_iter()
                                .map(|mode| {
                                    let selected = self.settings.motion == mode;
                                    let cb = on_motion.clone();
                                    div()
                                        .id(ElementId::from(format!(
                                            "motion-mode-{}",
                                            mode.as_str()
                                        )))
                                        .flex_1()
                                        .py_2p5()
                                        .px_3()
                                        .text_center()
                                        .rounded(px(10.))
                                        .border_1()
                                        .typography(TypeRole::ChatMessage)
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(selected, |el| {
                                            el.border_color(fg).bg(active_bg).text_color(fg)
                                        })
                                        .when(!selected, |el| {
                                            el.border_color(border)
                                                .text_color(muted_fg)
                                                .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        })
                                        .child(mode.label())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.settings.motion = mode;
                                            if let Some(handler) = cb.clone() {
                                                window.defer(cx, move |window, cx| {
                                                    handler(mode, window, cx);
                                                });
                                            }
                                            this.emit_settings(window, cx);
                                            cx.notify();
                                        }))
                                }),
                            )),
                    ),
            )
    }
}
