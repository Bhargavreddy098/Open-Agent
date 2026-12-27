use super::SettingsView;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, ElementId, FontWeight, IntoElement, ParentElement as _, Styled as _, div, px,
};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, ProviderSaveRequest, ProviderSourceKind};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{ButtonVariant, ControlSize, button, card_surface, hairline_shadow};

pub(super) struct ProviderPresetSpec {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
    pub(super) url: &'static str,
    pub(super) api_kind: ApiKind,
    pub(super) source_kind: ProviderSourceKind,
    pub(super) auth_mode: AuthHeaderMode,
    pub(super) preset: Option<&'static str>,
    pub(super) env_var: Option<&'static str>,
    pub(super) placeholder: &'static str,
}

pub(super) const PROVIDER_PRESETS: &[ProviderPresetSpec] = &[
    ProviderPresetSpec {
        id: "preset-bifrost",
        label: "Self-hosted Bifrost",
        url: "http://127.0.0.1:8080/v1",
        api_kind: ApiKind::OpenAiChatCompletions,
        source_kind: ProviderSourceKind::SelfHostedGateway,
        auth_mode: AuthHeaderMode::BifrostVirtualKey,
        preset: Some("Self-hosted Bifrost"),
        env_var: None,
        placeholder: "bf-vk-... (optional on loopback if BIFROST_VIRTUAL_KEY is set)",
    },
    ProviderPresetSpec {
        id: "preset-openai",
        label: "OpenAI",
        url: "https://api.openai.com/v1",
        api_kind: ApiKind::OpenAiResponses,
        source_kind: ProviderSourceKind::Byok,
        auth_mode: AuthHeaderMode::Bearer,
        preset: Some("OpenAI"),
        env_var: Some("OPENAI_API_KEY"),
        placeholder: "sk-...",
    },
    ProviderPresetSpec {
        id: "preset-anthropic",
        label: "Anthropic",
        url: "https://api.anthropic.com",
        api_kind: ApiKind::AnthropicMessages,
        source_kind: ProviderSourceKind::Byok,
        auth_mode: AuthHeaderMode::ApiKeyHeader,
        preset: Some("Anthropic"),
        env_var: Some("ANTHROPIC_API_KEY"),
        placeholder: "sk-ant-...",
    },
    ProviderPresetSpec {
        id: "preset-gemini",
        label: "Gemini",
        url: "https://generativelanguage.googleapis.com",
        api_kind: ApiKind::GeminiGenerateContent,
        source_kind: ProviderSourceKind::Byok,
        auth_mode: AuthHeaderMode::GoogleApiKeyHeader,
        preset: Some("Gemini"),
        env_var: Some("GEMINI_API_KEY"),
        placeholder: "AIza...",
    },
    ProviderPresetSpec {
        id: "preset-openrouter",
        label: "OpenRouter",
        url: "https://openrouter.ai/api/v1",
        api_kind: ApiKind::OpenAiChatCompletions,
        source_kind: ProviderSourceKind::Byok,
        auth_mode: AuthHeaderMode::Bearer,
        preset: Some("OpenRouter"),
        env_var: Some("OPENROUTER_API_KEY"),
        placeholder: "sk-or-v1-...",
    },
    ProviderPresetSpec {
        id: "preset-custom",
        label: "Custom",
        url: "",
        api_kind: ApiKind::OpenAiChatCompletions,
        source_kind: ProviderSourceKind::Byok,
        auth_mode: AuthHeaderMode::Bearer,
        preset: None,
        env_var: None,
        placeholder: "API key...",
    },
];

/// Returns the status badge text for the optional dev-only managed backend card.
///
/// Never reports `"Available (dev-only)"` while syncing or before synchronization succeeds.
pub(super) fn managed_status_badge(available: bool, status: Option<&str>) -> &'static str {
    if status.is_some_and(|s| s.starts_with("Syncing")) {
        "Syncing…"
    } else if available {
        "Available (dev-only)"
    } else if status.is_none_or(|s| s.starts_with("Optional")) {
        "Not configured"
    } else {
        "Unavailable"
    }
}

/// Returns whether switching presets should clear the API key input and reset it to masked.
pub(super) fn should_reset_api_key_state(
    current_source: ProviderSourceKind,
    next_source: ProviderSourceKind,
    current_preset: Option<&str>,
    next_preset: Option<&str>,
) -> bool {
    current_source != next_source || current_preset != next_preset
}

pub(super) fn build_provider_save_request(
    name: String,
    base_url: String,
    api_key: String,
    api_kind: ApiKind,
    source_kind: ProviderSourceKind,
    auth_mode: AuthHeaderMode,
    preset: Option<String>,
) -> ProviderSaveRequest {
    let effective_auth = if source_kind == ProviderSourceKind::SelfHostedGateway {
        auth_mode
    } else {
        AuthHeaderMode::default_for_api_kind(api_kind)
    };
    let mut req = ProviderSaveRequest::new(name, base_url, api_kind, effective_auth)
        .with_source_kind(source_kind);
    if let Some(p) = preset {
        req = req.with_provider_preset(p);
    }
    if !api_key.trim().is_empty() {
        req = req.with_api_key(api_key);
    }
    req
}

impl SettingsView {
    pub(super) fn render_gateway_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let bg = card_surface(cx);
        let success = cx.theme().colors.success;
        let on_save = self.on_save_provider.clone();
        let on_save_req = self.on_save_provider_request.clone();

        let active_env_var = PROVIDER_PRESETS
            .iter()
            .find(|p| p.preset.is_some() && self.provider_preset.as_deref() == p.preset)
            .and_then(|p| p.env_var)
            .filter(|name| self.detected_env_vars.iter().any(|v| v == *name));

        let api_kinds: &[(ApiKind, &str)] = &[
            (ApiKind::OpenAiChatCompletions, "Chat Completions"),
            (ApiKind::OpenAiResponses, "Responses"),
            (ApiKind::AnthropicMessages, "Anthropic Messages"),
            (ApiKind::GeminiGenerateContent, "Gemini"),
        ];
        let managed_count = self
            .models
            .iter()
            .filter(|model| model.provider_id.as_str() == "managed")
            .count();
        let managed_badge =
            managed_status_badge(self.managed_available, self.managed_status.as_deref());

        v_flex()
            .gap_6()
            .child(Self::section_header(
                "Providers & Models",
                Some("Connect directly to a self-hosted Bifrost gateway, add direct BYOK providers (OS keychain), or opt in to the dev-only managed backend via OPENAGENT_MANAGED_GATEWAY_URL."),
                cx,
            ))
            .child(
                v_flex()
                    .p_4()
                    .gap_2p5()
                    .rounded(px(12.))
                    .bg(bg)
                    .shadow(hairline_shadow(cx))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_start()
                            .gap_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                Icon::new(IconName::Server)
                                                    .size(px(15.))
                                                    .flex_shrink_0()
                                                    .text_color(fg),
                                            )
                                            .child(
                                                div()
                                                    .typography(TypeRole::ChatMessage)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(fg)
                                                    .child("Managed Models"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .typography(TypeRole::Compact)
                                            .text_color(muted_fg)
                                            .child(
                                                "Optional development-only proxy backend. Activated only when OPENAGENT_MANAGED_GATEWAY_URL is set.",
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(7.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(if self.managed_available {
                                                success
                                            } else {
                                                muted_fg.opacity(0.5)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .whitespace_nowrap()
                                            .typography(TypeRole::Metadata)
                                            .text_color(if self.managed_available {
                                                fg
                                            } else {
                                                muted_fg
                                            })
                                            .child(managed_badge),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .typography(TypeRole::Compact)
                            .text_color(muted_fg)
                            .child(match &self.managed_status {
                                Some(status) => status.clone(),
                                None => format!("{managed_count} managed model(s) in catalog."),
                            }),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .typography(TypeRole::ChatMessage)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child("Direct & self-hosted providers"),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(PROVIDER_PRESETS.iter().map(|spec| {
                                let active = self.provider_preset.as_deref() == spec.preset
                                    && spec.preset.is_some();
                                let env_ready = spec.env_var.is_some_and(|name| {
                                    self.detected_env_vars.iter().any(|v| v == name)
                                });
                                let lbl = if spec.label == "Self-hosted Bifrost" {
                                    "Bifrost (Local)".to_owned()
                                } else if spec.label == "Custom" {
                                    String::new()
                                } else {
                                    spec.label.to_owned()
                                };
                                let u = spec.url.to_owned();
                                let ak = spec.api_kind;
                                let sk = spec.source_kind;
                                let am = spec.auth_mode;
                                let pr = spec.preset.map(str::to_owned);
                                let ph = spec.placeholder.to_owned();
                                let kind = if active {
                                    ButtonVariant::Outline
                                } else {
                                    ButtonVariant::Ghost
                                };
                                button(
                                    ElementId::from(spec.id),
                                    spec.label,
                                    kind,
                                    ControlSize::Default,
                                    cx,
                                )
                                .when(env_ready, |el| {
                                    el.child(
                                        div()
                                            .ml_1()
                                            .size(px(6.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(success),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.provider_name.update(cx, |i, cx| {
                                        i.set_value(&lbl, window, cx);
                                    });
                                    this.provider_base_url.update(cx, |i, cx| {
                                        i.set_value(&u, window, cx);
                                    });
                                    if should_reset_api_key_state(
                                        this.provider_source_kind,
                                        sk,
                                        this.provider_preset.as_deref(),
                                        pr.as_deref(),
                                    ) {
                                        this.provider_api_key.update(cx, |i, cx| {
                                            i.set_value("", window, cx);
                                            i.set_masked(true, window, cx);
                                        });
                                    }
                                    this.provider_api_key.update(cx, |i, cx| {
                                        i.set_placeholder(ph.clone(), window, cx);
                                    });
                                    this.provider_api_kind = ak;
                                    this.provider_source_kind = sk;
                                    this.provider_auth_mode = am;
                                    this.provider_preset.clone_from(&pr);
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .rounded(px(12.))
                            .bg(bg)
                            .shadow(hairline_shadow(cx))
                            .child(
                                Form::new()
                                    .child(
                                        Field::new()
                                            .label("Name")
                                            .child(Input::new(&self.provider_name)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("Base URL")
                                            .child(Input::new(&self.provider_base_url)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("API Format")
                                            .child(
                                                h_flex().flex_wrap().gap_1p5().children(
                                                    api_kinds.iter().map(|(kind, label)| {
                                                        let selected =
                                                            self.provider_api_kind == *kind;
                                                        let k = *kind;
                                                        let kind_style = if selected {
                                                            ButtonVariant::Outline
                                                        } else {
                                                            ButtonVariant::Ghost
                                                        };
                                                        button(
                                                            ElementId::from(format!(
                                                                "prov-api-kind-{}",
                                                                kind.as_str()
                                                            )),
                                                            *label,
                                                            kind_style,
                                                        ControlSize::Default,
                                                        cx,
                                                    )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.provider_api_kind = k;
                                                                if this.provider_source_kind
                                                                    != ProviderSourceKind::SelfHostedGateway
                                                                {
                                                                    this.provider_auth_mode =
                                                                        AuthHeaderMode::default_for_api_kind(k);
                                                                }
                                                                cx.notify();
                                                            },
                                                        ))
                                                    }),
                                                ),
                                            ),
                                    )
                                    .child(
                                        Field::new()
                                            .label("API Key / Virtual Key (stored in the OS keychain)")
                                            .child(
                                                v_flex()
                                                    .gap_1p5()
                                                    .child(
                                                        Input::new(&self.provider_api_key)
                                                            .mask_toggle(),
                                                    )
                                                    .when_some(
                                                        self.credential_warning.clone(),
                                                        |col, warning| {
                                                            col.child(
                                                                h_flex()
                                                                    .px_2p5()
                                                                    .py_1p5()
                                                                    .gap_1p5()
                                                                    .items_center()
                                                                    .rounded(px(7.))
                                                                    .border_1()
                                                                    .border_color(cx.theme().border)
                                                                    .bg(cx.theme().muted)
                                                                    .typography(TypeRole::Compact)
                                                                    .text_color(fg)
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .child(warning),
                                                                    ),
                                                            )
                                                        },
                                                    )
                                                    .when_some(active_env_var, |col, var_name| {
                                                        col.child(
                                                            h_flex()
                                                                .px_2p5()
                                                                .py_1p5()
                                                                .gap_1p5()
                                                                .items_center()
                                                                .rounded(px(7.))
                                                                .border_1()
                                                                .border_color(
                                                                    success.opacity(0.32),
                                                                )
                                                                .bg(success.opacity(0.08))
                                                                .typography(TypeRole::Compact)
                                                                .text_color(fg)
                                                                .child(
                                                                    Icon::new(
                                                                        IconName::CircleCheck,
                                                                    )
                                                                    .size(px(13.))
                                                                    .flex_shrink_0()
                                                                    .text_color(success),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .child(format!(
                                                                            "Detected {var_name} — leave blank to use it, or enter a key to override."
                                                                        )),
                                                                ),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .footer(
                                        button(
                                            "settings-save-fetch-models",
                                            if self.fetching_models {
                                                "Fetching models…"
                                            } else {
                                                "Save & Fetch Models"
                                            },
                                            ButtonVariant::Primary,
                                        ControlSize::Default,
                                        cx,
                                    )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let name = this
                                                    .provider_name
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_owned();
                                                let base_url = this
                                                    .provider_base_url
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_owned();
                                                let api_key = this
                                                    .provider_api_key
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_owned();
                                                if name.is_empty() || base_url.is_empty() {
                                                    this.provider_status = Some(
                                                        "Enter both Name and Base URL.".to_owned(),
                                                    );
                                                    cx.notify();
                                                    return;
                                                }
                                                let req = build_provider_save_request(
                                                    name.clone(),
                                                    base_url.clone(),
                                                    api_key.clone(),
                                                    this.provider_api_kind,
                                                    this.provider_source_kind,
                                                    this.provider_auth_mode,
                                                    this.provider_preset.clone(),
                                                );
                                                if let Some(cb) = on_save_req.clone() {
                                                    window.defer(cx, move |window, cx| {
                                                        cb(&req, window, cx);
                                                    });
                                                } else if let Some(cb) = on_save.clone() {
                                                    window.defer(cx, move |window, cx| {
                                                        cb(&name, &base_url, &api_key, window, cx);
                                                    });
                                                }
                                            })),
                                    ),
                            )
                            .when_some(self.provider_status.clone(), |col, status| {
                                col.child(
                                    div()
                                        .p_2p5()
                                        .rounded(px(8.))
                                        .bg(cx.theme().muted)
                                        .typography(TypeRole::Compact)
                                        .text_color(fg)
                                        .child(status),
                                )
                            }),
                    ),
            )
            .child(self.render_saved_providers(cx))
            .when(!self.models.is_empty(), |col| {
                col.child(self.render_models_card(cx))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{PROVIDER_PRESETS, build_provider_save_request};
    use openagent_protocol::messages::ApiKind;
    use openagent_protocol::{AuthHeaderMode, ProviderSourceKind};

    #[test]
    fn presets_include_self_hosted_bifrost_with_virtual_key_auth() {
        let bf = PROVIDER_PRESETS
            .iter()
            .find(|p| p.label == "Self-hosted Bifrost");
        assert!(bf.is_some());
        if let Some(bf) = bf {
            assert_eq!(bf.url, "http://127.0.0.1:8080/v1");
            assert_eq!(bf.api_kind, ApiKind::OpenAiChatCompletions);
            assert_eq!(bf.source_kind, ProviderSourceKind::SelfHostedGateway);
            assert_eq!(bf.auth_mode, AuthHeaderMode::BifrostVirtualKey);
        }
    }

    #[test]
    fn build_provider_save_request_preserves_bifrost_mode_and_key() {
        let req = build_provider_save_request(
            "Bifrost (Local)".to_owned(),
            "http://127.0.0.1:8080/v1".to_owned(),
            "bf-test-vk".to_owned(),
            ApiKind::OpenAiChatCompletions,
            ProviderSourceKind::SelfHostedGateway,
            AuthHeaderMode::BifrostVirtualKey,
            Some("Self-hosted Bifrost".to_owned()),
        );
        assert_eq!(req.source_kind(), ProviderSourceKind::SelfHostedGateway);
        assert_eq!(req.auth_header_mode(), AuthHeaderMode::BifrostVirtualKey);
        assert_eq!(req.api_key(), Some("bf-test-vk"));

        let byok = build_provider_save_request(
            "Anthropic".to_owned(),
            "https://api.anthropic.com".to_owned(),
            String::new(),
            ApiKind::AnthropicMessages,
            ProviderSourceKind::Byok,
            AuthHeaderMode::BifrostVirtualKey,
            Some("Anthropic".to_owned()),
        );
        assert_eq!(byok.source_kind(), ProviderSourceKind::Byok);
        assert_eq!(byok.auth_header_mode(), AuthHeaderMode::ApiKeyHeader);
        assert_eq!(byok.api_key(), None);
    }

    #[test]
    fn managed_status_badge_never_shows_available_while_syncing() {
        use super::managed_status_badge;
        assert_eq!(
            managed_status_badge(false, Some("Syncing managed models…")),
            "Syncing…"
        );
        assert_eq!(
            managed_status_badge(true, Some("Managed models synced (12 available).")),
            "Available (dev-only)"
        );
        assert_eq!(managed_status_badge(false, None), "Not configured");
        assert_eq!(
            managed_status_badge(
                false,
                Some("Optional (dev-only). Set OPENAGENT_MANAGED_GATEWAY_URL to enable.")
            ),
            "Not configured"
        );
        assert_eq!(
            managed_status_badge(false, Some("Connection refused")),
            "Unavailable"
        );
    }

    #[test]
    fn should_reset_api_key_state_when_preset_or_source_changes() {
        use super::should_reset_api_key_state;
        assert!(should_reset_api_key_state(
            ProviderSourceKind::SelfHostedGateway,
            ProviderSourceKind::Byok,
            Some("Self-hosted Bifrost"),
            None,
        ));
        assert!(should_reset_api_key_state(
            ProviderSourceKind::Byok,
            ProviderSourceKind::SelfHostedGateway,
            Some("OpenAI"),
            Some("Self-hosted Bifrost"),
        ));
        assert!(should_reset_api_key_state(
            ProviderSourceKind::Byok,
            ProviderSourceKind::Byok,
            Some("OpenAI"),
            Some("Gemini"),
        ));
        assert!(!should_reset_api_key_state(
            ProviderSourceKind::SelfHostedGateway,
            ProviderSourceKind::SelfHostedGateway,
            Some("Self-hosted Bifrost"),
            Some("Self-hosted Bifrost"),
        ));
        assert!(!should_reset_api_key_state(
            ProviderSourceKind::Byok,
            ProviderSourceKind::Byok,
            None,
            None,
        ));
    }

    #[test]
    fn bifrost_preset_omits_env_indicator_by_design() {
        let bf = PROVIDER_PRESETS
            .iter()
            .find(|p| p.label == "Self-hosted Bifrost");
        let gemini = PROVIDER_PRESETS.iter().find(|p| p.label == "Gemini");
        assert_eq!(bf.and_then(|p| p.env_var), None);
        assert_eq!(gemini.and_then(|p| p.env_var), Some("GEMINI_API_KEY"));
    }
}
