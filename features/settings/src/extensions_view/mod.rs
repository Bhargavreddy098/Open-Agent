//! Extensions hub rendering for Installed Plugins, Catalog, Skills, MCP HTTP/Stdio, and Hooks.

mod card;
mod catalog;
mod hooks;
mod installed;
mod mcp;
mod openai;
mod servers;
mod setters;
mod skills;

use crate::settings_view::SettingsView;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px,
};
use openagent_protocol::{
    HookExecutionRecord, HookTrigger, InstalledPlugin, McpTransportKind, OpenAiMarketplaceEntry,
    PluginCatalogEntry, PluginPermissionPolicy, PluginSource, PrerequisiteStatus,
    ToolApprovalDefault,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Active sub-tab inside **Settings -> Plugins & MCP**.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExtensionsTab {
    /// Unified list of installed plugins and standalone custom MCP servers.
    #[default]
    Installed,
    /// Curated offline catalog grouped by category with prerequisite checks.
    Catalog,
}

pub(crate) type StrCb = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub(crate) type WindowCb = Rc<dyn Fn(&mut Window, &mut App)>;
pub(crate) type PluginPolicyCb = Rc<dyn Fn(&str, ToolApprovalDefault, &mut Window, &mut App)>;
pub(crate) type PluginSecretCb = Rc<dyn Fn(&str, &str, &str, &mut Window, &mut App)>;
pub(crate) type McpHttpAddCb = Rc<dyn Fn(&str, &str, &str, &mut Window, &mut App)>;
pub(crate) type HookWithTriggerCb =
    Rc<dyn Fn(&str, &str, &str, HookTrigger, &mut Window, &mut App)>;

/// Owned state for the Extensions hub, MCP HTTP form, and Hooks trigger/history UI.
pub(crate) struct ExtensionsState {
    pub tab: ExtensionsTab,
    pub mcp_transport: McpTransportKind,
    pub hook_trigger: HookTrigger,
    pub plugins: Vec<InstalledPlugin>,
    pub catalog: Vec<PluginCatalogEntry>,
    pub openai_entries: Vec<OpenAiMarketplaceEntry>,
    pub prereqs: BTreeMap<String, PrerequisiteStatus>,
    pub plugin_permissions: BTreeMap<String, PluginPermissionPolicy>,
    pub configured_secrets: BTreeMap<String, Vec<String>>,
    pub recent_hooks: Vec<HookExecutionRecord>,
    pub status_msg: Option<String>,
    pub openai_status_msg: Option<String>,
    pub catalog_query: String,
    pub catalog_category: Option<String>,
    pub openai_query: String,
    pub openai_category: Option<String>,
    pub skills_query: String,
    pub skills_scope: Option<String>,
    pub selected_skill_id: Option<String>,
    pub install_source_input: Entity<InputState>,
    pub catalog_search_input: Entity<InputState>,
    pub openai_search_input: Entity<InputState>,
    pub skills_search_input: Entity<InputState>,
    pub mcp_url_input: Entity<InputState>,
    pub mcp_token_input: Entity<InputState>,
    pub secret_env_input: Entity<InputState>,
    pub secret_val_input: Entity<InputState>,
    pub on_install_catalog: Option<StrCb>,
    pub on_install_local: Option<StrCb>,
    pub on_install_git: Option<StrCb>,
    pub on_sync_openai: Option<WindowCb>,
    pub on_install_openai: Option<StrCb>,
    pub on_toggle_plugin: Option<StrCb>,
    pub on_update_plugin: Option<StrCb>,
    pub on_remove_plugin: Option<StrCb>,
    pub on_set_plugin_policy: Option<PluginPolicyCb>,
    pub on_save_plugin_secret: Option<PluginSecretCb>,
    pub on_add_mcp_http: Option<McpHttpAddCb>,
    pub on_set_mcp_policy: Option<PluginPolicyCb>,
    pub on_add_hook_with_trigger: Option<HookWithTriggerCb>,
}

impl ExtensionsState {
    pub(crate) fn new(
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> (Self, Vec<Subscription>) {
        let install_source_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Local plugin folder path or Git repo URL...")
        });
        let catalog_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search catalog integrations..."));
        let openai_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search OpenAI plugins..."));
        let skills_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter skills by name or description...")
        });
        let mcp_url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://mcp.example.com/mcp"));
        let mcp_token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional Bearer token (stored encrypted in vault)")
        });
        let secret_env_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("ENV_VAR e.g. GITHUB_PERSONAL_ACCESS_TOKEN")
        });
        let secret_val_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Paste secret value (encrypted, never shown again)")
        });

        let cat_sub = cx.subscribe_in(
            &catalog_search_input,
            window,
            |this, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.extensions.catalog_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let oai_sub = cx.subscribe_in(&openai_search_input, window, |this, state, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.extensions.openai_query = state.read(cx).value().to_string();
                cx.notify();
            }
        });
        let sk_sub = cx.subscribe_in(&skills_search_input, window, |this, state, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.extensions.skills_query = state.read(cx).value().to_string();
                cx.notify();
            }
        });

        (
            Self {
                tab: ExtensionsTab::Installed,
                mcp_transport: McpTransportKind::Stdio,
                hook_trigger: HookTrigger::PostToolUse,
                plugins: Vec::new(),
                catalog: Vec::new(),
                openai_entries: Vec::new(),
                prereqs: BTreeMap::new(),
                plugin_permissions: BTreeMap::new(),
                configured_secrets: BTreeMap::new(),
                recent_hooks: Vec::new(),
                status_msg: None,
                openai_status_msg: None,
                catalog_query: String::new(),
                catalog_category: None,
                openai_query: String::new(),
                openai_category: None,
                skills_query: String::new(),
                skills_scope: None,
                selected_skill_id: None,
                install_source_input,
                catalog_search_input,
                openai_search_input,
                skills_search_input,
                mcp_url_input,
                mcp_token_input,
                secret_env_input,
                secret_val_input,
                on_install_catalog: None,
                on_install_local: None,
                on_install_git: None,
                on_sync_openai: None,
                on_install_openai: None,
                on_toggle_plugin: None,
                on_update_plugin: None,
                on_remove_plugin: None,
                on_set_plugin_policy: None,
                on_save_plugin_secret: None,
                on_add_mcp_http: None,
                on_set_mcp_policy: None,
                on_add_hook_with_trigger: None,
            },
            vec![cat_sub, oai_sub, sk_sub],
        )
    }
}

impl SettingsView {
    pub(crate) fn render_extensions_hub(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let active_tab = self.extensions.tab;

        let local_plugin_count = self
            .extensions
            .plugins
            .iter()
            .filter(|p| !matches!(p.source, PluginSource::OpenAiMarketplace { .. }))
            .count();
        let standalone_mcp_count = self
            .mcp_servers
            .iter()
            .filter(|s| s.plugin_id.is_none())
            .count();

        let tabs = [
            (
                ExtensionsTab::Installed,
                format!(
                    "Installed & Servers ({})",
                    local_plugin_count + standalone_mcp_count
                ),
                "ext-tab-installed",
            ),
            (
                ExtensionsTab::Catalog,
                format!("Catalog ({})", self.extensions.catalog.len()),
                "ext-tab-catalog",
            ),
        ];

        v_flex()
            .gap_5()
            .child(Self::section_header(
                "Plugins & MCP",
                Some("One unified place for plugins and Model Context Protocol servers (stdio or Streamable HTTP). Install from the catalog, a local folder, a Git repo, or add custom MCP servers directly."),
                cx,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .pb_2p5()
                    .children(tabs.into_iter().map(|(tab, label, id)| {
                        let is_active = active_tab == tab;
                        div()
                            .id(id)
                            .px_3()
                            .py_1p5()
                            .rounded_full()
                            .bg(if is_active { primary } else { muted })
                            .text_color(if is_active { primary_fg } else { fg })
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.extensions.tab = tab;
                                cx.notify();
                            }))
                    })),
            )
            .when_some(self.extensions.status_msg.clone(), |col, msg| {
                col.child(
                    div()
                        .p_2p5()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(border)
                        .bg(muted.opacity(0.55))
                        .typography(TypeRole::Compact)
                        .text_color(fg)
                        .child(msg),
                )
            })
            .child(match active_tab {
                ExtensionsTab::Installed => v_flex()
                    .gap_6()
                    .child(self.render_installed_plugins_tab(cx))
                    .child(self.render_mcp_section_inner(cx, true))
                    .into_any_element(),
                ExtensionsTab::Catalog => self.render_catalog_tab(cx).into_any_element(),
            })
    }

    pub(crate) fn render_skills_section(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_5()
            .child(Self::section_header(
                "Skills",
                Some("Auto-discovered Agent Skills (SKILL.md) from workspace, installed plugins, and global directories. Auto skills load dynamically on demand via load_skill."),
                cx,
            ))
            .child(self.render_skills_tab(cx))
    }
}
