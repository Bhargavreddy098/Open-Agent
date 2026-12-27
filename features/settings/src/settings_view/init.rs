use super::SettingsView;
use super::widgets::input_with_value;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{AppContext as _, Context, Window};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AppSettings, FreehandConfig, SettingsSection, UsageSummary};

impl SettingsView {
    /// Creates a new settings screen bound to the given window.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let provider_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. OpenRouter, DeepSeek"));
        let provider_base_url =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://openrouter.ai/api/v1"));
        let provider_api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("sk-or-v1-...")
                .masked(true)
        });
        let model_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter models (e.g. deepseek)"));
        let mcp_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. filesystem"));
        let mcp_command_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. npx or bunx"));
        let mcp_args_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("e.g. -y @modelcontextprotocol/server-filesystem .")
        });
        let hook_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Format after edit"));
        let hook_command_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. cargo fmt --check"));
        let hook_matcher_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Tool matcher (optional, e.g. bash)")
        });
        let global_memory_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Persistent preferences applied to all sessions...")
                .auto_grow(4, 10)
        });
        let project_memory_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Project conventions written to workspace AGENTS.md...")
                .auto_grow(5, 14)
        });
        let freehand = FreehandConfig::default();
        let freehand_timeout_input =
            input_with_value(window, cx, freehand.default_timeout_secs.to_string(), "120");
        let freehand_max_tokens_input = input_with_value(
            window,
            cx,
            freehand.max_session_tokens.to_string(),
            "1000000",
        );
        let freehand_max_cost_input = input_with_value(
            window,
            cx,
            freehand
                .max_cost_usd
                .map(|value| value.to_string())
                .unwrap_or_default(),
            "Optional, e.g. 0.50",
        );
        let freehand_input_price_input =
            input_with_value(window, cx, freehand.input_usd_per_mtok.to_string(), "0.0");
        let freehand_cached_price_input = input_with_value(
            window,
            cx,
            freehand.cached_input_usd_per_mtok.to_string(),
            "0.0",
        );
        let freehand_output_price_input =
            input_with_value(window, cx, freehand.output_usd_per_mtok.to_string(), "0.0");
        let freehand_max_output_input =
            input_with_value(window, cx, freehand.max_output_bytes.to_string(), "524288");
        let default_gw = openagent_protocol::GatewaySettings::default();
        let gw_timeout_input =
            input_with_value(window, cx, default_gw.timeout_ms.to_string(), "120000");
        let gw_max_retries_input =
            input_with_value(window, cx, default_gw.max_retries.to_string(), "2");
        let gw_context_limit_input = input_with_value(
            window,
            cx,
            default_gw.context_window_limit.to_string(),
            "128000",
        );

        let search_sub = cx.subscribe_in(&search_input, window, |this, state, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_query = state.read(cx).value().to_string();
                cx.notify();
            }
        });
        let name_sub = cx.subscribe_in(&provider_name, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let model_search_sub =
            cx.subscribe_in(&model_search_input, window, |this, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.model_filter = state.read(cx).value().to_string();
                    cx.notify();
                }
            });
        let freehand_timeout_sub = cx.subscribe_in(
            &freehand_timeout_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u64>()
                {
                    this.settings.freehand.default_timeout_secs = parsed.clamp(1, 86_400);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_max_tokens_sub = cx.subscribe_in(
            &freehand_max_tokens_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u64>()
                {
                    this.settings.freehand.max_session_tokens = parsed.max(1);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_max_cost_sub = cx.subscribe_in(
            &freehand_max_cost_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let raw = state.read(cx).value().trim().to_owned();
                    let next = if raw.is_empty() {
                        Some(None)
                    } else {
                        raw.parse::<f64>()
                            .ok()
                            .filter(|value| *value >= 0.0)
                            .map(Some)
                    };
                    if let Some(next) = next {
                        this.settings.freehand.max_cost_usd = next;
                        this.emit_settings(window, cx);
                        cx.notify();
                    }
                }
            },
        );
        let freehand_input_price_sub = cx.subscribe_in(
            &freehand_input_price_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<f64>()
                    && parsed >= 0.0
                {
                    this.settings.freehand.input_usd_per_mtok = parsed;
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_cached_price_sub = cx.subscribe_in(
            &freehand_cached_price_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<f64>()
                    && parsed >= 0.0
                {
                    this.settings.freehand.cached_input_usd_per_mtok = parsed;
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_output_price_sub = cx.subscribe_in(
            &freehand_output_price_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<f64>()
                    && parsed >= 0.0
                {
                    this.settings.freehand.output_usd_per_mtok = parsed;
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let freehand_max_output_sub = cx.subscribe_in(
            &freehand_max_output_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<usize>()
                {
                    this.settings.freehand.max_output_bytes = parsed.max(1);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let gw_timeout_sub = cx.subscribe_in(
            &gw_timeout_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u64>()
                {
                    this.settings.gateway.timeout_ms = parsed.clamp(5_000, 600_000);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let gw_max_retries_sub = cx.subscribe_in(
            &gw_max_retries_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u32>()
                {
                    this.settings.gateway.max_retries = parsed.min(6);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );
        let gw_context_limit_sub = cx.subscribe_in(
            &gw_context_limit_input,
            window,
            |this, state, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(parsed) = state.read(cx).value().trim().parse::<u32>()
                {
                    this.settings.gateway.context_window_limit = parsed.max(1_024);
                    this.emit_settings(window, cx);
                    cx.notify();
                }
            },
        );

        let (extensions, mut ext_subs) = crate::extensions_view::ExtensionsState::new(window, cx);
        let mut subscriptions = vec![
            search_sub,
            name_sub,
            model_search_sub,
            freehand_timeout_sub,
            freehand_max_tokens_sub,
            freehand_max_cost_sub,
            freehand_input_price_sub,
            freehand_cached_price_sub,
            freehand_output_price_sub,
            freehand_max_output_sub,
            gw_timeout_sub,
            gw_max_retries_sub,
            gw_context_limit_sub,
        ];
        subscriptions.append(&mut ext_subs);

        Self {
            active_section: SettingsSection::General,
            search_input,
            search_query: String::new(),
            settings: AppSettings::default(),
            providers: Vec::new(),
            detected_env_vars: Vec::new(),
            models: Vec::new(),
            allow_rules: Vec::new(),
            deny_rules: Vec::new(),
            trusted_workspaces: Vec::new(),
            tools: Vec::new(),
            mcp_servers: Vec::new(),
            mcp_statuses: Vec::new(),
            skills: Vec::new(),
            hooks: Vec::new(),
            extensions,
            workspace_agents_md: String::new(),
            project_memory_dirty: false,
            rg_available: false,
            shell_label: "Bash".to_owned(),
            usage: UsageSummary::default(),
            db_path: String::new(),
            app_version: "2.0.0".to_owned(),
            keychain_active: false,
            credential_warning: None,
            provider_status: None,
            managed_status: None,
            managed_available: false,
            mcp_status_msg: None,
            memory_status_msg: None,
            fetching_models: false,
            model_filter: String::new(),
            provider_name,
            provider_base_url,
            provider_api_key,
            provider_api_kind: ApiKind::OpenAiChatCompletions,
            provider_source_kind: openagent_protocol::ProviderSourceKind::Byok,
            provider_auth_mode: openagent_protocol::AuthHeaderMode::Bearer,
            provider_preset: None,
            model_search_input,
            gw_timeout_input,
            gw_max_retries_input,
            gw_context_limit_input,
            mcp_name_input,
            mcp_command_input,
            mcp_args_input,
            hook_name_input,
            hook_command_input,
            hook_matcher_input,
            global_memory_input,
            project_memory_input,
            freehand_timeout_input,
            freehand_max_tokens_input,
            freehand_max_cost_input,
            freehand_input_price_input,
            freehand_cached_price_input,
            freehand_output_price_input,
            freehand_max_output_input,
            on_back: None,
            on_theme_change: None,
            on_motion_change: None,
            on_save_provider: None,
            on_save_provider_request: None,
            on_delete_provider: None,
            on_fetch_models: None,
            on_select_model: None,
            on_select_model_target: None,
            on_settings_change: None,
            on_remove_allow_rule: None,
            on_remove_deny_rule: None,
            on_revoke_trust: None,
            on_add_mcp: None,
            on_probe_mcp: None,
            on_toggle_mcp: None,
            on_delete_mcp: None,
            on_toggle_skill: None,
            on_activate_skill: None,
            on_refresh_skills: None,
            on_add_hook: None,
            on_toggle_hook: None,
            on_delete_hook: None,
            on_save_memory: None,
            _subscriptions: subscriptions,
        }
    }
}
