//! Trust banner, provider setup banner, and composer context usage meter.

use super::ChatWorkspaceView;
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{composer_surface, format_tokens};

impl ChatWorkspaceView {
    pub(super) fn render_trust_banner(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_trust = self.on_trust_workspace.clone();
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let warning = cx.theme().colors.warning;
        let bg = composer_surface(cx);

        h_flex()
            .w_full()
            .px_3p5()
            .py_2p5()
            .gap_3()
            .justify_between()
            .items_center()
            .rounded(px(10.))
            .bg(warning.opacity(0.08))
            .border_1()
            .border_color(warning.opacity(0.32))
            .child(
                h_flex()
                    .gap_2p5()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .size(px(26.))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.))
                            .bg(warning.opacity(0.14))
                            .child(
                                Icon::new(IconName::ShieldAlert)
                                    .size(px(14.))
                                    .text_color(warning),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("Untrusted workspace"),
                            )
                            .child(div().typography(TypeRole::Compact).text_color(muted_fg).child(
                                "Commands and tools are blocked until you trust this folder.",
                            )),
                    ),
            )
            .child(
                h_flex()
                    .id("trust-workspace")
                    .gap_1p5()
                    .items_center()
                    .flex_shrink_0()
                    .px_3()
                    .py_1p5()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(warning.opacity(0.42))
                    .bg(bg)
                    .typography(TypeRole::Compact)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .hover(move |s| s.bg(warning.opacity(0.14)))
                    .child("Trust workspace")
                    .child(Icon::new(IconName::ArrowRight).size(px(12.5)))
                    .on_click(move |_, window, cx| {
                        if let Some(cb) = &on_trust {
                            cb(window, cx);
                        }
                    }),
            )
    }

    pub(super) fn render_onboarding_banner(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_providers = self.on_open_providers.clone();
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let info = cx.theme().colors.info;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let primary_hover = cx.theme().primary_hover;

        h_flex()
            .w_full()
            .px_3p5()
            .py_2p5()
            .gap_3()
            .justify_between()
            .items_center()
            .rounded(px(10.))
            .bg(cx.theme().muted.opacity(0.65))
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .gap_2p5()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .size(px(26.))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.))
                            .bg(info.opacity(0.12))
                            .child(Icon::new(IconName::Plug).size(px(13.5)).text_color(info)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("No LLM provider configured"),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child("Add a base URL and API key in Settings, then fetch models to start."),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .id("onboarding-add-provider")
                    .gap_1p5()
                    .items_center()
                    .flex_shrink_0()
                    .px_3()
                    .py_1p5()
                    .rounded(px(7.))
                    .bg(primary)
                    .typography(TypeRole::Compact)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(primary_fg)
                    .hover(move |s| s.bg(primary_hover))
                    .child("Add provider…")
                    .on_click(move |_, window, cx| {
                        if let Some(cb) = &on_providers {
                            cb(window, cx);
                        }
                    }),
            )
    }

    pub(super) fn render_context_footer(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;
        let danger = cx.theme().colors.danger;
        let warning = cx.theme().colors.warning;
        let info = cx.theme().colors.info;
        let mono = cx.theme().mono_font_family.clone();

        let used = self.context_metrics.total_tokens();
        let limit_known = self.context_metrics.limit_tokens > 0;
        let limit = self.context_metrics.limit_tokens.max(1);
        let util = if limit_known {
            self.context_metrics.utilization()
        } else {
            0.0
        };
        let pct = if limit_known {
            (used.saturating_mul(100).saturating_add(limit / 2) / limit).min(100)
        } else {
            0
        };
        let is_critical = limit_known && (util >= 0.95 || pct >= 95);
        let is_emergency = limit_known && (util >= 0.90 || pct >= 90);
        let is_warning = limit_known && !is_emergency && pct >= 65;

        let meter_color = if is_emergency {
            danger
        } else if is_warning {
            warning
        } else {
            info
        };
        let track_bg = if is_critical {
            danger.opacity(0.22)
        } else if is_emergency {
            danger.opacity(0.14)
        } else {
            muted
        };
        let text_color = if is_emergency {
            danger
        } else if is_warning {
            warning
        } else {
            muted_fg
        };
        let usage_label = if !limit_known {
            format!("{} tok", format_tokens(used))
        } else if is_critical {
            format!("{pct}% · critical")
        } else if is_emergency {
            format!("{pct}% · high")
        } else {
            format!(
                "{} / {} · {pct}%",
                format_tokens(used),
                format_tokens(limit)
            )
        };
        let breakdown_tooltip: SharedString = if limit_known {
            format!(
                "Context: {} / {} ({pct}%) — sys {}, mem {}, msg {}, tools {}{}",
                format_tokens(used),
                format_tokens(limit),
                format_tokens(self.context_metrics.system_tokens),
                format_tokens(self.context_metrics.memory_tokens),
                format_tokens(self.context_metrics.message_tokens),
                format_tokens(self.context_metrics.tool_tokens),
                if is_critical {
                    " · Emergency compaction threshold reached"
                } else if is_emergency {
                    " · Near context limit — compact recommended"
                } else {
                    ""
                },
            )
        } else {
            format!(
                "Context: {} tokens (limit unknown) — sys {}, mem {}, msg {}, tools {}",
                format_tokens(used),
                format_tokens(self.context_metrics.system_tokens),
                format_tokens(self.context_metrics.memory_tokens),
                format_tokens(self.context_metrics.message_tokens),
                format_tokens(self.context_metrics.tool_tokens),
            )
        }
        .into();
        let on_compact = self.on_compact.clone();

        h_flex()
            .gap_1p5()
            .items_center()
            .child(
                h_flex()
                    .id("composer-context-meter")
                    .px_2()
                    .py_0p5()
                    .gap_1p5()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(if is_emergency {
                        danger.opacity(0.4)
                    } else if is_warning {
                        warning.opacity(0.32)
                    } else {
                        border.opacity(0.75)
                    })
                    .bg(if is_emergency {
                        danger.opacity(0.08)
                    } else {
                        muted.opacity(0.45)
                    })
                    .tooltip(move |window, cx| {
                        Tooltip::new(breakdown_tooltip.clone()).build(window, cx)
                    })
                    .child(
                        div()
                            .w(px(36.))
                            .h(px(3.5))
                            .rounded_full()
                            .bg(track_bg)
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(meter_color)
                                    .w(gpui_kit::relative(util)),
                            ),
                    )
                    .when(is_emergency, |row| {
                        row.child(
                            Icon::new(IconName::ShieldAlert)
                                .size(px(11.))
                                .text_color(danger),
                        )
                    })
                    .child(
                        div()
                            .font_family(mono)
                            .typography(TypeRole::ToolOutput)
                            .text_color(text_color)
                            .when(is_critical, |el| el.font_weight(FontWeight::SEMIBOLD))
                            .when(is_emergency && !is_critical, |el| {
                                el.font_weight(FontWeight::MEDIUM)
                            })
                            .child(usage_label),
                    ),
            )
            .when(!self.messages.is_empty(), |row| {
                row.child(
                    div()
                        .id("composer-compact-ctx")
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(if is_emergency {
                            danger.opacity(0.5)
                        } else {
                            border
                        })
                        .when(is_emergency, |el| el.bg(danger.opacity(0.10)))
                        .typography(TypeRole::Metadata)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_emergency { danger } else { muted_fg })
                        .hover(move |s| {
                            if is_emergency {
                                s.bg(danger.opacity(0.18))
                            } else {
                                s.bg(hover_bg).text_color(fg)
                            }
                        })
                        .tooltip(|window, cx| {
                            Tooltip::new("Compact context (checkpoint saved first)")
                                .build(window, cx)
                        })
                        .child("Compact")
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            if let Some(cb) = &on_compact {
                                cb(window, cx);
                            }
                        }),
                )
            })
    }
}
