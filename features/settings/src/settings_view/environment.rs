use super::SettingsView;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, FontWeight, IntoElement, ParentElement as _, Styled as _, div, px};
use openagent_protocol::BuiltinToolInfo;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(super) fn render_environment_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let shell_label = self.shell_label.clone();
        let rg_label = if self.rg_available {
            "Installed (fast regex search enabled)"
        } else {
            "Not detected on PATH"
        };
        let mut categories: Vec<&str> = Vec::new();
        for tool in &self.tools {
            if !categories.contains(&tool.category.as_str()) {
                categories.push(tool.category.as_str());
            }
        }

        v_flex()
            .gap_5()
            .child(Self::section_header(
                "Environment",
                Some("Shell runtime, workspace isolation, and built-in tools available in this session."),
                cx,
            ))
            .child(
                v_flex()
                    .p_4()
                    .gap_2p5()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        div()
                            .typography(TypeRole::ChatMessage)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child("Shell & Runtime"),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_4()
                            .child(div().typography(TypeRole::Compact).text_color(muted_fg).child("Command shell"))
                            .child(div().typography(TypeRole::Compact).font_weight(FontWeight::MEDIUM).text_color(fg).child(shell_label)),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_4()
                            .child(div().typography(TypeRole::Compact).text_color(muted_fg).child("ripgrep (rg)"))
                            .child(div().typography(TypeRole::Compact).font_weight(FontWeight::MEDIUM).text_color(fg).child(rg_label)),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_4()
                            .child(div().typography(TypeRole::Compact).text_color(muted_fg).child("Path boundary"))
                            .child(div().typography(TypeRole::Compact).font_weight(FontWeight::MEDIUM).text_color(fg).child("Contained to active workspace root")),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_4()
                            .child(div().typography(TypeRole::Compact).text_color(muted_fg).child("Local store"))
                            .child(div().typography(TypeRole::Metadata).text_color(muted_fg).child(self.db_path.clone())),
                    ),
            )
            .child(
                v_flex()
                    .p_4()
                    .gap_4()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .typography(TypeRole::ChatMessage)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(format!("Built-in Tools ({})", self.tools.len())),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Metadata)
                                    .text_color(muted_fg)
                                    .child("Source: openagent-runtime"),
                            ),
                    )
                    .when(self.tools.is_empty(), |col| {
                        col.child(
                            div()
                                .typography(TypeRole::Compact)
                                .text_color(muted_fg)
                                .child("No built-in tools registered."),
                        )
                    })
                    .children(categories.into_iter().map(|category| {
                        let group: Vec<&BuiltinToolInfo> = self
                            .tools
                            .iter()
                            .filter(|t| t.category == category)
                            .collect();
                        v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .typography(TypeRole::Metadata)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(muted_fg)
                                    .child(category.to_owned()),
                            )
                            .children(group.into_iter().map(|tool| {
                                let badge = if tool.read_only {
                                    "Read-only"
                                } else {
                                    "Approval"
                                };
                                h_flex()
                                    .px_3()
                                    .py_2()
                                    .gap_3()
                                    .rounded(px(6.))
                                    .bg(muted)
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .typography(TypeRole::Compact)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(tool.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .typography(TypeRole::Metadata)
                                                    .text_color(muted_fg)
                                                    .child(tool.description.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(border)
                                            .bg(bg)
                                            .typography(TypeRole::Micro)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if tool.read_only {
                                                muted_fg
                                            } else {
                                                fg
                                            })
                                            .child(badge),
                                    )
                            }))
                    })),
            )
            .into_any_element()
    }
}
