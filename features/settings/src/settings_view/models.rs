use super::SettingsView;
use super::widgets::{ModelTargetCallback, StrCallback};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::ModelConfig;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{card_surface, hairline_shadow};

impl SettingsView {
    pub(super) fn render_models_card(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let bg = card_surface(cx);
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let on_select: Option<StrCallback> = self.on_select_model.clone();
        let on_select_target: Option<ModelTargetCallback> = self.on_select_model_target.clone();
        let needle = self.model_filter.trim().to_lowercase();
        let filtered_models: Vec<&ModelConfig> = self
            .models
            .iter()
            .filter(|m| {
                needle.is_empty()
                    || m.id.to_lowercase().contains(&needle)
                    || m.name.to_lowercase().contains(&needle)
                    || m.provider.to_lowercase().contains(&needle)
            })
            .take(80)
            .collect();
        v_flex().when(!self.models.is_empty(), |col| {
            col.child(
                v_flex()
                    .p_4()
                    .gap_2p5()
                    .rounded(px(12.))
                    .bg(bg)
                    .shadow(hairline_shadow(cx))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .typography(TypeRole::ChatMessage)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(format!("Available Models ({})", self.models.len())),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Metadata)
                                    .text_color(muted_fg)
                                    .child(format!(
                                        "Active: {}",
                                        if self.settings.gateway.default_model.is_empty() {
                                            "none"
                                        } else {
                                            &self.settings.gateway.default_model
                                        }
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded(px(6.))
                            .bg(cx.theme().popover)
                            .shadow(hairline_shadow(cx))
                            .child(Input::new(&self.model_search_input).appearance(false)),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .children(filtered_models.into_iter().map(|model| {
                                let selected = self.settings.gateway.default_model == model.id
                                    && self
                                        .settings
                                        .gateway
                                        .default_provider_id
                                        .as_ref()
                                        .is_none_or(|pid| *pid == model.provider_id);
                                let mid = model.id.clone();
                                let pid = model.provider_id.as_str().to_owned();
                                let cb = on_select.clone();
                                let cb_target = on_select_target.clone();
                                let ctx_label = format!(
                                    "{}k ctx",
                                    model.effective_context_limit(
                                        self.settings.gateway.context_window_limit
                                    ) / 1000
                                );
                                let price_label =
                                    model.pricing.filter(|p| p.is_valid()).map_or_else(
                                        || "Unpriced".to_owned(),
                                        |p| {
                                            format!(
                                                "{}/{}",
                                                format_rate_usd(p.input_usd_micros_per_million),
                                                format_rate_usd(p.output_usd_micros_per_million),
                                            )
                                        },
                                    );
                                h_flex()
                                    .id(ElementId::from(format!(
                                        "pick-model-{}-{}",
                                        model.provider_id.as_str(),
                                        model.id
                                    )))
                                    .px_3()
                                    .py_2()
                                    .rounded(px(6.))
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .cursor(CursorStyle::PointingHand)
                                    .when(selected, |el| el.bg(active_bg))
                                    .when(!selected, |el| el.hover(move |s| s.bg(hover_bg)))
                                    .child(
                                        v_flex()
                                            .min_w_0()
                                            .flex_1()
                                            .gap_0p5()
                                            .child(
                                                h_flex()
                                                    .flex_wrap()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .typography(TypeRole::Compact)
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(fg)
                                                            .child(model.name.clone()),
                                                    )
                                                    .when(!model.provider.is_empty(), |r| {
                                                        r.child(
                                                            div()
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded_full()
                                                                .bg(muted)
                                                                .typography(TypeRole::Micro)
                                                                .text_color(muted_fg)
                                                                .child(model.provider.clone()),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .typography(TypeRole::Micro)
                                                            .text_color(muted_fg)
                                                            .child(ctx_label),
                                                    )
                                                    .child(
                                                        div()
                                                            .typography(TypeRole::Micro)
                                                            .text_color(muted_fg)
                                                            .child(price_label),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_wrap()
                                                    .gap_1()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .typography(TypeRole::Metadata)
                                                            .text_color(muted_fg)
                                                            .child(model.id.clone()),
                                                    )
                                                    .when(model.capabilities.tools, |r| {
                                                        r.child(
                                                            div()
                                                                .typography(TypeRole::Micro)
                                                                .text_color(muted_fg)
                                                                .child("· tools"),
                                                        )
                                                    })
                                                    .when(model.capabilities.reasoning, |r| {
                                                        r.child(
                                                            div()
                                                                .typography(TypeRole::Micro)
                                                                .text_color(muted_fg)
                                                                .child("· reasoning"),
                                                        )
                                                    })
                                                    .when(model.capabilities.vision_input, |r| {
                                                        r.child(
                                                            div()
                                                                .typography(TypeRole::Micro)
                                                                .text_color(muted_fg)
                                                                .child("· vision"),
                                                        )
                                                    })
                                                    .when(model.capabilities.prompt_caching, |r| {
                                                        r.child(
                                                            div()
                                                                .typography(TypeRole::Micro)
                                                                .text_color(muted_fg)
                                                                .child("· cache"),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .when(selected, |el| {
                                        el.child(
                                            Icon::new(IconName::Check).size(px(14.)).text_color(fg),
                                        )
                                    })
                                    .on_click(move |_, window, cx| {
                                        if let Some(handler) = &cb_target {
                                            handler(&pid, &mid, window, cx);
                                        } else if let Some(handler) = &cb {
                                            handler(&mid, window, cx);
                                        }
                                    })
                            })),
                    ),
            )
        })
    }
}

/// Formats a per-million-token USD price in integer micro-dollars without
/// floating-point drift, sign loss, or `i64` addition overflow.
fn format_rate_usd(micros: i64) -> String {
    let cents = micros.unsigned_abs().saturating_add(5_000) / 10_000;
    let sign = if micros < 0 && cents > 0 { "-" } else { "" };
    format!("{sign}${}.{:02}", cents / 100, cents % 100)
}

#[cfg(test)]
mod tests {
    use super::format_rate_usd;

    #[test]
    fn format_rate_usd_handles_rounding_signs_and_extremes() {
        assert_eq!(format_rate_usd(0), "$0.00");
        assert_eq!(format_rate_usd(5_000), "$0.01");
        assert_eq!(format_rate_usd(15_000), "$0.02");
        assert_eq!(format_rate_usd(1_500_000), "$1.50");
        assert_eq!(format_rate_usd(-5_000), "-$0.01");
        assert_eq!(format_rate_usd(-15_000), "-$0.02");
        assert_eq!(format_rate_usd(-1_005_000), "-$1.01");
        assert_eq!(format_rate_usd(i64::MAX), "$9223372036854.78");
        assert_eq!(format_rate_usd(i64::MIN), "-$9223372036854.78");
    }
}
