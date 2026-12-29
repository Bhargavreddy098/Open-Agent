//! Bottom status bar showing agent state, terminal/MCP buttons, subagents, and context usage.

use super::OpenAgentShell;
use gpui_kit::assets::IconName;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{InspectorView, McpConnectionState, SettingsSection};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{agent_state_pill, format_tokens, pulse_dot};

impl OpenAgentShell {
    pub(super) fn render_status_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let weak_term = weak.clone();
        let weak_mcp = weak;
        let mcp_connected = self
            .mcp_statuses
            .iter()
            .filter(|s| s.state == McpConnectionState::Connected)
            .count();
        let active_subs = self
            .active_subagents
            .iter()
            .filter(|s| s.status.is_active())
            .count();
        let ctx_total = self.context_metrics.clone();
        let status_fg = cx.theme().muted_foreground;
        let status_hover = cx.theme().list_hover;
        let is_freehand = true;

        StatusBar::new()
            .left(
                h_flex()
                    .gap_3()
                    .items_center()
                    .typography(TypeRole::Metadata)
                    .text_color(status_fg)
                    .child(agent_state_pill(
                        "status-agent-state",
                        self.run_coord.execution_state,
                        cx,
                    ))
                    .child(
                        h_flex()
                            .id("status-terminal-btn")
                            .gap_1()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .items_center()
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(status_hover))
                            .child(Icon::new(IconName::SquareTerminal).size(px(11.)))
                            .child("Terminal")
                            .on_click(move |_, _, cx| {
                                if let Some(shell) = weak_term.upgrade() {
                                    shell.update(cx, |this, cx| {
                                        this.open_inspector_view(InspectorView::Terminal, cx);
                                    });
                                }
                            }),
                    )
                    .when(!is_freehand, |row| {
                        row.child(
                            h_flex()
                                .id("status-mcp-btn")
                                .gap_1p5()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .items_center()
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| s.bg(status_hover))
                                .child(pulse_dot(
                                    "status-mcp-dot",
                                    if mcp_connected > 0 {
                                        cx.theme().colors.success
                                    } else {
                                        status_fg
                                    },
                                    6.,
                                    mcp_connected > 0,
                                ))
                                .child(format!("MCP {mcp_connected}"))
                                .on_click(move |_, _, cx| {
                                    if let Some(shell) = weak_mcp.upgrade() {
                                        shell.update(cx, |this, cx| {
                                            this.open_settings(SettingsSection::Mcp, cx);
                                        });
                                    }
                                }),
                        )
                    })
                    .when(active_subs > 0, |r| {
                        r.child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .text_color(cx.theme().colors.info)
                                .child(Icon::new(IconName::Bot).size(px(11.)))
                                .child(format!("{active_subs} subagent(s)")),
                        )
                    }),
            )
            .right(
                h_flex()
                    .gap_3()
                    .items_center()
                    .typography(TypeRole::Metadata)
                    .text_color(status_fg)
                    .child(format!(
                        "ctx {} / {}",
                        format_tokens(ctx_total.total_tokens()),
                        format_tokens(ctx_total.limit_tokens)
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.chat.read(cx).permission_mode().label()),
                    ),
            )
    }
}
