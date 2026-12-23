//! Extensions hub rendering for Installed Plugins, Catalog, Skills, MCP HTTP/Stdio, and Hooks.

use crate::settings_view::SettingsView;
use gpui_kit::assets::IconName;
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px,
};
use openagent_protocol::{
    HookExecutionRecord, HookTrigger, InstalledPlugin, McpConnectionState, McpTransportKind,
    OpenAiMarketplaceEntry, PluginCatalogEntry, PluginPermissionPolicy, PluginSource,
    PrerequisiteStatus, SkillMode, ToolApprovalDefault,
};
use openagent_theme::{format_duration_ms, pulse_dot};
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
    /// Updates installed plugins, catalog entries, prerequisites, policies, secret flags, and hook history.
    #[allow(clippy::too_many_arguments)]
    pub fn set_extensions_data(
        &mut self,
        plugins: Vec<InstalledPlugin>,
        catalog: Vec<PluginCatalogEntry>,
        prereqs: BTreeMap<String, PrerequisiteStatus>,
        plugin_permissions: BTreeMap<String, PluginPermissionPolicy>,
        configured_secrets: BTreeMap<String, Vec<String>>,
        recent_hooks: Vec<HookExecutionRecord>,
        cx: &mut Context<Self>,
    ) {
        self.extensions.plugins = plugins;
        self.extensions.catalog = catalog;
        self.extensions.prereqs = prereqs;
        self.extensions.plugin_permissions = plugin_permissions;
        self.extensions.configured_secrets = configured_secrets;
        self.extensions.recent_hooks = recent_hooks;
        cx.notify();
    }

    /// Updates status feedback banner shown in the Extensions hub.
    pub fn set_extensions_status_msg(&mut self, msg: Option<String>, cx: &mut Context<Self>) {
        self.extensions.status_msg = msg;
        cx.notify();
    }

    /// Switches the active sub-tab inside Plugins & MCP.
    pub fn set_extensions_tab(&mut self, tab: ExtensionsTab, cx: &mut Context<Self>) {
        self.extensions.tab = tab;
        cx.notify();
    }

    /// Updates cached entries synced from `https://github.com/openai/plugins.git`.
    pub fn set_openai_marketplace_entries(
        &mut self,
        entries: Vec<OpenAiMarketplaceEntry>,
        cx: &mut Context<Self>,
    ) {
        self.extensions.openai_entries = entries;
        cx.notify();
    }

    /// Updates status feedback banner shown in the `OpenAI` Plugins section.
    pub fn set_openai_status_msg(&mut self, msg: Option<String>, cx: &mut Context<Self>) {
        self.extensions.openai_status_msg = msg;
        cx.notify();
    }

    /// Registers callback that syncs `https://github.com/openai/plugins.git`.
    pub fn set_on_sync_openai(&mut self, cb: impl Fn(&mut Window, &mut App) + 'static) {
        self.extensions.on_sync_openai = Some(Rc::new(cb));
    }

    /// Registers callback that installs one plugin by name from `openai/plugins`.
    pub fn set_on_install_openai(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_install_openai = Some(Rc::new(cb));
    }

    /// Registers catalog install callback (`catalog_id`).
    pub fn set_on_install_catalog(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_install_catalog = Some(Rc::new(cb));
    }

    /// Registers local directory plugin install callback (`path`).
    pub fn set_on_install_local_plugin(
        &mut self,
        cb: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_install_local = Some(Rc::new(cb));
    }

    /// Registers Git repository plugin install callback (`url`).
    pub fn set_on_install_git_plugin(
        &mut self,
        cb: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_install_git = Some(Rc::new(cb));
    }

    /// Registers plugin enable/disable callback (`plugin_id`).
    pub fn set_on_toggle_plugin(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_toggle_plugin = Some(Rc::new(cb));
    }

    /// Registers plugin update callback (`plugin_id`).
    pub fn set_on_update_plugin(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_update_plugin = Some(Rc::new(cb));
    }

    /// Registers plugin remove callback (`plugin_id`).
    pub fn set_on_remove_plugin(&mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.extensions.on_remove_plugin = Some(Rc::new(cb));
    }

    /// Registers plugin default MCP permission policy callback.
    pub fn set_on_set_plugin_policy(
        &mut self,
        cb: impl Fn(&str, ToolApprovalDefault, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_set_plugin_policy = Some(Rc::new(cb));
    }

    /// Registers scoped plugin credential save callback (`plugin_id`, `env_var`, `value`).
    pub fn set_on_save_plugin_secret(
        &mut self,
        cb: impl Fn(&str, &str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_save_plugin_secret = Some(Rc::new(cb));
    }

    /// Registers Streamable HTTP MCP server add callback (`name`, `url`, `optional_token`).
    pub fn set_on_add_mcp_http(
        &mut self,
        cb: impl Fn(&str, &str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_add_mcp_http = Some(Rc::new(cb));
    }

    /// Registers MCP server default permission policy callback.
    pub fn set_on_set_mcp_policy(
        &mut self,
        cb: impl Fn(&str, ToolApprovalDefault, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_set_mcp_policy = Some(Rc::new(cb));
    }

    /// Registers lifecycle hook add callback with explicit trigger selection.
    pub fn set_on_add_hook_with_trigger(
        &mut self,
        cb: impl Fn(&str, &str, &str, HookTrigger, &mut Window, &mut App) + 'static,
    ) {
        self.extensions.on_add_hook_with_trigger = Some(Rc::new(cb));
    }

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
                            .text_size(px(12.))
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
                        .text_size(px(12.))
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

    pub(crate) fn render_openai_plugins_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let success = cx.theme().colors.success;
        let warning = cx.theme().colors.warning;
        let danger = cx.theme().colors.danger;

        let on_sync = self.extensions.on_sync_openai.clone();
        let on_install = self.extensions.on_install_openai.clone();
        let on_toggle = self.extensions.on_toggle_plugin.clone();
        let on_update = self.extensions.on_update_plugin.clone();
        let on_remove = self.extensions.on_remove_plugin.clone();
        let on_probe = self.on_probe_mcp.clone();

        let mut categories: Vec<String> = self
            .extensions
            .openai_entries
            .iter()
            .map(|e| e.category.clone())
            .collect();
        categories.sort();
        categories.dedup();

        let needle = self.extensions.openai_query.trim().to_lowercase();
        let active_cat = self.extensions.openai_category.as_deref();
        let filtered: Vec<&OpenAiMarketplaceEntry> = self
            .extensions
            .openai_entries
            .iter()
            .filter(|entry| {
                if let Some(cat) = active_cat
                    && entry.category != cat
                {
                    return false;
                }
                needle.is_empty()
                    || entry.name.to_lowercase().contains(&needle)
                    || entry.display_name.to_lowercase().contains(&needle)
                    || entry.description.to_lowercase().contains(&needle)
                    || entry.category.to_lowercase().contains(&needle)
            })
            .collect();

        v_flex()
            .gap_4()
            .child(Self::section_header(
                "OpenAI Plugins",
                Some("Official plugins synced from https://github.com/openai/plugins.git (.agents/plugins/marketplace.json). Installed plugins run on the same unified MCP and Skills runtime."),
                cx,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.extensions.openai_search_input)))
                    .child(
                        h_flex()
                            .id("openai-sync-btn")
                            .px_3p5()
                            .py_1p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_full()
                            .bg(primary)
                            .text_color(primary_fg)
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .child(Icon::new(IconName::RefreshCw).size(px(12.)))
                            .child(if self.extensions.openai_entries.is_empty() {
                                "Sync openai/plugins"
                            } else {
                                "Refresh"
                            })
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_sync {
                                    cb(window, cx);
                                }
                            }),
                    ),
            )
            .when_some(self.extensions.openai_status_msg.clone(), |col, msg| {
                col.child(
                    div()
                        .p_2p5()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(border)
                        .bg(muted.opacity(0.55))
                        .text_size(px(12.))
                        .text_color(fg)
                        .child(msg),
                )
            })
            .when(self.extensions.openai_entries.is_empty(), |col| {
                col.child(
                    div()
                        .p_5()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .text_size(px(12.))
                        .text_color(muted_fg)
                        .child("Click \"Sync openai/plugins\" to sparse-fetch the official marketplace index from GitHub (Windows-safe longpaths + minimal download)."),
                )
            })
            .when(!categories.is_empty(), |col| {
                col.child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .child(
                            div()
                                .id("oai-cat-all")
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(if active_cat.is_none() { primary } else { muted })
                                .text_color(if active_cat.is_none() { primary_fg } else { fg })
                                .text_size(px(11.))
                                .cursor(CursorStyle::PointingHand)
                                .child(format!("All ({})", self.extensions.openai_entries.len()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.extensions.openai_category = None;
                                    cx.notify();
                                })),
                        )
                        .children(categories.into_iter().map(|cat| {
                            let sel = active_cat == Some(cat.as_str());
                            let cat_set = cat.clone();
                            div()
                                .id(ElementId::from(format!("oai-cat-{cat}")))
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(if sel { primary } else { muted })
                                .text_color(if sel { primary_fg } else { fg })
                                .text_size(px(11.))
                                .cursor(CursorStyle::PointingHand)
                                .child(cat)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.extensions.openai_category = Some(cat_set.clone());
                                    cx.notify();
                                }))
                        })),
                )
            })
            .children(filtered.into_iter().map(|entry| {
                let installed = self.extensions.plugins.iter().find(|p| {
                    matches!(
                        &p.source,
                        PluginSource::OpenAiMarketplace { plugin_name, .. } if plugin_name == &entry.name
                    ) || p.id == entry.name
                });
                let name_inst = entry.name.clone();
                let cb_inst = on_install.clone();
                let cb_tog = on_toggle.clone();
                let cb_upd = on_update.clone();
                let cb_rem = on_remove.clone();
                let cb_probe = on_probe.clone();

                v_flex()
                    .p_3p5()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if installed.is_some() { fg } else { border })
                    .bg(bg)
                    .child(
                        h_flex()
                            .gap_3()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(entry.display_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(4.))
                                                    .bg(muted)
                                                    .text_size(px(10.))
                                                    .text_color(muted_fg)
                                                    .child(entry.category.clone()),
                                            )
                                            .when(!entry.authentication_policy.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(4.))
                                                        .bg(muted.opacity(0.7))
                                                        .text_size(px(10.))
                                                        .text_color(warning)
                                                        .child(entry.authentication_policy.clone()),
                                                )
                                            }),
                                    )
                                    .when(!entry.description.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(muted_fg)
                                                .child(entry.description.clone()),
                                        )
                                    }),
                            )
                            .child(if let Some(inst) = installed {
                                let pid_tog = inst.id.clone();
                                let pid_upd = inst.id.clone();
                                let pid_rem = inst.id.clone();
                                let first_srv = inst.mcp_server_ids.first().cloned();
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .flex_shrink_0()
                                    .when_some(first_srv, |r, sid| {
                                        let cb = cb_probe.clone();
                                        r.child(
                                            div()
                                                .id(ElementId::from(format!("oai-probe-{}", inst.id)))
                                                .px_2()
                                                .py_0p5()
                                                .rounded(px(5.))
                                                .border_1()
                                                .border_color(border)
                                                .text_size(px(11.))
                                                .text_color(fg)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(move |s| s.bg(hover_bg))
                                                .child("Handshake")
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &cb {
                                                        cb(&sid, window, cx);
                                                    }
                                                }),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("oai-upd-{}", inst.id)))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(border)
                                            .text_size(px(11.))
                                            .text_color(fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg))
                                            .child("Update")
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_upd {
                                                    cb(&pid_upd, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("oai-tog-{}", inst.id)))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(border)
                                            .text_size(px(11.))
                                            .text_color(if inst.enabled { success } else { muted_fg })
                                            .cursor(CursorStyle::PointingHand)
                                            .child(if inst.enabled { "On" } else { "Off" })
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_tog {
                                                    cb(&pid_tog, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("oai-rem-{}", inst.id)))
                                            .p_1()
                                            .rounded(px(5.))
                                            .text_color(muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg).text_color(danger))
                                            .child(Icon::new(IconName::Trash).size(px(12.)))
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_rem {
                                                    cb(&pid_rem, window, cx);
                                                }
                                            }),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .id(ElementId::from(format!("oai-inst-{}", entry.name)))
                                    .px_3()
                                    .py_1()
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Install")
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &cb_inst {
                                            cb(&name_inst, window, cx);
                                        }
                                    })
                                    .into_any_element()
                            }),
                    )
                    .when_some(installed, |col, inst| {
                        col.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(muted_fg)
                                .child(format!(
                                    "Installed v{} · {} MCP · {} skill(s) · {} hook(s)",
                                    inst.version,
                                    inst.mcp_server_ids.len(),
                                    inst.skill_ids.len(),
                                    inst.hook_ids.len()
                                )),
                        )
                    })
            }))
    }

    fn render_installed_plugins_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let hover_bg = cx.theme().list_hover;
        let success = cx.theme().colors.success;
        let warning = cx.theme().colors.warning;
        let danger = cx.theme().colors.danger;

        let on_local = self.extensions.on_install_local.clone();
        let on_git = self.extensions.on_install_git.clone();
        let on_toggle = self.extensions.on_toggle_plugin.clone();
        let on_update = self.extensions.on_update_plugin.clone();
        let on_remove = self.extensions.on_remove_plugin.clone();
        let on_policy = self.extensions.on_set_plugin_policy.clone();
        let on_secret = self.extensions.on_save_plugin_secret.clone();
        let on_probe = self.on_probe_mcp.clone();
        let local_plugins: Vec<_> = self
            .extensions
            .plugins
            .iter()
            .filter(|p| !matches!(p.source, PluginSource::OpenAiMarketplace { .. }))
            .collect();

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child("Install from Local Folder or Git Repository"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.extensions.install_source_input)),
                            )
                            .child(
                                div()
                                    .id("ext-install-src-btn")
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Install")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let raw = this
                                            .extensions
                                            .install_source_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if raw.is_empty() {
                                            this.extensions.status_msg = Some(
                                                "Enter a local plugin directory or Git URL."
                                                    .to_owned(),
                                            );
                                            cx.notify();
                                            return;
                                        }
                                        this.extensions
                                            .install_source_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        let is_git = raw.starts_with("https://")
                                            || raw.starts_with("http://")
                                            || raw.starts_with("git@");
                                        let cb = if is_git {
                                            on_git.clone()
                                        } else {
                                            on_local.clone()
                                        };
                                        if let Some(cb) = cb {
                                            window.defer(cx, move |window, cx| {
                                                cb(&raw, window, cx);
                                            });
                                        }
                                    })),
                            ),
                    ),
            )
            .children(local_plugins.into_iter().map(|plugin| {
                let pid_tog = plugin.id.clone();
                let pid_upd = plugin.id.clone();
                let pid_rem = plugin.id.clone();
                let pid_sec = plugin.id.clone();
                let first_srv = plugin.mcp_server_ids.first().cloned();
                let cb_probe = on_probe.clone();
                let cb_tog = on_toggle.clone();
                let cb_upd = on_update.clone();
                let cb_rem = on_remove.clone();
                let cb_pol = on_policy.clone();
                let cb_sec = on_secret.clone();
                let cur_policy = self
                    .extensions
                    .plugin_permissions
                    .get(&plugin.id)
                    .map_or(ToolApprovalDefault::Ask, |p| p.default_mcp_policy);
                let set_keys = self
                    .extensions
                    .configured_secrets
                    .get(&plugin.id)
                    .cloned()
                    .unwrap_or_default();
                let prereq = self.extensions.prereqs.get(&plugin.id);
                let dot_color = if !plugin.enabled {
                    muted_fg
                } else if prereq.is_some_and(|p| !p.ready) {
                    warning
                } else {
                    success
                };

                v_flex()
                    .p_4()
                    .gap_2p5()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(pulse_dot(
                                        format!("plug-dot-{}", plugin.id),
                                        dot_color,
                                        7.,
                                        false,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(format!("{} v{}", plugin.name, plugin.version)),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(muted)
                                            .text_size(px(10.))
                                            .text_color(muted_fg)
                                            .child(plugin.category.clone()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .when_some(first_srv, |r, sid| {
                                        let cb = cb_probe.clone();
                                        r.child(
                                            div()
                                                .id(ElementId::from(format!(
                                                    "plug-probe-{}",
                                                    plugin.id
                                                )))
                                                .px_2()
                                                .py_0p5()
                                                .rounded(px(5.))
                                                .border_1()
                                                .border_color(border)
                                                .text_size(px(11.))
                                                .text_color(fg)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(move |s| s.bg(hover_bg))
                                                .child("Handshake")
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &cb {
                                                        cb(&sid, window, cx);
                                                    }
                                                }),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("plug-upd-{}", plugin.id)))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(border)
                                            .text_size(px(11.))
                                            .text_color(fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg))
                                            .child("Update")
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_upd {
                                                    cb(&pid_upd, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("plug-tog-{}", plugin.id)))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(border)
                                            .text_size(px(11.))
                                            .text_color(muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(if plugin.enabled {
                                                "Disable"
                                            } else {
                                                "Enable"
                                            })
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_tog {
                                                    cb(&pid_tog, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("plug-rem-{}", plugin.id)))
                                            .p_1()
                                            .rounded(px(5.))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(danger))
                                            .child(Icon::new(IconName::Trash).size(px(12.)))
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_rem {
                                                    cb(&pid_rem, window, cx);
                                                }
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(muted_fg)
                            .child(plugin.description.clone()),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(muted_fg)
                                    .child("Tool permission:"),
                            )
                            .children(
                                [
                                    ToolApprovalDefault::Ask,
                                    ToolApprovalDefault::Allow,
                                    ToolApprovalDefault::Deny,
                                ]
                                .into_iter()
                                .map(|pol| {
                                    let is_sel = cur_policy == pol;
                                    let pid_p = plugin.id.clone();
                                    let cb = cb_pol.clone();
                                    div()
                                        .id(ElementId::from(format!(
                                            "plug-pol-{}-{}",
                                            plugin.id,
                                            pol.label()
                                        )))
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(if is_sel { primary } else { border })
                                        .bg(if is_sel { primary } else { bg })
                                        .text_color(if is_sel { primary_fg } else { muted_fg })
                                        .text_size(px(10.5))
                                        .cursor(CursorStyle::PointingHand)
                                        .child(pol.label())
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &cb {
                                                cb(&pid_p, pol, window, cx);
                                            }
                                        })
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(muted_fg)
                                    .child(format!(
                                        "{} MCP · {} skill(s) · {} hook(s)",
                                        plugin.mcp_server_ids.len(),
                                        plugin.skill_ids.len(),
                                        plugin.hook_ids.len()
                                    )),
                            ),
                    )
                    .when(!plugin.credentials.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .gap_1p5()
                                .pt_1()
                                .children(plugin.credentials.iter().map(|cred| {
                                    let is_set = set_keys.iter().any(|k| k == &cred.env_var);
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .text_size(px(11.))
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded(px(4.))
                                                .bg(if is_set {
                                                    success.opacity(0.16)
                                                } else {
                                                    muted
                                                })
                                                .text_color(if is_set { success } else { warning })
                                                .child(if is_set {
                                                    "Set"
                                                } else if cred.required {
                                                    "Required"
                                                } else {
                                                    "Optional"
                                                }),
                                        )
                                        .child(div().text_color(fg).child(cred.env_var.clone()))
                                        .child(
                                            div()
                                                .text_color(muted_fg)
                                                .child(cred.description.clone()),
                                        )
                                }))
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div().w(px(210.)).child(Input::new(
                                                &self.extensions.secret_env_input,
                                            )),
                                        )
                                        .child(
                                            div().flex_1().child(Input::new(
                                                &self.extensions.secret_val_input,
                                            )),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::from(format!(
                                                    "plug-sec-save-{}",
                                                    plugin.id
                                                )))
                                                .px_2p5()
                                                .py_1()
                                                .rounded_full()
                                                .bg(muted)
                                                .text_color(fg)
                                                .text_size(px(11.))
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(move |s| s.bg(hover_bg))
                                                .child("Save Key")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        let env = this
                                                            .extensions
                                                            .secret_env_input
                                                            .read(cx)
                                                            .value()
                                                            .trim()
                                                            .to_owned();
                                                        let val = this
                                                            .extensions
                                                            .secret_val_input
                                                            .read(cx)
                                                            .value()
                                                            .trim()
                                                            .to_owned();
                                                        if env.is_empty() || val.is_empty() {
                                                            return;
                                                        }
                                                        let pid = pid_sec.clone();
                                                        this.extensions.secret_val_input.update(
                                                            cx,
                                                            |i, cx| {
                                                                i.set_value("", window, cx);
                                                            },
                                                        );
                                                        if let Some(cb) = cb_sec.clone() {
                                                            window.defer(cx, move |window, cx| {
                                                                cb(&pid, &env, &val, window, cx);
                                                            });
                                                        }
                                                    },
                                                )),
                                        ),
                                ),
                        )
                    })
                    .when_some(
                        prereq.filter(|p| {
                            !p.missing_binaries.is_empty() || !p.missing_credentials.is_empty()
                        }),
                        |col, pr| {
                            let mut parts = Vec::new();
                            if !pr.missing_binaries.is_empty() {
                                parts.push(format!(
                                    "Missing binary: {}",
                                    pr.missing_binaries.join(", ")
                                ));
                            }
                            if !pr.missing_credentials.is_empty() {
                                parts.push(format!(
                                    "Missing credential: {}",
                                    pr.missing_credentials.join(", ")
                                ));
                            }
                            col.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(warning)
                                    .child(parts.join(" · ")),
                            )
                        },
                    )
            }))
    }

    fn render_catalog_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let success = cx.theme().colors.success;
        let warning = cx.theme().colors.warning;
        let on_install = self.extensions.on_install_catalog.clone();

        let mut categories: Vec<String> = self
            .extensions
            .catalog
            .iter()
            .map(|c| c.category.clone())
            .collect();
        categories.sort();
        categories.dedup();

        let needle = self.extensions.catalog_query.trim().to_lowercase();
        let active_cat = self.extensions.catalog_category.as_deref();
        let filtered: Vec<&PluginCatalogEntry> = self
            .extensions
            .catalog
            .iter()
            .filter(|entry| {
                if let Some(cat) = active_cat
                    && entry.category != cat
                {
                    return false;
                }
                needle.is_empty()
                    || entry.name.to_lowercase().contains(&needle)
                    || entry.description.to_lowercase().contains(&needle)
                    || entry.category.to_lowercase().contains(&needle)
                    || entry
                        .tags
                        .iter()
                        .any(|t| t.to_lowercase().contains(&needle))
            })
            .collect();

        v_flex()
            .gap_3()
            .child(Input::new(&self.extensions.catalog_search_input))
            .child(
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .child(
                        div()
                            .id("cat-all")
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(if active_cat.is_none() { primary } else { muted })
                            .text_color(if active_cat.is_none() { primary_fg } else { fg })
                            .text_size(px(11.))
                            .cursor(CursorStyle::PointingHand)
                            .child("All")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.extensions.catalog_category = None;
                                cx.notify();
                            })),
                    )
                    .children(categories.into_iter().map(|cat| {
                        let sel = active_cat == Some(cat.as_str());
                        let cat_set = cat.clone();
                        div()
                            .id(ElementId::from(format!("cat-{cat}")))
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(if sel { primary } else { muted })
                            .text_color(if sel { primary_fg } else { fg })
                            .text_size(px(11.))
                            .cursor(CursorStyle::PointingHand)
                            .child(cat)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.extensions.catalog_category = Some(cat_set.clone());
                                cx.notify();
                            }))
                    })),
            )
            .children(filtered.into_iter().map(|entry| {
                let installed = self.extensions.plugins.iter().any(|p| p.id == entry.id);
                let prereq = self.extensions.prereqs.get(&entry.id);
                let ready = prereq.is_some_and(|p| p.ready);
                let badge_text = if ready {
                    "Ready".to_owned()
                } else if let Some(pr) = prereq {
                    if !pr.missing_binaries.is_empty() {
                        format!("Missing {}", pr.missing_binaries.join(", "))
                    } else if !pr.missing_credentials.is_empty() {
                        format!("Needs {}", pr.missing_credentials.join(", "))
                    } else {
                        "Needs setup".to_owned()
                    }
                } else {
                    "Unchecked".to_owned()
                };
                let cid = entry.id.clone();
                let cb = on_install.clone();

                h_flex()
                    .p_3p5()
                    .gap_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .justify_between()
                    .items_center()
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
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(entry.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(muted)
                                            .text_size(px(10.))
                                            .text_color(muted_fg)
                                            .child(entry.category.clone()),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(if ready { success.opacity(0.14) } else { muted })
                                            .text_size(px(10.))
                                            .text_color(if ready { success } else { warning })
                                            .child(badge_text),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(muted_fg)
                                    .child(entry.description.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(ElementId::from(format!("cat-inst-{}", entry.id)))
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(if installed { muted } else { primary })
                            .text_color(if installed { muted_fg } else { primary_fg })
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .child(if installed { "Installed" } else { "Install" })
                            .on_click(move |_, window, cx| {
                                if !installed && let Some(cb) = &cb {
                                    cb(&cid, window, cx);
                                }
                            }),
                    )
            }))
    }

    fn render_skills_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let on_toggle = self.on_toggle_skill.clone();
        let on_activate = self.on_activate_skill.clone();
        let on_refresh = self.on_refresh_skills.clone();

        let needle = self.extensions.skills_query.trim().to_lowercase();
        let scope_filter = self.extensions.skills_scope.as_deref();
        let filtered: Vec<_> = self
            .skills
            .iter()
            .filter(|skill| {
                if let Some(sc) = scope_filter
                    && skill.scope != sc
                {
                    return false;
                }
                needle.is_empty()
                    || skill.id.to_lowercase().contains(&needle)
                    || skill.name.to_lowercase().contains(&needle)
                    || skill.description.to_lowercase().contains(&needle)
            })
            .collect();

        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.extensions.skills_search_input)),
                    )
                    .child(
                        h_flex()
                            .id("settings-refresh-skills")
                            .px_3()
                            .py_1p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(border)
                            .text_size(px(11.5))
                            .text_color(fg)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .child(Icon::new(IconName::RefreshCw).size(px(12.)))
                            .child("Rescan")
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_refresh {
                                    cb(window, cx);
                                }
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .children(
                        [None, Some("workspace"), Some("plugin"), Some("global")]
                            .into_iter()
                            .map(|sc| {
                                let label = sc.unwrap_or("All");
                                let sel = scope_filter == sc;
                                let sc_owned = sc.map(str::to_owned);
                                div()
                                    .id(ElementId::from(format!("sk-scope-{label}")))
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(if sel { primary } else { muted })
                                    .text_color(if sel { primary_fg } else { fg })
                                    .text_size(px(11.))
                                    .cursor(CursorStyle::PointingHand)
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.extensions.skills_scope.clone_from(&sc_owned);
                                        cx.notify();
                                    }))
                            }),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .text_size(px(11.))
                            .text_color(muted_fg)
                            .child(format!(
                                "Showing {} of {}",
                                filtered.len(),
                                self.skills.len()
                            )),
                    ),
            )
            .when(filtered.is_empty(), |col| {
                col.child(
                    div()
                        .p_4()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .text_size(px(12.))
                        .text_color(muted_fg)
                        .child("No matching SKILL.md files found."),
                )
            })
            .children(filtered.into_iter().map(|skill| {
                let id_toggle = skill.id.clone();
                let id_act = skill.id.clone();
                let cb_t = on_toggle.clone();
                let cb_a = on_activate.clone();
                let is_pinned = skill.active || matches!(skill.mode, SkillMode::Pinned);
                let is_selected =
                    self.extensions.selected_skill_id.as_deref() == Some(skill.id.as_str());
                let id_sel = skill.id.clone();
                let mut res_tags = Vec::new();
                if skill.has_references {
                    res_tags.push("refs");
                }
                if skill.has_scripts {
                    res_tags.push("scripts");
                }
                if skill.has_assets {
                    res_tags.push("assets");
                }

                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if is_pinned || is_selected { fg } else { border })
                    .bg(bg)
                    .child(
                        h_flex()
                            .gap_3()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .id(ElementId::from(format!("skill-row-{}", skill.id)))
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.extensions.selected_skill_id.as_deref()
                                            == Some(id_sel.as_str())
                                        {
                                            this.extensions.selected_skill_id = None;
                                        } else {
                                            this.extensions.selected_skill_id =
                                                Some(id_sel.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(skill.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(4.))
                                                    .bg(muted)
                                                    .text_size(px(10.))
                                                    .text_color(muted_fg)
                                                    .child(skill.scope.clone()),
                                            )
                                            .when(!res_tags.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(4.))
                                                        .bg(muted.opacity(0.6))
                                                        .text_size(px(10.))
                                                        .text_color(muted_fg)
                                                        .child(res_tags.join(", ")),
                                                )
                                            }),
                                    )
                                    .when(!skill.description.is_empty(), |inner| {
                                        inner.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(muted_fg)
                                                .child(skill.description.clone()),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("skill-act-{}", skill.id)))
                                            .px_2p5()
                                            .py_1()
                                            .rounded_full()
                                            .bg(if is_pinned { primary } else { muted })
                                            .text_color(if is_pinned { primary_fg } else { fg })
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor(CursorStyle::PointingHand)
                                            .child(if is_pinned { "Pinned" } else { "Auto" })
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_a {
                                                    cb(&id_act, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("skill-en-{}", skill.id)))
                                            .px_2()
                                            .py_1()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(border)
                                            .text_size(px(11.))
                                            .text_color(muted_fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(if skill.enabled {
                                                "Enabled"
                                            } else {
                                                "Disabled"
                                            })
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_t {
                                                    cb(&id_toggle, window, cx);
                                                }
                                            }),
                                    ),
                            ),
                    )
                    .when(is_selected, |col| {
                        let mut details = vec![format!("Path: {}", skill.path)];
                        if let Some(pid) = &skill.plugin_id {
                            details.push(format!("Plugin: {pid}"));
                        }
                        if let Some(lic) = &skill.license {
                            details.push(format!("License: {lic}"));
                        }
                        if let Some(compat) = &skill.compatibility {
                            details.push(format!("Compatibility: {compat}"));
                        }
                        if !skill.allowed_tools.is_empty() {
                            details
                                .push(format!("Allowed tools: {}", skill.allowed_tools.join(", ")));
                        }
                        col.child(
                            v_flex()
                                .pt_2()
                                .gap_1()
                                .border_t_1()
                                .border_color(border)
                                .children(details.into_iter().map(|line| {
                                    div().text_size(px(10.5)).text_color(muted_fg).child(line)
                                })),
                        )
                    })
            }))
    }

    pub(crate) fn render_mcp_section_inner(
        &self,
        cx: &Context<Self>,
        standalone_only: bool,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let success = cx.theme().colors.success;
        let danger = cx.theme().colors.danger;
        let warning = cx.theme().colors.warning;

        let on_add = self.on_add_mcp.clone();
        let on_add_http = self.extensions.on_add_mcp_http.clone();
        let on_probe = self.on_probe_mcp.clone();
        let on_toggle = self.on_toggle_mcp.clone();
        let on_del = self.on_delete_mcp.clone();
        let on_policy = self.extensions.on_set_mcp_policy.clone();
        let transport = self.extensions.mcp_transport;
        let servers: Vec<_> = self
            .mcp_servers
            .iter()
            .filter(|s| !standalone_only || s.plugin_id.is_none())
            .collect();

        v_flex()
            .gap_4()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(if standalone_only {
                        "Custom Standalone MCP Servers"
                    } else {
                        "MCP Servers"
                    }),
            )
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        h_flex().gap_1p5().children(
                            [
                                (McpTransportKind::Stdio, "Stdio", "mcp-mode-stdio"),
                                (McpTransportKind::Http, "Streamable HTTP", "mcp-mode-http"),
                            ]
                            .into_iter()
                            .map(|(kind, label, id)| {
                                let sel = transport == kind;
                                div()
                                    .id(id)
                                    .px_3()
                                    .py_1()
                                    .rounded_full()
                                    .bg(if sel { primary } else { muted })
                                    .text_color(if sel { primary_fg } else { fg })
                                    .text_size(px(11.5))
                                    .cursor(CursorStyle::PointingHand)
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.extensions.mcp_transport = kind;
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )
                    .child(match transport {
                        McpTransportKind::Stdio => Form::new()
                            .child(
                                Field::new()
                                    .label("Server name")
                                    .child(Input::new(&self.mcp_name_input)),
                            )
                            .child(
                                Field::new()
                                    .label("Command")
                                    .child(Input::new(&self.mcp_command_input)),
                            )
                            .child(
                                Field::new()
                                    .label("Arguments (space separated)")
                                    .child(Input::new(&self.mcp_args_input)),
                            )
                            .footer(
                                div()
                                    .id("settings-add-mcp")
                                    .px_4()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Add & Handshake")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let name =
                                            this.mcp_name_input.read(cx).value().trim().to_owned();
                                        let cmd = this
                                            .mcp_command_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        let args =
                                            this.mcp_args_input.read(cx).value().trim().to_owned();
                                        if name.is_empty() || cmd.is_empty() {
                                            this.mcp_status_msg =
                                                Some("Enter server name and command.".to_owned());
                                            cx.notify();
                                            return;
                                        }
                                        this.mcp_name_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.mcp_command_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.mcp_args_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        if let Some(cb) = on_add.clone() {
                                            window.defer(cx, move |window, cx| {
                                                cb(&name, &cmd, &args, window, cx);
                                            });
                                        }
                                    })),
                            )
                            .into_any_element(),
                        McpTransportKind::Http | _ => Form::new()
                            .child(
                                Field::new()
                                    .label("Server name")
                                    .child(Input::new(&self.mcp_name_input)),
                            )
                            .child(
                                Field::new()
                                    .label("Endpoint URL")
                                    .child(Input::new(&self.extensions.mcp_url_input)),
                            )
                            .child(
                                Field::new()
                                    .label("Bearer token (optional, encrypted)")
                                    .child(Input::new(&self.extensions.mcp_token_input)),
                            )
                            .footer(
                                div()
                                    .id("settings-add-mcp-http")
                                    .px_4()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Add HTTP & Handshake")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let name =
                                            this.mcp_name_input.read(cx).value().trim().to_owned();
                                        let url = this
                                            .extensions
                                            .mcp_url_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        let token = this
                                            .extensions
                                            .mcp_token_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if name.is_empty() || url.is_empty() {
                                            this.mcp_status_msg =
                                                Some("Enter server name and HTTP URL.".to_owned());
                                            cx.notify();
                                            return;
                                        }
                                        this.mcp_name_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.extensions
                                            .mcp_url_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.extensions
                                            .mcp_token_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        if let Some(cb) = on_add_http.clone() {
                                            window.defer(cx, move |window, cx| {
                                                cb(&name, &url, &token, window, cx);
                                            });
                                        }
                                    })),
                            )
                            .into_any_element(),
                    })
                    .when_some(self.mcp_status_msg.clone(), |col, msg| {
                        col.child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(muted)
                                .text_size(px(12.))
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            )
            .child(
                v_flex()
                    .p_4()
                    .gap_2p5()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(format!("Configured Servers ({})", servers.len())),
                    )
                    .when(servers.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(12.))
                                .text_color(muted_fg)
                                .child("No standalone MCP servers configured yet."),
                        )
                    })
                    .children(servers.into_iter().map(|srv| {
                        let status_opt = self.mcp_statuses.iter().find(|s| s.id == srv.id);
                        let state =
                            status_opt.map_or(McpConnectionState::Disconnected, |s| s.state);
                        let (dot_color, is_pulsing) = match state {
                            McpConnectionState::Connected => (success, false),
                            McpConnectionState::Connecting => (warning, true),
                            McpConnectionState::Error => (danger, false),
                            McpConnectionState::Disconnected | _ => (muted_fg, false),
                        };
                        let sid_probe = srv.id.clone();
                        let sid_toggle = srv.id.clone();
                        let sid_del = srv.id.clone();
                        let cb_probe = on_probe.clone();
                        let cb_toggle = on_toggle.clone();
                        let cb_del = on_del.clone();
                        let cb_pol = on_policy.clone();
                        let detail = match srv.transport {
                            McpTransportKind::Http => srv.url.clone(),
                            _ => format!("{} {}", srv.command, srv.args.join(" ")),
                        };

                        v_flex()
                            .p_3()
                            .gap_1p5()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .bg(muted.opacity(0.35))
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .min_w_0()
                                            .child(pulse_dot(
                                                format!("mcp-cfg-dot-{}", srv.id),
                                                dot_color,
                                                7.,
                                                is_pulsing,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(srv.name.clone()),
                                            )
                                            .when_some(
                                                status_opt.and_then(|s| s.protocol_version.clone()),
                                                |r, ver| {
                                                    r.child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded(px(4.))
                                                            .bg(muted)
                                                            .text_size(px(10.))
                                                            .text_color(muted_fg)
                                                            .child(ver),
                                                    )
                                                },
                                            )
                                            .when_some(
                                                status_opt.and_then(|s| s.latency_ms),
                                                |r, ms| {
                                                    r.child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(muted_fg)
                                                            .child(format_duration_ms(ms)),
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!(
                                                        "mcp-probe-{}",
                                                        srv.id
                                                    )))
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded(px(5.))
                                                    .border_1()
                                                    .border_color(border)
                                                    .text_size(px(11.))
                                                    .text_color(fg)
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(move |s| s.bg(hover_bg))
                                                    .child("Handshake")
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(cb) = &cb_probe {
                                                            cb(&sid_probe, window, cx);
                                                        }
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!(
                                                        "mcp-toggle-{}",
                                                        srv.id
                                                    )))
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded(px(5.))
                                                    .border_1()
                                                    .border_color(border)
                                                    .text_size(px(11.))
                                                    .text_color(muted_fg)
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                                    .child(if srv.enabled {
                                                        "Disable"
                                                    } else {
                                                        "Enable"
                                                    })
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(cb) = &cb_toggle {
                                                            cb(&sid_toggle, window, cx);
                                                        }
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!(
                                                        "mcp-del-{}",
                                                        srv.id
                                                    )))
                                                    .p_1()
                                                    .rounded(px(5.))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(muted_fg)
                                                    .hover(move |s| {
                                                        s.bg(hover_bg).text_color(danger)
                                                    })
                                                    .child(Icon::new(IconName::Trash).size(px(12.)))
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(cb) = &cb_del {
                                                            cb(&sid_del, window, cx);
                                                        }
                                                    }),
                                            ),
                                    ),
                            )
                            .child(div().text_size(px(11.)).text_color(muted_fg).child(detail))
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(muted_fg)
                                            .child("Policy:"),
                                    )
                                    .children(
                                        [
                                            ToolApprovalDefault::Ask,
                                            ToolApprovalDefault::Allow,
                                            ToolApprovalDefault::Deny,
                                        ]
                                        .into_iter()
                                        .map(|pol| {
                                            let is_sel = srv.default_policy == pol;
                                            let sid_p = srv.id.clone();
                                            let cb = cb_pol.clone();
                                            div()
                                                .id(ElementId::from(format!(
                                                    "mcp-pol-{}-{}",
                                                    srv.id,
                                                    pol.label()
                                                )))
                                                .px_2()
                                                .py_0p5()
                                                .rounded_full()
                                                .border_1()
                                                .border_color(if is_sel { primary } else { border })
                                                .bg(if is_sel { primary } else { bg })
                                                .text_color(if is_sel {
                                                    primary_fg
                                                } else {
                                                    muted_fg
                                                })
                                                .text_size(px(10.))
                                                .cursor(CursorStyle::PointingHand)
                                                .child(pol.label())
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &cb {
                                                        cb(&sid_p, pol, window, cx);
                                                    }
                                                })
                                        }),
                                    ),
                            )
                            .when_some(status_opt.and_then(|s| s.error.clone()), |col, err| {
                                col.child(div().text_size(px(11.)).text_color(danger).child(err))
                            })
                            .when_some(status_opt.filter(|s| !s.tools.is_empty()), |col, st| {
                                col.child(div().text_size(px(10.5)).text_color(success).child(
                                    format!(
                                            "Tools ({}): {}",
                                            st.tools.len(),
                                            st.tools
                                                .iter()
                                                .map(|t| t.name.as_str())
                                                .collect::<Vec<_>>()
                                                .join(", ")
                                        ),
                                ))
                            })
                    })),
            )
    }

    pub(crate) fn render_hook_trigger_row(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let cur = self.extensions.hook_trigger;

        h_flex().gap_1p5().flex_wrap().children(
            [
                HookTrigger::PreToolUse,
                HookTrigger::PostToolUse,
                HookTrigger::OnSessionStart,
                HookTrigger::OnTurnEnd,
            ]
            .into_iter()
            .map(|trig| {
                let sel = cur == trig;
                div()
                    .id(ElementId::from(format!("hook-trig-{}", trig.label())))
                    .px_2p5()
                    .py_1()
                    .rounded_full()
                    .bg(if sel { primary } else { muted })
                    .text_color(if sel { primary_fg } else { fg })
                    .text_size(px(11.))
                    .cursor(CursorStyle::PointingHand)
                    .child(trig.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.extensions.hook_trigger = trig;
                        cx.notify();
                    }))
            }),
        )
    }

    pub(crate) fn render_recent_hooks_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let success = cx.theme().colors.success;
        let danger = cx.theme().colors.danger;

        v_flex()
            .p_4()
            .gap_2()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(format!(
                        "Recent Hook Executions ({})",
                        self.extensions.recent_hooks.len()
                    )),
            )
            .when(self.extensions.recent_hooks.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(muted_fg)
                        .child("No hook executions recorded in this session yet."),
                )
            })
            .children(self.extensions.recent_hooks.iter().take(12).map(|rec| {
                v_flex()
                    .p_2()
                    .gap_0p5()
                    .rounded(px(6.))
                    .bg(muted.opacity(0.4))
                    .child(
                        h_flex()
                            .justify_between()
                            .text_size(px(11.5))
                            .child(
                                div()
                                    .text_color(if rec.ok { success } else { danger })
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(format!("{} · {}", rec.name, rec.trigger.label())),
                            )
                            .child(
                                div()
                                    .text_color(muted_fg)
                                    .child(format_duration_ms(rec.duration_ms)),
                            ),
                    )
                    .when(!rec.output.is_empty(), |c| {
                        c.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(muted_fg)
                                .child(rec.output.clone()),
                        )
                    })
            }))
    }
}
