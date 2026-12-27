//! Configured MCP servers list with handshake status, policy toggles, and tool inventory.

use crate::settings_view::SettingsView;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{
    McpConnectionState, McpServerConfig, McpTransportKind, ToolApprovalDefault,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;
use openagent_theme::{format_duration_ms, pulse_dot};

impl SettingsView {
    pub(super) fn render_mcp_servers_list(
        &self,
        servers: &[&McpServerConfig],
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let success = cx.theme().colors.success;
        let danger = cx.theme().colors.danger;
        let warning = cx.theme().colors.warning;

        let on_probe = self.on_probe_mcp.clone();
        let on_toggle = self.on_toggle_mcp.clone();
        let on_del = self.on_delete_mcp.clone();
        let on_policy = self.extensions.on_set_mcp_policy.clone();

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
                    .child(format!("Configured Servers ({})", servers.len())),
            )
            .when(servers.is_empty(), |col| {
                col.child(
                    div()
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child("No standalone MCP servers configured yet."),
                )
            })
            .children(servers.iter().map(|srv| {
                let status_opt = self.mcp_statuses.iter().find(|s| s.id == srv.id);
                let state = status_opt.map_or(McpConnectionState::Disconnected, |s| s.state);
                let (dot_color, is_pulsing) = match state {
                    McpConnectionState::Connected => (success, false),
                    McpConnectionState::Connecting => (warning, true),
                    McpConnectionState::Error => (danger, false),
                    McpConnectionState::Disconnected | _ => (muted_fg, false),
                };
                let sid_probe = srv.id.clone();
                let sid_toggle = srv.id.clone();
                let sid_del = srv.id.clone();
                let cb_probe = on_probe.clone();
                let cb_toggle = on_toggle.clone();
                let cb_del = on_del.clone();
                let cb_pol = on_policy.clone();
                let detail = match srv.transport {
                    McpTransportKind::Http => srv.url.clone(),
                    _ => format!("{} {}", srv.command, srv.args.join(" ")),
                };

                v_flex()
                    .p_3()
                    .gap_1p5()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(muted.opacity(0.35))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .min_w_0()
                                    .child(pulse_dot(
                                        format!("mcp-cfg-dot-{}", srv.id),
                                        dot_color,
                                        7.,
                                        is_pulsing,
                                    ))
                                    .child(
                                        div()
                                            .typography(TypeRole::Compact)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(srv.name.clone()),
                                    )
                                    .when_some(
                                        status_opt.and_then(|s| s.protocol_version.clone()),
                                        |r, ver| {
                                            r.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(4.))
                                                    .bg(muted)
                                                    .typography(TypeRole::Micro)
                                                    .text_color(muted_fg)
                                                    .child(ver),
                                            )
                                        },
                                    )
                                    .when_some(status_opt.and_then(|s| s.latency_ms), |r, ms| {
                                        r.child(
                                            div()
                                                .typography(TypeRole::Metadata)
                                                .text_color(muted_fg)
                                                .child(format_duration_ms(ms)),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("mcp-probe-{}", srv.id)))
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
                                                if let Some(cb) = &cb_probe {
                                                    cb(&sid_probe, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("mcp-toggle-{}", srv.id)))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(border)
                                            .typography(TypeRole::Metadata)
                                            .text_color(muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(if srv.enabled { "Disable" } else { "Enable" })
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_toggle {
                                                    cb(&sid_toggle, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("mcp-del-{}", srv.id)))
                                            .p_1()
                                            .rounded(px(5.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(danger))
                                            .child(Icon::new(IconName::Trash).size(px(12.)))
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_del {
                                                    cb(&sid_del, window, cx);
                                                }
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .typography(TypeRole::Metadata)
                            .text_color(muted_fg)
                            .child(detail),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .typography(TypeRole::Metadata)
                                    .text_color(muted_fg)
                                    .child("Policy:"),
                            )
                            .children(
                                [
                                    ToolApprovalDefault::Ask,
                                    ToolApprovalDefault::Allow,
                                    ToolApprovalDefault::Deny,
                                ]
                                .into_iter()
                                .map(|pol| {
                                    let is_sel = srv.default_policy == pol;
                                    let sid_p = srv.id.clone();
                                    let cb = cb_pol.clone();
                                    div()
                                        .id(ElementId::from(format!(
                                            "mcp-pol-{}-{}",
                                            srv.id,
                                            pol.label()
                                        )))
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(if is_sel { primary } else { border })
                                        .bg(if is_sel { primary } else { bg })
                                        .text_color(if is_sel { primary_fg } else { muted_fg })
                                        .typography(TypeRole::Micro)
                                        .cursor(CursorStyle::PointingHand)
                                        .child(pol.label())
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &cb {
                                                cb(&sid_p, pol, window, cx);
                                            }
                                        })
                                }),
                            ),
                    )
                    .when_some(status_opt.and_then(|s| s.error.clone()), |col, err| {
                        col.child(
                            div()
                                .typography(TypeRole::Metadata)
                                .text_color(danger)
                                .child(err),
                        )
                    })
                    .when_some(status_opt.filter(|s| !s.tools.is_empty()), |col, st| {
                        col.child(
                            div()
                                .typography(TypeRole::Metadata)
                                .text_color(success)
                                .child(format!(
                                    "Tools ({}): {}",
                                    st.tools.len(),
                                    st.tools
                                        .iter()
                                        .map(|t| t.name.as_str())
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                )),
                        )
                    })
            }))
    }
}
