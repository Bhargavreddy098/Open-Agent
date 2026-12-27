use super::InspectorViewPanel;
use gpui_kit::assets::IconName;
use gpui_kit::component::diff::{Diff, DiffMode};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::InspectorView;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::file_icon_for;

impl InspectorViewPanel {
    pub(super) fn render_changes_view(
        &self,
        view: InspectorView,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Icon::new(IconName::GitBranch)
                                    .size(px(13.))
                                    .text_color(muted_fg),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(if self.local_git.branch.is_empty() {
                                        "Not a git repo".to_owned()
                                    } else {
                                        self.local_git.branch.clone()
                                    }),
                            )
                            .when(!self.local_git.head.is_empty(), |r| {
                                r.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.))
                                        .bg(muted)
                                        .typography(TypeRole::Micro)
                                        .text_color(muted_fg)
                                        .child(self.local_git.head.clone()),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .id("inspector-diff-mode")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(border)
                                    .typography(TypeRole::Metadata)
                                    .text_color(muted_fg)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(if self.diff_mode == DiffMode::Split {
                                        "Split"
                                    } else {
                                        "Unified"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.diff_mode = if this.diff_mode == DiffMode::Split {
                                            DiffMode::Unified
                                        } else {
                                            DiffMode::Split
                                        };
                                        let next = this.diff_mode;
                                        this.diff_state.update(cx, |ds, cx| {
                                            ds.set_mode(next, cx);
                                        });
                                        cx.notify();
                                    })),
                            )
                            .when(!self.local_git.files.is_empty(), |r| {
                                r.child(
                                    div()
                                        .id("inspector-git-stage-all")
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(4.))
                                        .bg(muted)
                                        .typography(TypeRole::Metadata)
                                        .text_color(fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child("Stage all")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let Some(root) = this.workspace_path.clone() else {
                                                return;
                                            };
                                            let Some(handler) = this.on_git_stage_all.clone()
                                            else {
                                                return;
                                            };
                                            let root_str = root.display().to_string();
                                            handler(&root_str, cx);
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .id("inspector-git-refresh")
                                    .p_1()
                                    .rounded_full()
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::RefreshCw).size(px(13.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_git(cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when_some(self.git_action_status.clone(), |col, status| {
                col.child(
                    div()
                        .px_3()
                        .py_1()
                        .bg(muted)
                        .typography(TypeRole::Metadata)
                        .text_color(muted_fg)
                        .child(status),
                )
            })
            .when(!self.local_git.files.is_empty(), |col| {
                col.child(
                    h_flex()
                        .px_2p5()
                        .py_1p5()
                        .gap_1p5()
                        .items_center()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_2()
                                .py_0p5()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(border)
                                .child(Input::new(&self.commit_msg_input).appearance(false)),
                        )
                        .child(
                            div()
                                .id("inspector-git-commit")
                                .px_2p5()
                                .py_1()
                                .rounded(px(6.))
                                .bg(primary)
                                .text_color(primary_fg)
                                .typography(TypeRole::Metadata)
                                .font_weight(FontWeight::MEDIUM)
                                .cursor(CursorStyle::PointingHand)
                                .child("Commit")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let msg =
                                        this.commit_msg_input.read(cx).value().trim().to_owned();
                                    if msg.is_empty() {
                                        this.git_action_status =
                                            Some("Enter a commit message first.".to_owned());
                                        cx.notify();
                                        return;
                                    }
                                    let Some(root) = this.workspace_path.clone() else {
                                        return;
                                    };
                                    let Some(handler) = this.on_git_commit.clone() else {
                                        return;
                                    };
                                    let root_str = root.display().to_string();
                                    handler(&root_str, &msg, window, cx);
                                })),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("inspector-git-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .gap_3()
                    .when_some(self.local_git.error.clone(), |col, err| {
                        col.child(
                            div()
                                .typography(TypeRole::Compact)
                                .text_color(muted_fg)
                                .child(err),
                        )
                    })
                    .when(
                        self.local_git.error.is_none() && self.local_git.files.is_empty(),
                        |col| {
                            col.child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child("Working tree clean — no uncommitted changes."),
                            )
                        },
                    )
                    .when(!self.local_git.files.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .typography(TypeRole::Metadata)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(muted_fg)
                                        .child(format!(
                                            "CHANGED FILES ({})",
                                            self.local_git.files.len()
                                        )),
                                )
                                .children(self.local_git.files.iter().map(|f| {
                                    let ws = self.workspace_path.clone();
                                    let rel = f.path.clone();
                                    let (icon, _tone) = file_icon_for(&rel);
                                    h_flex()
                                        .id(ElementId::from(format!("git-file-{}", f.path)))
                                        .gap_1p5()
                                        .px_2p5()
                                        .py_0p5()
                                        .rounded(px(6.))
                                        .items_center()
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child(
                                            Icon::new(icon)
                                                .size(px(13.))
                                                .flex_shrink_0()
                                                .text_color(muted_fg),
                                        )
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(muted)
                                                .typography(TypeRole::Micro)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(fg)
                                                .child(f.status.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .typography(TypeRole::Compact)
                                                .text_color(fg)
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .child(f.path.clone()),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if let Some(root) = &ws {
                                                let full = root.join(&rel);
                                                this.open_file(full, rel.clone(), window, cx);
                                            }
                                        }))
                                })),
                        )
                    })
                    .when(
                        view == InspectorView::Changes && !self.local_git.diff.is_empty(),
                        |col| {
                            col.child(
                                div()
                                    .w_full()
                                    .h(px(360.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .child(
                                        Diff::new(&self.diff_state)
                                            .line_number(true)
                                            .sticky_header(true)
                                            .change_background(true)
                                            .h_full()
                                            .w_full(),
                                    ),
                            )
                        },
                    )
                    .when(
                        view == InspectorView::Review && !self.local_git.commits.is_empty(),
                        |col| {
                            col.child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .typography(TypeRole::Metadata)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(muted_fg)
                                            .child("RECENT COMMITS"),
                                    )
                                    .children(self.local_git.commits.iter().map(|c| {
                                        v_flex()
                                            .px_2()
                                            .py_1p5()
                                            .gap_0p5()
                                            .rounded(px(6.))
                                            .bg(muted.opacity(0.55))
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .justify_between()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .typography(TypeRole::Metadata)
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(cx.theme().colors.info)
                                                            .child(c.hash.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .typography(TypeRole::Micro)
                                                            .text_color(muted_fg)
                                                            .child(c.date.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .typography(TypeRole::Compact)
                                                    .text_color(fg)
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .child(c.subject.clone()),
                                            )
                                    })),
                            )
                        },
                    ),
            )
    }
}
