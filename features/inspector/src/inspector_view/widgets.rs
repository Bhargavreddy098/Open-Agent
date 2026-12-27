use super::InspectorViewPanel;
use super::state::ActionRowSpec;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl InspectorViewPanel {
    pub(super) fn matches(&self, label: &str) -> bool {
        let needle = self.query.trim().to_lowercase();
        needle.is_empty() || label.to_lowercase().contains(&needle)
    }

    pub(super) fn render_count_pill(count: usize, cx: &Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_0p5()
            .rounded_full()
            .bg(cx.theme().muted)
            .typography(TypeRole::Metadata)
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(count.to_string())
    }

    pub(super) fn action_row(
        id: impl Into<ElementId>,
        spec: ActionRowSpec,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let bg = card_surface(cx);
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;

        h_flex()
            .id(id.into())
            .w_full()
            .py_1()
            .px_1()
            .gap_2()
            .items_center()
            .justify_between()
            .rounded(px(8.))
            .cursor(CursorStyle::PointingHand)
            .text_color(fg)
            .hover(move |s| s.bg(hover_bg))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .min_w_0()
                    .child(
                        Icon::new(spec.icon)
                            .size(px(15.))
                            .text_color(spec.icon_color),
                    )
                    .child(
                        div()
                            .typography(TypeRole::ChatMessage)
                            .font_weight(FontWeight::NORMAL)
                            .text_color(fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(spec.label),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .flex_shrink_0()
                    .when_some(spec.trailing_count, |r, count| {
                        r.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(muted)
                                .typography(TypeRole::Metadata)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted_fg)
                                .child(count.to_string()),
                        )
                    })
                    .when_some(spec.shortcut, |r, kbd| {
                        r.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(6.))
                                .bg(hover_bg)
                                .typography(TypeRole::Metadata)
                                .text_color(muted_fg)
                                .child(kbd),
                        )
                    })
                    .when(spec.chevron, |r| {
                        r.child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(13.5))
                                .text_color(muted_fg),
                        )
                    })
                    .when(!spec.chevron, |r| {
                        r.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(26.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .text_color(muted_fg)
                                .child(Icon::new(IconName::Ellipsis).size(px(13.))),
                        )
                    }),
            )
            .on_click(move |_, window, cx| on_click(window, cx))
    }
}
