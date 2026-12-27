//! Hook trigger selector row and recent hook execution log panel.

use crate::settings_view::SettingsView;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::HookTrigger;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;
use openagent_theme::format_duration_ms;

impl SettingsView {
    pub(crate) fn render_hook_trigger_row(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let cur = self.extensions.hook_trigger;

        h_flex().gap_1p5().flex_wrap().children(
            [
                HookTrigger::PreToolUse,
                HookTrigger::PostToolUse,
                HookTrigger::OnSessionStart,
                HookTrigger::OnTurnEnd,
            ]
            .into_iter()
            .map(|trig| {
                let sel = cur == trig;
                div()
                    .id(ElementId::from(format!("hook-trig-{}", trig.label())))
                    .px_2p5()
                    .py_1()
                    .rounded_full()
                    .bg(if sel { primary } else { muted })
                    .text_color(if sel { primary_fg } else { fg })
                    .typography(TypeRole::Metadata)
                    .cursor(CursorStyle::PointingHand)
                    .child(trig.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.extensions.hook_trigger = trig;
                        cx.notify();
                    }))
            }),
        )
    }

    pub(crate) fn render_recent_hooks_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let success = cx.theme().colors.success;
        let danger = cx.theme().colors.danger;

        v_flex()
            .p_4()
            .gap_2()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(
                div()
                    .typography(TypeRole::ChatMessage)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(format!(
                        "Recent Hook Executions ({})",
                        self.extensions.recent_hooks.len()
                    )),
            )
            .when(self.extensions.recent_hooks.is_empty(), |col| {
                col.child(
                    div()
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child("No hook executions recorded in this session yet."),
                )
            })
            .children(self.extensions.recent_hooks.iter().take(12).map(|rec| {
                v_flex()
                    .p_2()
                    .gap_0p5()
                    .rounded(px(6.))
                    .bg(muted.opacity(0.4))
                    .child(
                        h_flex()
                            .justify_between()
                            .typography(TypeRole::Compact)
                            .child(
                                div()
                                    .text_color(if rec.ok { success } else { danger })
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(format!("{} · {}", rec.name, rec.trigger.label())),
                            )
                            .child(
                                div()
                                    .text_color(muted_fg)
                                    .child(format_duration_ms(rec.duration_ms)),
                            ),
                    )
                    .when(!rec.output.is_empty(), |c| {
                        c.child(
                            div()
                                .typography(TypeRole::Metadata)
                                .text_color(muted_fg)
                                .child(rec.output.clone()),
                        )
                    })
            }))
    }
}
