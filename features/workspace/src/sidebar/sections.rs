//! Scrollable sidebar sections: Pinned chats, Projects tree, and Chats/Archived list.

use super::SidebarView;
use super::helpers::{SidebarColors, SimpleCallback, WorkspaceCallback};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{ExecutionEnv, Session};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;

impl SidebarView {
    pub(super) fn render_pinned_section(
        &self,
        pinned_sessions: Vec<&Session>,
        now_ms: u64,
        colors: SidebarColors,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .gap_0p5()
            .child(
                div()
                    .px_2()
                    .pb_0p5()
                    .typography(TypeRole::Navigation)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.muted_fg)
                    .child("Pinned"),
            )
            .children(
                pinned_sessions
                    .into_iter()
                    .map(|s| self.render_chat_item(s, false, now_ms, colors, cx)),
            )
    }

    pub(super) fn render_projects_section(
        &self,
        other_sessions: &[&Session],
        now_ms: u64,
        colors: SidebarColors,
        on_folder_add: Option<&SimpleCallback>,
        on_select_ws: Option<&WorkspaceCallback>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let on_folder_add = on_folder_add.cloned();
        let on_select_ws = on_select_ws.cloned();
        v_flex()
            .gap_0p5()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .px_2()
                    .pb_0p5()
                    .child(
                        div()
                            .typography(TypeRole::Navigation)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.muted_fg)
                            .child("Projects"),
                    )
                    .child(
                        div()
                            .id("sidebar-add-workspace")
                            .p_0p5()
                            .rounded(px(4.))
                            .cursor(CursorStyle::PointingHand)
                            .text_color(colors.muted_fg)
                            .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                            .child(Icon::new(IconName::Plus).size(px(12.)))
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_folder_add {
                                    cb(window, cx);
                                }
                            }),
                    ),
            )
            .when(self.workspaces.is_empty(), |col| {
                let on_empty_add = self.on_open_folder.clone();
                col.child(
                    h_flex()
                        .id("sidebar-empty-workspace")
                        .w_full()
                        .h(px(30.))
                        .px_2()
                        .gap_2()
                        .items_center()
                        .rounded(px(8.))
                        .cursor(CursorStyle::PointingHand)
                        .text_color(colors.muted_fg)
                        .hover(move |s| s.bg(colors.active_bg).text_color(colors.fg))
                        .child(Icon::new(IconName::FolderPlus).size(px(14.)))
                        .child(div().typography(TypeRole::ChatMessage).child("Add folder…"))
                        .on_click(move |_, window, cx| {
                            if let Some(cb) = &on_empty_add {
                                cb(window, cx);
                            }
                        }),
                )
            })
            .children(self.workspaces.iter().map(|ws| {
                let ws_id = ws.id.clone();
                let ws_id_toggle = ws.id.clone();
                let expanded = self.expanded_workspaces.contains(&ws.id);
                let is_active = self.active_workspace.as_ref() == Some(&ws.id);
                let cb = on_select_ws.clone();
                let folder_icon = if expanded {
                    IconName::FolderOpen
                } else {
                    IconName::Folder
                };
                let children: Vec<&Session> = other_sessions
                    .iter()
                    .copied()
                    .filter(|s| s.workspace_id.as_ref() == Some(&ws.id))
                    .collect();
                let child_count = children.len();

                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .id(ElementId::from(format!("workspace-row-{}", ws.id.as_str())))
                            .w_full()
                            .h(px(30.))
                            .px_2()
                            .gap_2()
                            .items_center()
                            .rounded(px(8.))
                            .cursor(CursorStyle::PointingHand)
                            .text_color(colors.fg)
                            .hover(move |s| s.bg(colors.active_bg))
                            .child(
                                Icon::new(folder_icon)
                                    .size(px(14.5))
                                    .flex_shrink_0()
                                    .text_color(colors.info),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .typography(TypeRole::ChatMessage)
                                    .font_weight(if is_active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(ws.name.clone()),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Navigation)
                                    .text_color(colors.muted_fg)
                                    .child(child_count.to_string()),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !this.expanded_workspaces.remove(&ws_id_toggle) {
                                    this.expanded_workspaces.insert(ws_id_toggle.clone());
                                }
                                if let Some(handler) = &cb {
                                    handler(&ws_id, window, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .when(expanded && !children.is_empty(), |sub| {
                        sub.child(
                            v_flex()
                                .ml(px(15.))
                                .pl_2p5()
                                .border_l_1()
                                .border_color(colors.border)
                                .gap_0p5()
                                .children(
                                    children.into_iter().map(|s| {
                                        self.render_chat_item(s, true, now_ms, colors, cx)
                                    }),
                                ),
                        )
                    })
            }))
    }

    pub(super) fn render_chats_section(
        &self,
        loose_chats: Vec<&Session>,
        is_cloud: bool,
        now_ms: u64,
        colors: SidebarColors,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .gap_0p5()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .px_2()
                    .pb_0p5()
                    .child(
                        div()
                            .typography(TypeRole::Navigation)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.muted_fg)
                            .child(if self.show_archived {
                                "Archived"
                            } else {
                                "Chats"
                            }),
                    )
                    .child(
                        div()
                            .id("sidebar-toggle-archived")
                            .typography(TypeRole::Metadata)
                            .text_color(colors.muted_fg)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.text_color(colors.fg))
                            .child(if self.show_archived {
                                "Active"
                            } else {
                                "Archived"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_archived = !this.show_archived;
                                this.renaming_session = None;
                                this.rename_original_title.clear();
                                this.confirm_delete_session = None;
                                this.hovered_session = None;
                                cx.notify();
                            })),
                    ),
            )
            .when(loose_chats.is_empty(), |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .px_2()
                        .py_2()
                        .gap_1p5()
                        .child(
                            div()
                                .typography(TypeRole::Navigation)
                                .text_color(colors.muted_fg)
                                .child(if is_cloud {
                                    "Cloud sessions aren't configured yet."
                                } else if self.show_archived {
                                    "No archived chats."
                                } else {
                                    "No chats yet."
                                }),
                        )
                        .when(is_cloud, |v| {
                            v.child(
                                div()
                                    .id("sidebar-back-to-local")
                                    .typography(TypeRole::Navigation)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.info)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Switch to Local")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.env_filter = ExecutionEnv::Local;
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            })
            .children(
                loose_chats
                    .into_iter()
                    .map(|s| self.render_chat_item(s, false, now_ms, colors, cx)),
            )
    }
}
