//! Rich tool and action approval card with risk tiers, monospace inspection
//! details, clear button hierarchy, and hover-paused expiration countdown.

mod state;

pub use state::{ApprovalCardState, ApprovalRequest, Decision, Risk};

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{code_well_surface, composer_surface, elevated_shadow, focus_ring};
use std::rc::Rc;
use std::time::Instant;

type DecideCallback = Rc<dyn Fn(Decision, &mut Window, &mut App)>;
type HoverCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Approval prompt card with risk accent, structured details, and hover-paused countdown.
#[derive(IntoElement)]
pub struct ApprovalCard {
    card: ApprovalCardState,
    now: Instant,
    on_decide: Option<DecideCallback>,
    on_hover: Option<HoverCallback>,
}

impl ApprovalCard {
    /// Creates an approval card view from retained [`ApprovalCardState`].
    pub fn new(card: ApprovalCardState, now: Instant) -> Self {
        Self {
            card,
            now,
            on_decide: None,
            on_hover: None,
        }
    }

    /// Registers the decision callback invoked when the user approves or denies.
    #[must_use]
    pub fn on_decide(
        mut self,
        handler: impl Fn(Decision, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_decide = Some(Rc::new(handler));
        self
    }

    /// Registers the hover callback used to pause and resume expiration.
    #[must_use]
    pub fn on_hover_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ApprovalCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut snapshot = self.card;
        snapshot.advance(self.now);

        let req = snapshot.request();
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let surface = composer_surface(cx);
        let well_bg = code_well_surface(cx);
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let primary_hover = cx.theme().colors.primary_hover;
        let list_hover = cx.theme().list_hover;
        let danger = cx.theme().colors.danger;
        let mono = cx.theme().mono_font_family.clone();
        let risk_color = req.risk.color(cx);
        let remaining = snapshot.remaining();
        let fraction = snapshot.remaining_fraction();
        let paused = snapshot.is_hovered() && remaining.is_some();
        let resolved = snapshot.resolved();
        let is_resolved = resolved.is_some();

        let on_once = self.on_decide.clone();
        let on_session = self.on_decide.clone();
        let on_always = self.on_decide.clone();
        let on_deny = self.on_decide;
        let on_hover = self.on_hover;

        let focus_shadow = focus_ring(cx);

        v_flex()
            .id(gpui_kit::ElementId::from(format!(
                "approval-card-{}",
                req.id
            )))
            .w_full()
            .rounded(px(10.))
            .border_1()
            .border_color(if is_resolved {
                border
            } else {
                risk_color.opacity(0.35)
            })
            .bg(surface)
            .shadow(elevated_shadow(cx))
            .overflow_hidden()
            .on_hover(move |entered, window, cx| {
                if let Some(cb) = &on_hover {
                    cb(*entered, window, cx);
                }
            })
            .when_some(remaining, |card, _| {
                card.child(div().w_full().h(px(2.5)).bg(muted).child(
                    div().h_full().w(relative(fraction)).bg(if paused {
                        muted_fg
                    } else {
                        risk_color
                    }),
                ))
            })
            .child(
                v_flex()
                    .w_full()
                    .p_3()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .size(px(24.))
                                            .flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(6.))
                                            .bg(risk_color.opacity(0.12))
                                            .child(
                                                Icon::new(match req.risk {
                                                    Risk::Low => IconName::ShieldCheck,
                                                    Risk::Medium => IconName::Shield,
                                                    Risk::High | Risk::Critical => {
                                                        IconName::ShieldAlert
                                                    }
                                                })
                                                .size(px(13.))
                                                .text_color(risk_color),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::ChatMessage)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(req.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(risk_color.opacity(0.12))
                                            .typography(TypeRole::Metadata)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(risk_color)
                                            .child(req.risk.label()),
                                    ),
                            )
                            .when_some(remaining, |row, rem| {
                                let secs = rem.as_secs();
                                let label = if paused {
                                    format!("{secs}s · paused")
                                } else {
                                    format!("{secs}s")
                                };
                                row.child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap_1()
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(4.))
                                        .bg(muted)
                                        .items_center()
                                        .font_family(mono.clone())
                                        .typography(TypeRole::ToolOutput)
                                        .text_color(if paused { muted_fg } else { fg })
                                        .child(Icon::new(IconName::Clock).size(px(11.)))
                                        .child(label),
                                )
                            }),
                    )
                    .when(req.reason.is_some() || !req.details.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .p_2p5()
                                .gap_2()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(border)
                                .bg(well_bg)
                                .when_some(req.reason.clone(), |inner, reason| {
                                    inner.child(
                                        div()
                                            .font_family(mono.clone())
                                            .typography(TypeRole::Code)
                                            .text_color(fg)
                                            .child(reason),
                                    )
                                })
                                .when(!req.details.is_empty(), |inner| {
                                    inner.child(
                                        v_flex()
                                            .w_full()
                                            .gap_1()
                                            .when(req.reason.is_some(), |el| {
                                                el.pt_1p5().border_t_1().border_color(border)
                                            })
                                            .children(req.details.iter().map(|(label, value)| {
                                                h_flex()
                                                    .gap_2()
                                                    .items_start()
                                                    .typography(TypeRole::Compact)
                                                    .child(
                                                        div()
                                                            .w(px(82.))
                                                            .flex_shrink_0()
                                                            .text_color(muted_fg)
                                                            .child(label.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .font_family(mono.clone())
                                                            .typography(TypeRole::ToolOutput)
                                                            .text_color(fg)
                                                            .child(value.clone()),
                                                    )
                                            })),
                                    )
                                }),
                        )
                    })
                    .when(!is_resolved, |col| {
                        col.child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .id(format!("perm-allow-once-{}", req.id))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(4.))
                                                .h(px(24.))
                                                .px(px(10.))
                                                .py(px(7.))
                                                .rounded(px(6.))
                                                .bg(primary)
                                                .text_color(primary_fg)
                                                .typography(TypeRole::Compact)
                                                .font_weight(FontWeight::MEDIUM)
                                                .cursor(gpui_kit::CursorStyle::PointingHand)
                                                .shadow(focus_shadow.clone())
                                                .hover(move |s| s.bg(primary_hover))
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &on_once {
                                                        cb(Decision::AllowOnce, window, cx);
                                                    }
                                                })
                                                .child("Allow once"),
                                        )
                                        .child(
                                            div()
                                                .id(format!("perm-allow-session-{}", req.id))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(4.))
                                                .h(px(24.))
                                                .px(px(8.))
                                                .py(px(7.))
                                                .rounded(px(6.))
                                                .bg(border)
                                                .text_color(fg)
                                                .typography(TypeRole::Compact)
                                                .font_weight(FontWeight::MEDIUM)
                                                .cursor(gpui_kit::CursorStyle::PointingHand)
                                                .shadow(focus_shadow.clone())
                                                .hover(move |s| s.bg(list_hover))
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &on_session {
                                                        cb(Decision::AllowSession, window, cx);
                                                    }
                                                })
                                                .child("Allow session"),
                                        )
                                        .child(
                                            div()
                                                .id(format!("perm-allow-always-{}", req.id))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(4.))
                                                .h(px(24.))
                                                .px(px(8.))
                                                .py(px(7.))
                                                .rounded(px(6.))
                                                .bg(border)
                                                .text_color(muted_fg)
                                                .typography(TypeRole::Compact)
                                                .font_weight(FontWeight::MEDIUM)
                                                .cursor(gpui_kit::CursorStyle::PointingHand)
                                                .shadow(focus_shadow.clone())
                                                .hover(move |s| s.bg(list_hover).text_color(fg))
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &on_always {
                                                        cb(Decision::AllowAlways, window, cx);
                                                    }
                                                })
                                                .child("Always allow"),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(format!("perm-deny-{}", req.id))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(4.))
                                        .h(px(24.))
                                        .px(px(8.))
                                        .py(px(7.))
                                        .rounded(px(6.))
                                        .bg(border)
                                        .text_color(muted_fg)
                                        .typography(TypeRole::Compact)
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(gpui_kit::CursorStyle::PointingHand)
                                        .shadow(focus_shadow.clone())
                                        .hover(move |s| {
                                            s.bg(border)
                                                .border_1()
                                                .border_color(danger.opacity(0.4))
                                                .text_color(danger)
                                        })
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &on_deny {
                                                cb(Decision::Deny, window, cx);
                                            }
                                        })
                                        .child("Deny"),
                                ),
                        )
                    })
                    .when(is_resolved, |col| {
                        col.child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .typography(TypeRole::Metadata)
                                        .text_color(muted_fg)
                                        .child(match resolved {
                                            Some(Decision::AllowOnce) => "Allowed once".to_owned(),
                                            Some(Decision::AllowSession) => {
                                                "Allowed for session".to_owned()
                                            }
                                            Some(Decision::AllowAlways) => {
                                                "Always allowed".to_owned()
                                            }
                                            Some(Decision::Deny) => "Denied".to_owned(),
                                            None => String::new(),
                                        }),
                                )
                                .child(
                                    div()
                                        .typography(TypeRole::Metadata)
                                        .text_color(muted_fg)
                                        .child("Decision recorded"),
                                ),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn expiration_pauses_while_hovered_and_resumes_on_exit() {
        let t0 = Instant::now();
        let mut req = ApprovalRequest::new("e", "Send campaign email", Risk::Medium, t0);
        req.details = vec![("To".into(), "Customers – EU (42)".into())];
        req.expires_in = Some(Duration::from_secs(60));

        let mut card = ApprovalCardState::new(req);
        let t1 = t0 + Duration::from_secs(10);
        card.advance(t1);
        assert_eq!(card.remaining(), Some(Duration::from_secs(50)));

        card.set_hovered(true, t1);
        let t2 = t1 + Duration::from_secs(25);
        card.advance(t2);
        assert_eq!(card.remaining(), Some(Duration::from_secs(50)));

        card.set_hovered(false, t2);
        let t3 = t2 + Duration::from_secs(50);
        card.advance(t3);
        assert_eq!(card.remaining(), Some(Duration::ZERO));
        assert!(card.is_expired());
    }
}
