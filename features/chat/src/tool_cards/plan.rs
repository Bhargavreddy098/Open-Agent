//! Compact collapsible task plan timeline with progress rail.
//! Redesigned for compactness with smooth motion and reduced-motion support.

use gpui_kit::assets::IconName;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{PlanStatus, PlanStep};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::composer_surface;
use openagent_theme::{MotionDuration, motion_div, motion_fade_up};

/// Renders a sleek, collapsible task plan timeline with slim progress bar.
pub fn render_plan_timeline(
    steps: &[PlanStep],
    collapsed: bool,
    cx: &App,
    on_toggle: impl Fn(&mut gpui_kit::Window, &mut App) + 'static,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let muted = cx.theme().muted;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let hover_bg = cx.theme().list_hover;
    let success = cx.theme().colors.success;
    let info = cx.theme().colors.info;
    let danger = cx.theme().colors.danger;
    let mono = cx.theme().mono_font_family.clone();

    let done_count = steps
        .iter()
        .filter(|s| matches!(s.status, PlanStatus::Completed))
        .count();
    let total = steps.len().max(1);
    #[allow(clippy::cast_precision_loss)]
    let pct = (done_count as f32 / total as f32 * 100.0).clamp(0.0, 100.0);
    let all_done = done_count == steps.len() && !steps.is_empty();

    let body = v_flex()
        .px_2()
        .py_1p5()
        .gap_0p5()
        .border_t_1()
        .border_color(border)
        .children(steps.iter().enumerate().map(|(idx, step)| {
            let is_last = idx + 1 == steps.len();
            let (dot_color, text_color, icon) = match step.status {
                PlanStatus::Completed => (success, muted_fg, IconName::CircleCheck),
                PlanStatus::InProgress => (info, fg, IconName::LoaderCircle),
                PlanStatus::Failed => (danger, danger, IconName::CircleX),
                PlanStatus::Pending | _ => (muted_fg, muted_fg, IconName::CircleDot),
            };
            h_flex()
                .gap_2()
                .items_start()
                .child(
                    v_flex()
                        .w(px(14.))
                        .items_center()
                        .child(if matches!(step.status, PlanStatus::InProgress) {
                            Spinner::new()
                                .icon(Icon::new(icon))
                                .color(dot_color)
                                .into_any_element()
                        } else {
                            Icon::new(icon)
                                .size(px(12.))
                                .text_color(dot_color)
                                .into_any_element()
                        })
                        .when(!is_last, |rail| {
                            rail.child(div().w_px().h(px(10.)).bg(border))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .typography(TypeRole::Compact)
                        .font_weight(if matches!(step.status, PlanStatus::InProgress) {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(text_color)
                        .child(step.content.clone()),
                )
        }));

    v_flex()
        .w_full()
        .rounded(px(10.))
        .border_1()
        .border_color(border)
        .bg(composer_surface(cx))
        .overflow_hidden()
        .child(
            motion_div("plan-timeline-header")
                .tier(MotionDuration::Component)
                .child(
                    h_flex()
                        .id(ElementId::from("plan-timeline-header"))
                        .px_2()
                        .py_1p5()
                        .gap_2()
                        .justify_between()
                        .items_center()
                        .hover(move |s| s.bg(hover_bg))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    Icon::new(IconName::ListChecks)
                                        .size(px(13.))
                                        .text_color(if all_done { success } else { muted_fg }),
                                )
                                .child(
                                    div()
                                        .typography(TypeRole::Compact)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .child("Task plan"),
                                )
                                .child(
                                    div()
                                        .font_family(mono)
                                        .typography(TypeRole::ToolOutput)
                                        .text_color(muted_fg)
                                        .child(format!("{done_count}/{}", steps.len())),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .w(px(72.))
                                        .h(px(3.))
                                        .rounded_full()
                                        .bg(muted)
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .rounded_full()
                                                .bg(if all_done { success } else { info })
                                                .w(gpui_kit::relative(pct / 100.0)),
                                        ),
                                )
                                .child(
                                    Icon::new(if collapsed {
                                        IconName::ChevronRight
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .size(px(11.))
                                    .text_color(muted_fg),
                                ),
                        )
                        .on_click(move |_, window, cx| on_toggle(window, cx)),
                ),
        )
        .when(!collapsed, |col| {
            col.child(motion_fade_up("plan-timeline-body", 0, body))
        })
}
