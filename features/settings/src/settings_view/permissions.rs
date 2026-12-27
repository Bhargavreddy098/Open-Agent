use super::SettingsView;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::PermissionMode;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(super) fn render_permissions_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let on_remove = self.on_remove_allow_rule.clone();
        let on_remove_deny = self.on_remove_deny_rule.clone();
        let on_revoke_trust = self.on_revoke_trust.clone();
        v_flex()
            .gap_5()
            .child(Self::section_header(
                "Permissions",
                Some("Control how tools and shell commands request approval before running."),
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
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child("Default approval mode"),
                    )
                    .child(
                        h_flex().flex_wrap().gap_2().children(
                            [
                                PermissionMode::Ask,
                                PermissionMode::AcceptEdits,
                                PermissionMode::Plan,
                                PermissionMode::Auto,
                                PermissionMode::Bypass,
                            ]
                            .into_iter()
                            .map(|mode| {
                                let selected = self.settings.default_permission_mode == mode;
                                div()
                                    .id(ElementId::from(format!("perm-default-{}", mode.label())))
                                    .px_3()
                                    .py_1p5()
                                    .rounded_full()
                                    .border_1()
                                    .typography(TypeRole::Compact)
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
                                        this.settings.default_permission_mode = mode;
                                        this.settings.bypass_enabled =
                                            matches!(mode, PermissionMode::Bypass);
                                        this.emit_settings(window, cx);
                                        cx.notify();
                                    }))
                            }),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .p_4()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(format!("Saved Allow Rules ({})", self.allow_rules.len())),
                    )
                    .when(self.allow_rules.is_empty(), |col| {
                        col.child(
                            div()
                                .typography(TypeRole::Compact)
                                .text_color(muted_fg)
                                .child("No permanent allow rules yet."),
                        )
                    })
                    .children(self.allow_rules.iter().map(|rule| {
                        let pat = rule.clone();
                        let cb = on_remove.clone();
                        h_flex()
                            .justify_between()
                            .items_center()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .bg(muted)
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(fg)
                                    .child(rule.clone()),
                            )
                            .child(
                                div()
                                    .id(ElementId::from(format!("rm-rule-{rule}")))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.text_color(fg))
                                    .child(Icon::new(IconName::X).size(px(12.)))
                                    .on_click(move |_, window, cx| {
                                        if let Some(handler) = &cb {
                                            handler(&pat, window, cx);
                                        }
                                    }),
                            )
                    })),
            )
            .child(
                v_flex()
                    .p_4()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(format!("Saved Deny Rules ({})", self.deny_rules.len())),
                    )
                    .when(self.deny_rules.is_empty(), |col| {
                        col.child(
                            div()
                                .typography(TypeRole::Compact)
                                .text_color(muted_fg)
                                .child("No permanent deny rules yet."),
                        )
                    })
                    .children(self.deny_rules.iter().map(|rule| {
                        let pat = rule.clone();
                        let cb = on_remove_deny.clone();
                        h_flex()
                            .justify_between()
                            .items_center()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .bg(muted)
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(fg)
                                    .child(rule.clone()),
                            )
                            .child(
                                div()
                                    .id(ElementId::from(format!("rm-deny-rule-{rule}")))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.text_color(fg))
                                    .child(Icon::new(IconName::X).size(px(12.)))
                                    .on_click(move |_, window, cx| {
                                        if let Some(handler) = &cb {
                                            handler(&pat, window, cx);
                                        }
                                    }),
                            )
                    })),
            )
            .child(
                v_flex()
                    .p_4()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(format!(
                                "Trusted Workspaces ({})",
                                self.trusted_workspaces.len()
                            )),
                    )
                    .when(self.trusted_workspaces.is_empty(), |col| {
                        col.child(
                            div()
                                .typography(TypeRole::Compact)
                                .text_color(muted_fg)
                                .child("No trusted workspaces."),
                        )
                    })
                    .children(self.trusted_workspaces.iter().map(|workspace| {
                        let path = workspace.clone();
                        let cb = on_revoke_trust.clone();
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .px_2p5()
                            .py_1p5()
                            .rounded(px(6.))
                            .bg(muted)
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(fg)
                                    .child(workspace.clone()),
                            )
                            .child(
                                div()
                                    .id(ElementId::from(format!("revoke-trust-{workspace}")))
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(border)
                                    .cursor(CursorStyle::PointingHand)
                                    .typography(TypeRole::Metadata)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.text_color(fg))
                                    .child("Revoke")
                                    .on_click(move |_, window, cx| {
                                        if let Some(handler) = &cb {
                                            handler(&path, window, cx);
                                        }
                                    }),
                            )
                    })),
            )
            .into_any_element()
    }
}
