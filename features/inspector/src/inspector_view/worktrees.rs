//! Git worktrees sub-view.

use super::InspectorViewPanel;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;

impl InspectorViewPanel {
    pub(super) fn render_worktrees_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;
        let on_switch = self.on_switch_worktree.clone();

        v_flex()
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_3()
            .child(
                div().typography(TypeRole::Compact).text_color(muted_fg).child(
                    "Create isolated git worktrees to run parallel coding sessions without branch conflicts.",
                ),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2p5()
                            .py_1()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .child(Input::new(&self.worktree_branch_input).appearance(false)),
                    )
                    .child(
                        div()
                            .id("inspector-worktree-add")
                            .px_3()
                            .py_1p5()
                            .rounded(px(6.))
                            .bg(primary)
                            .text_color(primary_fg)
                            .typography(TypeRole::Metadata)
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .child("Create")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let branch = this
                                    .worktree_branch_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_owned();
                                if branch.is_empty() {
                                    return;
                                }
                                let Some(root) = this.workspace_path.clone() else {
                                    return;
                                };
                                let Some(handler) = this.on_git_add_worktree.clone() else {
                                    return;
                                };
                                let slug = branch.replace(['/', '\\', ' '], "-");
                                let target = root
                                    .parent()
                                    .unwrap_or(&root)
                                    .join(format!("wt-{slug}"));
                                let root_str = root.display().to_string();
                                let target_str = target.display().to_string();
                                handler(&root_str, &branch, &target_str, window, cx);
                            })),
                    ),
            )
            .when_some(self.git_action_status.clone(), |col, msg| {
                col.child(
                    div()
                        .px_2p5()
                        .py_1()
                        .rounded(px(6.))
                        .bg(muted)
                        .typography(TypeRole::Metadata)
                        .text_color(muted_fg)
                        .child(msg),
                )
            })
            .child(
                v_flex()
                    .id("inspector-worktrees-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_2()
                    .when(self.local_git.worktrees.is_empty(), |col| {
                        col.child(
                            div()
                                .typography(TypeRole::Compact)
                                .text_color(muted_fg)
                                .child("No git worktrees detected for this folder."),
                        )
                    })
                    .children(self.local_git.worktrees.iter().map(|wt| {
                        let switch_path = wt.path.clone();
                        let cb = on_switch.clone();
                        v_flex()
                            .p_2p5()
                            .gap_1()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(if wt.is_current { fg } else { border })
                            .bg(muted.opacity(0.45))
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                Icon::new(IconName::GitBranch)
                                                    .size(px(13.))
                                                    .text_color(fg),
                                            )
                                            .child(
                                                div()
                                                    .typography(TypeRole::Compact)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(if wt.branch.is_empty() {
                                                        "HEAD".to_owned()
                                                    } else {
                                                        wt.branch.clone()
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::Metadata)
                                            .text_color(muted_fg)
                                            .child(wt.head.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Metadata)
                                    .text_color(muted_fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(wt.path.clone()),
                            )
                            .when(!wt.is_current, |inner| {
                                inner.child(
                                    h_flex().justify_end().child(
                                        div()
                                            .id(ElementId::from(format!("wt-switch-{}", wt.path)))
                                            .px_2p5()
                                            .py_0p5()
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(border)
                                            .typography(TypeRole::Metadata)
                                            .text_color(fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg))
                                            .child("Open")
                                            .on_click(move |_, window, cx| {
                                                if let Some(handler) = &cb {
                                                    handler(&switch_path, window, cx);
                                                }
                                            }),
                                    ),
                                )
                            })
                    })),
            )
    }
}
