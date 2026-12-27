//! MCP server add form (Stdio and Streamable HTTP).

use crate::settings_view::SettingsView;
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::McpTransportKind;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(crate) fn render_mcp_section_inner(
        &self,
        cx: &Context<Self>,
        standalone_only: bool,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;

        let on_add = self.on_add_mcp.clone();
        let on_add_http = self.extensions.on_add_mcp_http.clone();
        let transport = self.extensions.mcp_transport;
        let servers: Vec<_> = self
            .mcp_servers
            .iter()
            .filter(|s| !standalone_only || s.plugin_id.is_none())
            .collect();

        v_flex()
            .gap_4()
            .child(
                div()
                    .typography(TypeRole::ChatMessage)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(if standalone_only {
                        "Custom Standalone MCP Servers"
                    } else {
                        "MCP Servers"
                    }),
            )
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        h_flex().gap_1p5().children(
                            [
                                (McpTransportKind::Stdio, "Stdio", "mcp-mode-stdio"),
                                (McpTransportKind::Http, "Streamable HTTP", "mcp-mode-http"),
                            ]
                            .into_iter()
                            .map(|(kind, label, id)| {
                                let sel = transport == kind;
                                div()
                                    .id(id)
                                    .px_3()
                                    .py_1()
                                    .rounded_full()
                                    .bg(if sel { primary } else { muted })
                                    .text_color(if sel { primary_fg } else { fg })
                                    .typography(TypeRole::Compact)
                                    .cursor(CursorStyle::PointingHand)
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.extensions.mcp_transport = kind;
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )
                    .child(match transport {
                        McpTransportKind::Stdio => Form::new()
                            .child(
                                Field::new()
                                    .label("Server name")
                                    .child(Input::new(&self.mcp_name_input)),
                            )
                            .child(
                                Field::new()
                                    .label("Command")
                                    .child(Input::new(&self.mcp_command_input)),
                            )
                            .child(
                                Field::new()
                                    .label("Arguments (space separated)")
                                    .child(Input::new(&self.mcp_args_input)),
                            )
                            .footer(
                                div()
                                    .id("settings-add-mcp")
                                    .px_4()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Add & Handshake")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let name =
                                            this.mcp_name_input.read(cx).value().trim().to_owned();
                                        let cmd = this
                                            .mcp_command_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        let args =
                                            this.mcp_args_input.read(cx).value().trim().to_owned();
                                        if name.is_empty() || cmd.is_empty() {
                                            this.mcp_status_msg =
                                                Some("Enter server name and command.".to_owned());
                                            cx.notify();
                                            return;
                                        }
                                        this.mcp_name_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.mcp_command_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.mcp_args_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        if let Some(cb) = on_add.clone() {
                                            window.defer(cx, move |window, cx| {
                                                cb(&name, &cmd, &args, window, cx);
                                            });
                                        }
                                    })),
                            )
                            .into_any_element(),
                        McpTransportKind::Http | _ => Form::new()
                            .child(
                                Field::new()
                                    .label("Server name")
                                    .child(Input::new(&self.mcp_name_input)),
                            )
                            .child(
                                Field::new()
                                    .label("Endpoint URL")
                                    .child(Input::new(&self.extensions.mcp_url_input)),
                            )
                            .child(
                                Field::new()
                                    .label("Bearer token (optional, encrypted)")
                                    .child(Input::new(&self.extensions.mcp_token_input)),
                            )
                            .footer(
                                div()
                                    .id("settings-add-mcp-http")
                                    .px_4()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Add HTTP & Handshake")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let name =
                                            this.mcp_name_input.read(cx).value().trim().to_owned();
                                        let url = this
                                            .extensions
                                            .mcp_url_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        let token = this
                                            .extensions
                                            .mcp_token_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if name.is_empty() || url.is_empty() {
                                            this.mcp_status_msg =
                                                Some("Enter server name and HTTP URL.".to_owned());
                                            cx.notify();
                                            return;
                                        }
                                        this.mcp_name_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.extensions
                                            .mcp_url_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.extensions
                                            .mcp_token_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        if let Some(cb) = on_add_http.clone() {
                                            window.defer(cx, move |window, cx| {
                                                cb(&name, &url, &token, window, cx);
                                            });
                                        }
                                    })),
                            )
                            .into_any_element(),
                    })
                    .when_some(self.mcp_status_msg.clone(), |col, msg| {
                        col.child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(muted)
                                .typography(TypeRole::Compact)
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            )
            .child(self.render_mcp_servers_list(&servers, cx))
    }
}
