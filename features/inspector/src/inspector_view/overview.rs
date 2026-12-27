//! Overview hub header, search bar, overflow menu, and tool action rows.

use super::InspectorViewPanel;
use super::state::ActionRowSpec;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::InspectorView;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;

impl InspectorViewPanel {
    pub(super) fn render_overview(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_plugins = self.on_open_plugins.clone();
        let on_new_session = self.on_new_session.clone();
        let on_hide = self.on_hide_panel.clone();
        let on_hide_tab = on_hide.clone();
        let changed_count = self
            .git_status
            .as_ref()
            .map_or(self.local_git.files.len(), |git| git.files.len());
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let popover_bg = cx.theme().popover;
        let info = cx.theme().colors.info;
        let success = cx.theme().colors.success;

        v_flex()
            .id("inspector-overview-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_4()
            // Top inspector tab bar matching Stitch Screen 2
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                h_flex()
                                    .id("inspector-tab-overview")
                                    .px_2()
                                    .py_1()
                                    .gap_2()
                                    .items_center()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(bg)
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Overview")
                                    .child(
                                        Icon::new(IconName::X)
                                            .size(px(12.))
                                            .text_color(muted_fg),
                                    )
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_hide_tab {
                                            cb(window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id("inspector-new-side-tab")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.))
                                    .rounded(px(8.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::Plus).size(px(14.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_view(InspectorView::SideQuestion, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .id("inspector-overflow")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.))
                                    .rounded(px(8.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::EllipsisVertical).size(px(14.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.menu_open = !this.menu_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("inspector-close-panel")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.))
                                    .rounded(px(8.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::X).size(px(14.)))
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_hide {
                                            cb(window, cx);
                                        }
                                    }),
                            ),
                    ),
            )
            // Search / Address bar matching Stitch Screen 2
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(36.))
                            .px_2p5()
                            .gap_2()
                            .items_center()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(Icon::new(IconName::Globe).size(px(15.)).text_color(info))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.search_input).appearance(false)),
                            ),
                    )
                    .when(self.menu_open, |col| {
                        let on_hide_menu = self.on_hide_panel.clone();
                        col.child(
                            v_flex()
                                .p_1p5()
                                .gap_0p5()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(border)
                                .bg(popover_bg)
                                .child(
                                    div()
                                        .id("inspector-menu-new-session")
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(px(6.))
                                        .typography(TypeRole::ChatMessage)
                                        .text_color(fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child("New session")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.menu_open = false;
                                            if let Some(cb) = on_new_session.clone() {
                                                window.defer(cx, move |window, cx| {
                                                    cb(window, cx);
                                                });
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("inspector-menu-review")
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(px(6.))
                                        .typography(TypeRole::ChatMessage)
                                        .text_color(fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child("PR & Branch Review")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Review, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("inspector-menu-hide")
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(px(6.))
                                        .typography(TypeRole::ChatMessage)
                                        .text_color(fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child("Hide panel")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.menu_open = false;
                                            if let Some(cb) = on_hide_menu.clone() {
                                                window.defer(cx, move |window, cx| {
                                                    cb(window, cx);
                                                });
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                    }),
            )
            // Tools section matching Stitch Screen 2
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .px_1()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_fg)
                            .child("Tools"),
                    )
                    .when(self.matches("Terminal"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-terminal",
                            ActionRowSpec {
                                icon: IconName::SquareTerminal,
                                icon_color: success,
                                label: "Terminal",
                                shortcut: Some("^`"),
                                trailing_count: None,
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Terminal, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Browser"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-browser",
                            ActionRowSpec {
                                icon: IconName::Globe,
                                icon_color: info,
                                label: "Browser",
                                shortcut: None,
                                trailing_count: None,
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Preview, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Open File"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-open-file",
                            ActionRowSpec {
                                icon: IconName::File,
                                icon_color: info,
                                label: "Open File",
                                shortcut: None,
                                trailing_count: None,
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Files, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Review"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-review",
                            ActionRowSpec {
                                icon: IconName::FilePlusCorner,
                                icon_color: muted_fg,
                                label: "Review",
                                shortcut: None,
                                trailing_count: (changed_count > 0).then_some(changed_count),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Changes, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Side Question"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-side-question",
                            ActionRowSpec {
                                icon: IconName::MessageSquarePlus,
                                icon_color: muted_fg,
                                label: "Side Question",
                                shortcut: None,
                                trailing_count: (!self.side_questions.is_empty())
                                    .then_some(self.side_questions.len()),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::SideQuestion, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Worktrees"), |col| {
                        let entity = cx.entity().downgrade();
                        let wt_count = self.local_git.worktrees.len();
                        col.child(Self::action_row(
                            "inspector-action-worktrees",
                            ActionRowSpec {
                                icon: IconName::FolderGit2,
                                icon_color: muted_fg,
                                label: "Worktrees",
                                shortcut: None,
                                trailing_count: (wt_count > 0).then_some(wt_count),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Worktrees, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Checkpoints"), |col| {
                        let entity = cx.entity().downgrade();
                        let cp_count = self.checkpoints.len();
                        col.child(Self::action_row(
                            "inspector-action-checkpoints",
                            ActionRowSpec {
                                icon: IconName::Clock,
                                icon_color: muted_fg,
                                label: "Checkpoints",
                                shortcut: None,
                                trailing_count: (cp_count > 0).then_some(cp_count),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Checkpoints, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Automations"), |col| {
                        let entity = cx.entity().downgrade();
                        let auto_count = self.automations.len();
                        col.child(Self::action_row(
                            "inspector-action-automations",
                            ActionRowSpec {
                                icon: IconName::Zap,
                                icon_color: muted_fg,
                                label: "Automations",
                                shortcut: None,
                                trailing_count: (auto_count > 0).then_some(auto_count),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Automations, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Plugins"), |col| {
                        let cb = on_plugins.clone();
                        col.child(Self::action_row(
                            "inspector-action-plugins",
                            ActionRowSpec {
                                icon: IconName::Puzzle,
                                icon_color: muted_fg,
                                label: "Plugins",
                                shortcut: None,
                                trailing_count: (self.plugins_count > 0)
                                    .then_some(self.plugins_count),
                                chevron: true,
                            },
                            cx,
                            move |window, cx| {
                                if let Some(handler) = &cb {
                                    handler(window, cx);
                                }
                            },
                        ))
                    }),
            )
            .child(self.render_subagents_section(cx))
            .child(self.render_background_tasks_section(cx))
    }
}
