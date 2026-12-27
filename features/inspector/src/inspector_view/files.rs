use super::InspectorViewPanel;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::file_icon_for;

impl InspectorViewPanel {
    pub(super) fn render_files_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;
        let on_open_folder = self.on_open_folder.clone();
        let root_label = self.workspace_path.as_ref().map_or_else(
            || "No folder selected".to_owned(),
            |p| p.display().to_string(),
        );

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
                        div()
                            .flex_1()
                            .min_w_0()
                            .typography(TypeRole::Metadata)
                            .text_color(muted_fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(root_label),
                    )
                    .child(
                        div()
                            .id("inspector-files-refresh")
                            .p_1()
                            .rounded_full()
                            .cursor(CursorStyle::PointingHand)
                            .text_color(muted_fg)
                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                            .child(Icon::new(IconName::RefreshCw).size(px(13.)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_files(cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("inspector-files-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .gap_0p5()
                    .when(self.workspace_files.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .p_4()
                                .gap_3()
                                .items_start()
                                .child(
                                    div()
                                        .typography(TypeRole::Compact)
                                        .text_color(muted_fg)
                                        .child("No files found in the selected folder."),
                                )
                                .child(
                                    div()
                                        .id("inspector-files-open-folder")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(border)
                                        .typography(TypeRole::Compact)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child("Open folder")
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &on_open_folder {
                                                cb(window, cx);
                                            }
                                        }),
                                ),
                        )
                    })
                    .children(self.workspace_files.iter().map(|entry| {
                        let path = entry.full_path.clone();
                        let label = entry.rel_path.clone();
                        let row_id = format!("ws-file-{}", entry.rel_path);
                        let (f_icon, f_tone) = file_icon_for(&entry.rel_path);
                        h_flex()
                            .id(ElementId::from(row_id))
                            .w_full()
                            .px_2p5()
                            .py_1p5()
                            .gap_2()
                            .items_center()
                            .rounded(px(6.))
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .child(Icon::new(f_icon).size(px(13.)).text_color(f_tone.color(cx)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .typography(TypeRole::Compact)
                                    .text_color(fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(entry.rel_path.clone()),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_file(path.clone(), label.clone(), window, cx);
                            }))
                    })),
            )
    }

    pub(super) fn render_editor_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let border = cx.theme().border;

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
                        div()
                            .flex_1()
                            .min_w_0()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(self.open_file_label.clone()),
                    )
                    .when(self.open_file_path.is_some(), |row| {
                        row.child(
                            div()
                                .id("inspector-editor-save")
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(primary)
                                .text_color(primary_fg)
                                .typography(TypeRole::Metadata)
                                .font_weight(FontWeight::MEDIUM)
                                .cursor(CursorStyle::PointingHand)
                                .child("Save")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_active_file(cx);
                                })),
                        )
                    }),
            )
            .when_some(self.editor_status.clone(), |col, status| {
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
            .child(
                div().flex_1().min_h_0().p_2().child(
                    Textarea::new(&self.editor_state)
                        .appearance(false)
                        .h(px(600.)),
                ),
            )
    }
}
