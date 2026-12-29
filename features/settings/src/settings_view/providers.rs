use super::SettingsView;
use super::widgets::StrCallback;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{ProviderConnection, ProviderSourceKind};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{ButtonVariant, ControlSize, button, card_surface, hairline_shadow};

pub(super) fn visible_providers(providers: &[ProviderConnection]) -> Vec<&ProviderConnection> {
    providers
        .iter()
        .filter(|prov| {
            prov.effective_source_kind() != ProviderSourceKind::ManagedBackend
                && prov.id.as_str() != "managed"
                && prov.provider_preset.as_deref() != Some("Managed Gateway")
        })
        .collect()
}

impl SettingsView {
    pub(super) fn render_saved_providers(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let hover_bg = cx.theme().list_hover;
        let on_fetch: Option<StrCallback> = self.on_fetch_models.clone();
        let on_delete: Option<StrCallback> = self.on_delete_provider.clone();
        let visible = visible_providers(&self.providers);
        let visible_count = visible.len();
        v_flex().child(
            v_flex()
                .p_4()
                .gap_2p5()
                .rounded(px(12.))
                .bg(bg)
                .shadow(hairline_shadow(cx))
                .child(
                    div()
                        .typography(TypeRole::ChatMessage)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(format!(
                            "Saved Providers ({visible_count}) · Recorded Requests ({})",
                            self.usage.total_requests
                        )),
                )
                .children(visible.into_iter().map(|prov| {
                    let pid_fetch = prov.id.as_str().to_owned();
                    let pid_del = prov.id.as_str().to_owned();
                    let cb_fetch = on_fetch.clone();
                    let cb_del = on_delete.clone();
                    let source_label = prov.credential_source.label();
                    h_flex()
                        .p_2p5()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .typography(TypeRole::Compact)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(fg)
                                                .child(prov.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(muted)
                                                .typography(TypeRole::Micro)
                                                .text_color(muted_fg)
                                                .child(prov.api_kind.as_str()),
                                        )
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_full()
                                                .border_1()
                                                .border_color(border)
                                                .typography(TypeRole::Micro)
                                                .text_color(fg)
                                                .child(source_label),
                                        ),
                                )
                                .child(
                                    div()
                                        .typography(TypeRole::Metadata)
                                        .text_color(muted_fg)
                                        .child(prov.base_url.clone()),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    button(
                                        ElementId::from(format!("prov-fetch-{}", prov.id.as_str())),
                                        "Fetch models",
                                        ButtonVariant::Outline,
                                        ControlSize::Default,
                                        cx,
                                    )
                                    .on_click(
                                        move |_, window, cx| {
                                            if let Some(cb) = &cb_fetch {
                                                cb(&pid_fetch, window, cx);
                                            }
                                        },
                                    ),
                                )
                                .child(
                                    div()
                                        .id(ElementId::from(format!(
                                            "prov-del-{}",
                                            prov.id.as_str()
                                        )))
                                        .p_1p5()
                                        .rounded(px(6.))
                                        .cursor(CursorStyle::PointingHand)
                                        .text_color(muted_fg)
                                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        .child(Icon::new(IconName::Trash).size(px(13.)))
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &cb_del {
                                                cb(&pid_del, window, cx);
                                            }
                                        }),
                                ),
                        )
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::visible_providers;
    use openagent_protocol::messages::ApiKind;
    use openagent_protocol::{
        AuthHeaderMode, CredentialSource, ProviderConnection, ProviderId, ProviderSourceKind,
    };

    fn sample(id: &str, preset: Option<&str>, kind: ProviderSourceKind) -> ProviderConnection {
        ProviderConnection {
            id: ProviderId::new(id),
            connection_id: Some(id.to_owned()),
            name: id.to_owned(),
            base_url: "http://127.0.0.1:8080/v1".to_owned(),
            api_kind: ApiKind::OpenAiChatCompletions,
            provider_preset: preset.map(str::to_owned),
            source_kind: kind,
            auth_header_mode: AuthHeaderMode::Bearer,
            enabled: true,
            has_api_key: false,
            masked_api_key: None,
            credential_source: CredentialSource::None,
        }
    }

    #[test]
    fn visible_providers_excludes_managed_and_keeps_bifrost_and_byok() {
        let list = vec![
            sample(
                "managed",
                Some("Managed Gateway"),
                ProviderSourceKind::ManagedBackend,
            ),
            sample(
                "prov_bf",
                Some("Self-hosted Bifrost"),
                ProviderSourceKind::SelfHostedGateway,
            ),
            sample("prov_or", Some("OpenRouter"), ProviderSourceKind::Byok),
        ];
        let visible = visible_providers(&list);
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].id.as_str(), "prov_bf");
        assert_eq!(visible[1].id.as_str(), "prov_or");
    }
}
