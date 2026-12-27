//! Individual installed plugin card with policy toggles, credentials, and prerequisite alerts.

use crate::settings_view::SettingsView;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{InstalledPlugin, ToolApprovalDefault};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;
use openagent_theme::pulse_dot;

impl SettingsView {
    pub(super) fn render_plugin_card(
        &self,
        plugin: &InstalledPlugin,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let hover_bg = cx.theme().list_hover;
        let success = cx.theme().colors.success;
        let warning = cx.theme().colors.warning;
        let danger = cx.theme().colors.danger;

        let pid_tog = plugin.id.clone();
        let pid_upd = plugin.id.clone();
        let pid_rem = plugin.id.clone();
        let pid_sec = plugin.id.clone();
        let first_srv = plugin.mcp_server_ids.first().cloned();
        let cb_probe = self.on_probe_mcp.clone();
        let cb_tog = self.extensions.on_toggle_plugin.clone();
        let cb_upd = self.extensions.on_update_plugin.clone();
        let cb_rem = self.extensions.on_remove_plugin.clone();
        let cb_pol = self.extensions.on_set_plugin_policy.clone();
        let cb_sec = self.extensions.on_save_plugin_secret.clone();
        let cur_policy = self
            .extensions
            .plugin_permissions
            .get(&plugin.id)
            .map_or(ToolApprovalDefault::Ask, |p| p.default_mcp_policy);
        let set_keys = self
            .extensions
            .configured_secrets
            .get(&plugin.id)
            .cloned()
            .unwrap_or_default();
        let prereq = self.extensions.prereqs.get(&plugin.id);
        let dot_color = if !plugin.enabled {
            muted_fg
        } else if prereq.is_some_and(|p| !p.ready) {
            warning
        } else {
            success
        };

        v_flex()
            .p_4()
            .gap_2p5()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(pulse_dot(
                                format!("plug-dot-{}", plugin.id),
                                dot_color,
                                7.,
                                false,
                            ))
                            .child(
                                div()
                                    .typography(TypeRole::ChatMessage)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(format!("{} v{}", plugin.name, plugin.version)),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .bg(muted)
                                    .typography(TypeRole::Micro)
                                    .text_color(muted_fg)
                                    .child(plugin.category.clone()),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .when_some(first_srv, |r, sid| {
                                let cb = cb_probe.clone();
                                r.child(
                                    div()
                                        .id(ElementId::from(format!("plug-probe-{}", plugin.id)))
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
                                    .id(ElementId::from(format!("plug-upd-{}", plugin.id)))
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
                                    .id(ElementId::from(format!("plug-tog-{}", plugin.id)))
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(5.))
                                    .border_1()
                                    .border_color(border)
                                    .typography(TypeRole::Metadata)
                                    .text_color(muted_fg)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(if plugin.enabled { "Disable" } else { "Enable" })
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &cb_tog {
                                            cb(&pid_tog, window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id(ElementId::from(format!("plug-rem-{}", plugin.id)))
                                    .p_1()
                                    .rounded(px(5.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(danger))
                                    .child(Icon::new(IconName::Trash).size(px(12.)))
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &cb_rem {
                                            cb(&pid_rem, window, cx);
                                        }
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .typography(TypeRole::Compact)
                    .text_color(muted_fg)
                    .child(plugin.description.clone()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .typography(TypeRole::Metadata)
                            .text_color(muted_fg)
                            .child("Tool permission:"),
                    )
                    .children(
                        [
                            ToolApprovalDefault::Ask,
                            ToolApprovalDefault::Allow,
                            ToolApprovalDefault::Deny,
                        ]
                        .into_iter()
                        .map(|pol| {
                            let is_sel = cur_policy == pol;
                            let pid_p = plugin.id.clone();
                            let cb = cb_pol.clone();
                            div()
                                .id(ElementId::from(format!(
                                    "plug-pol-{}-{}",
                                    plugin.id,
                                    pol.label()
                                )))
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .border_1()
                                .border_color(if is_sel { primary } else { border })
                                .bg(if is_sel { primary } else { bg })
                                .text_color(if is_sel { primary_fg } else { muted_fg })
                                .typography(TypeRole::Metadata)
                                .cursor(CursorStyle::PointingHand)
                                .child(pol.label())
                                .on_click(move |_, window, cx| {
                                    if let Some(cb) = &cb {
                                        cb(&pid_p, pol, window, cx);
                                    }
                                })
                        }),
                    )
                    .child(
                        div()
                            .typography(TypeRole::Metadata)
                            .text_color(muted_fg)
                            .child(format!(
                                "{} MCP · {} skill(s) · {} hook(s)",
                                plugin.mcp_server_ids.len(),
                                plugin.skill_ids.len(),
                                plugin.hook_ids.len()
                            )),
                    ),
            )
            .when(!plugin.credentials.is_empty(), |col| {
                col.child(
                    v_flex()
                        .gap_1p5()
                        .pt_1()
                        .children(plugin.credentials.iter().map(|cred| {
                            let is_set = set_keys.iter().any(|k| k == &cred.env_var);
                            h_flex()
                                .gap_2()
                                .items_center()
                                .typography(TypeRole::Metadata)
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.))
                                        .bg(if is_set { success.opacity(0.16) } else { muted })
                                        .text_color(if is_set { success } else { warning })
                                        .child(if is_set {
                                            "Set"
                                        } else if cred.required {
                                            "Required"
                                        } else {
                                            "Optional"
                                        }),
                                )
                                .child(div().text_color(fg).child(cred.env_var.clone()))
                                .child(div().text_color(muted_fg).child(cred.description.clone()))
                        }))
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    div()
                                        .w(px(210.))
                                        .child(Input::new(&self.extensions.secret_env_input)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.extensions.secret_val_input)),
                                )
                                .child(
                                    div()
                                        .id(ElementId::from(format!("plug-sec-save-{}", plugin.id)))
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .bg(muted)
                                        .text_color(fg)
                                        .typography(TypeRole::Metadata)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child("Save Key")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let env = this
                                                .extensions
                                                .secret_env_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_owned();
                                            let val = this
                                                .extensions
                                                .secret_val_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_owned();
                                            if env.is_empty() || val.is_empty() {
                                                return;
                                            }
                                            let pid = pid_sec.clone();
                                            this.extensions.secret_val_input.update(cx, |i, cx| {
                                                i.set_value("", window, cx);
                                            });
                                            if let Some(cb) = cb_sec.clone() {
                                                window.defer(cx, move |window, cx| {
                                                    cb(&pid, &env, &val, window, cx);
                                                });
                                            }
                                        })),
                                ),
                        ),
                )
            })
            .when_some(
                prereq.filter(|p| {
                    !p.missing_binaries.is_empty() || !p.missing_credentials.is_empty()
                }),
                |col, pr| {
                    let mut parts = Vec::new();
                    if !pr.missing_binaries.is_empty() {
                        parts.push(format!(
                            "Missing binary: {}",
                            pr.missing_binaries.join(", ")
                        ));
                    }
                    if !pr.missing_credentials.is_empty() {
                        parts.push(format!(
                            "Missing credential: {}",
                            pr.missing_credentials.join(", ")
                        ));
                    }
                    col.child(
                        div()
                            .typography(TypeRole::Metadata)
                            .text_color(warning)
                            .child(parts.join(" · ")),
                    )
                },
            )
    }
}
