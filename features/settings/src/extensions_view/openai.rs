//! `OpenAI` Plugins marketplace section.

use crate::settings_view::SettingsView;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{OpenAiMarketplaceEntry, PluginSource};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(crate) fn render_openai_plugins_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let success = cx.theme().colors.success;
        let warning = cx.theme().colors.warning;
        let danger = cx.theme().colors.danger;

        let on_sync = self.extensions.on_sync_openai.clone();
        let on_install = self.extensions.on_install_openai.clone();
        let on_toggle = self.extensions.on_toggle_plugin.clone();
        let on_update = self.extensions.on_update_plugin.clone();
        let on_remove = self.extensions.on_remove_plugin.clone();
        let on_probe = self.on_probe_mcp.clone();

        let mut categories: Vec<String> = self
            .extensions
            .openai_entries
            .iter()
            .map(|e| e.category.clone())
            .collect();
        categories.sort();
        categories.dedup();

        let needle = self.extensions.openai_query.trim().to_lowercase();
        let active_cat = self.extensions.openai_category.as_deref();
        let filtered: Vec<&OpenAiMarketplaceEntry> = self
            .extensions
            .openai_entries
            .iter()
            .filter(|entry| {
                if let Some(cat) = active_cat
                    && entry.category != cat
                {
                    return false;
                }
                needle.is_empty()
                    || entry.name.to_lowercase().contains(&needle)
                    || entry.display_name.to_lowercase().contains(&needle)
                    || entry.description.to_lowercase().contains(&needle)
                    || entry.category.to_lowercase().contains(&needle)
            })
            .collect();

        v_flex()
            .gap_4()
            .child(Self::section_header(
                "OpenAI Plugins",
                Some("Official plugins synced from https://github.com/openai/plugins.git (.agents/plugins/marketplace.json). Installed plugins run on the same unified MCP and Skills runtime."),
                cx,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.extensions.openai_search_input)))
                    .child(
                        h_flex()
                            .id("openai-sync-btn")
                            .px_3p5()
                            .py_1p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_full()
                            .bg(primary)
                            .text_color(primary_fg)
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .child(Icon::new(IconName::RefreshCw).size(px(12.)))
                            .child(if self.extensions.openai_entries.is_empty() {
                                "Sync openai/plugins"
                            } else {
                                "Refresh"
                            })
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_sync {
                                    cb(window, cx);
                                }
                            }),
                    ),
            )
            .when_some(self.extensions.openai_status_msg.clone(), |col, msg| {
                col.child(
                    div()
                        .p_2p5()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(border)
                        .bg(muted.opacity(0.55))
                        .typography(TypeRole::Compact)
                        .text_color(fg)
                        .child(msg),
                )
            })
            .when(self.extensions.openai_entries.is_empty(), |col| {
                col.child(
                    div()
                        .p_5()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child("Click \"Sync openai/plugins\" to sparse-fetch the official marketplace index from GitHub (Windows-safe longpaths + minimal download)."),
                )
            })
            .when(!categories.is_empty(), |col| {
                col.child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .child(
                            div()
                                .id("oai-cat-all")
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(if active_cat.is_none() { primary } else { muted })
                                .text_color(if active_cat.is_none() { primary_fg } else { fg })
                                .typography(TypeRole::Metadata)
                                .cursor(CursorStyle::PointingHand)
                                .child(format!("All ({})", self.extensions.openai_entries.len()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.extensions.openai_category = None;
                                    cx.notify();
                                })),
                        )
                        .children(categories.into_iter().map(|cat| {
                            let sel = active_cat == Some(cat.as_str());
                            let cat_set = cat.clone();
                            div()
                                .id(ElementId::from(format!("oai-cat-{cat}")))
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(if sel { primary } else { muted })
                                .text_color(if sel { primary_fg } else { fg })
                                .typography(TypeRole::Metadata)
                                .cursor(CursorStyle::PointingHand)
                                .child(cat)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.extensions.openai_category = Some(cat_set.clone());
                                    cx.notify();
                                }))
                        })),
                )
            })
            .children(filtered.into_iter().map(|entry| {
                let installed = self.extensions.plugins.iter().find(|p| {
                    matches!(
                        &p.source,
                        PluginSource::OpenAiMarketplace { plugin_name, .. } if plugin_name == &entry.name
                    ) || p.id == entry.name
                });
                let name_inst = entry.name.clone();
                let cb_inst = on_install.clone();
                let cb_tog = on_toggle.clone();
                let cb_upd = on_update.clone();
                let cb_rem = on_remove.clone();
                let cb_probe = on_probe.clone();

                v_flex()
                    .p_3p5()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if installed.is_some() { fg } else { border })
                    .bg(bg)
                    .child(
                        h_flex()
                            .gap_3()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .typography(TypeRole::ChatMessage)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(entry.display_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(4.))
                                                    .bg(muted)
                                                    .typography(TypeRole::Micro)
                                                    .text_color(muted_fg)
                                                    .child(entry.category.clone()),
                                            )
                                            .when(!entry.authentication_policy.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(4.))
                                                        .bg(muted.opacity(0.7))
                                                        .typography(TypeRole::Micro)
                                                        .text_color(warning)
                                                        .child(entry.authentication_policy.clone()),
                                                )
                                            }),
                                    )
                                    .when(!entry.description.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .typography(TypeRole::Compact)
                                                .text_color(muted_fg)
                                                .child(entry.description.clone()),
                                        )
                                    }),
                            )
                            .child(if let Some(inst) = installed {
                                let pid_tog = inst.id.clone();
                                let pid_upd = inst.id.clone();
                                let pid_rem = inst.id.clone();
                                let first_srv = inst.mcp_server_ids.first().cloned();
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .flex_shrink_0()
                                    .when_some(first_srv, |r, sid| {
                                        let cb = cb_probe.clone();
                                        r.child(
                                            div()
                                                .id(ElementId::from(format!("oai-probe-{}", inst.id)))
                                                .px_2()
                                                .py_0p5()
                                                .rounded(px(5.))
                                                .border_1()
                                                .border_color(border)
                                                .typography(TypeRole::Metadata)
                                                .text_color(fg)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(move |s| s.bg(hover_bg))
                                                .child("Handshake")
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &cb {
                                                        cb(&sid, window, cx);
                                                    }
                                                }),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("oai-upd-{}", inst.id)))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(border)
                                            .typography(TypeRole::Metadata)
                                            .text_color(fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg))
                                            .child("Update")
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_upd {
                                                    cb(&pid_upd, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("oai-tog-{}", inst.id)))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(border)
                                            .typography(TypeRole::Metadata)
                                            .text_color(if inst.enabled { success } else { muted_fg })
                                            .cursor(CursorStyle::PointingHand)
                                            .child(if inst.enabled { "On" } else { "Off" })
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_tog {
                                                    cb(&pid_tog, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("oai-rem-{}", inst.id)))
                                            .p_1()
                                            .rounded(px(5.))
                                            .text_color(muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg).text_color(danger))
                                            .child(Icon::new(IconName::Trash).size(px(12.)))
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_rem {
                                                    cb(&pid_rem, window, cx);
                                                }
                                            }),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .id(ElementId::from(format!("oai-inst-{}", entry.name)))
                                    .px_3()
                                    .py_1()
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Install")
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &cb_inst {
                                            cb(&name_inst, window, cx);
                                        }
                                    })
                                    .into_any_element()
                            }),
                    )
                    .when_some(installed, |col, inst| {
                        col.child(
                            div()
                                .typography(TypeRole::Metadata)
                                .text_color(muted_fg)
                                .child(format!(
                                    "Installed v{} · {} MCP · {} skill(s) · {} hook(s)",
                                    inst.version,
                                    inst.mcp_server_ids.len(),
                                    inst.skill_ids.len(),
                                    inst.hook_ids.len()
                                )),
                        )
                    })
            }))
    }
}
