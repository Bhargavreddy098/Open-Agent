//! Settings dialog pages: appearance/motion preferences, runtime readiness,
//! web research capabilities, and keyboard shortcuts.
//!
//! Rendered by `WorkspaceView::render_settings` into the shell's modal dialog.

use super::runtime::{
    detail_heading, detail_item, gateway_inference_readiness, gateway_management_readiness,
    gateway_mode_label, gateway_port_label, host_readiness, provider_connections_readiness,
    render_web_status, runtime_item, runtime_list, sidecar_readiness, truncate_detail,
    vault_readiness,
};
use super::{SettingsPage, WebCapabilitiesLoad, WorkspaceView};
use crate::platform::preferences::{AppearanceMode, ReduceMotionMode};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    form::{Field, Form},
    group_box::GroupBox,
    h_flex,
    kbd::Kbd,
    marker::{Marker, MarkerContent},
    radio::{Radio, RadioGroup},
    scroll::ScrollableElement as _,
    select::Select,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, FontWeight, IntoElement, SharedString, TestSupportExt as _, Window, div,
};

impl WorkspaceView {
    /// The three-way appearance choice as one radio group.
    fn render_appearance_group(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = match self.appearance {
            AppearanceMode::Light => 0,
            AppearanceMode::Dark => 1,
            AppearanceMode::System => 2,
        };
        RadioGroup::horizontal("appearance-choices")
            .selected_index(Some(selected))
            .gap_4()
            .child(Radio::new("appearance-light").label("Light"))
            .child(Radio::new("appearance-dark").label("Dark"))
            .child(Radio::new("appearance-system").label("System"))
            .on_change(cx.listener(|this, index, window, cx| {
                let mode = match index {
                    0 => AppearanceMode::Light,
                    1 => AppearanceMode::Dark,
                    _ => AppearanceMode::System,
                };
                this.set_appearance(mode, window, cx);
            }))
    }

    /// The three-way motion choice as one radio group.
    fn render_motion_group(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = match self.reduce_motion {
            ReduceMotionMode::System => 0,
            ReduceMotionMode::Reduce => 1,
            ReduceMotionMode::Allow => 2,
        };
        RadioGroup::horizontal("motion-choices")
            .selected_index(Some(selected))
            .gap_4()
            .child(Radio::new("motion-system").label("System"))
            .child(Radio::new("motion-reduce").label("Reduce motion"))
            .child(Radio::new("motion-allow").label("Allow motion"))
            .on_change(cx.listener(|this, index, _, cx| {
                let mode = match index {
                    0 => ReduceMotionMode::System,
                    1 => ReduceMotionMode::Reduce,
                    _ => ReduceMotionMode::Allow,
                };
                this.set_reduce_motion_mode(mode, cx);
            }))
    }

    pub(super) fn render_settings(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rem = window.rem_size();
        let height = (window.viewport_size().height - rem * 8.).min(rem * 27.);
        let compact = window.viewport_size().width < rem * 46.;
        let page = self.settings_page;
        let pages = [
            (
                SettingsPage::General,
                "settings-general",
                "General",
                gpui_kit::assets::IconName::Settings,
            ),
            (
                SettingsPage::Providers,
                "settings-providers",
                "Providers",
                gpui_kit::assets::IconName::Cpu,
            ),
            (
                SettingsPage::Connections,
                "settings-connections",
                "Connections",
                gpui_kit::assets::IconName::Network,
            ),
            (
                SettingsPage::Web,
                "settings-web",
                "Web & Research",
                gpui_kit::assets::IconName::Globe,
            ),
            (
                SettingsPage::Shortcuts,
                "settings-shortcuts",
                "Shortcuts",
                gpui_kit::assets::IconName::Keyboard,
            ),
        ];
        let menu = v_flex()
            .gap_1()
            .flex_shrink_0()
            .when(!compact, |column| column.w_40())
            .children(
                pages
                    .into_iter()
                    .filter(|(dest, ..)| {
                        self.providers.is_some()
                            || !matches!(dest, SettingsPage::Providers | SettingsPage::Connections)
                    })
                    .map(|(dest, id, label, icon)| {
                        Button::new(id)
                            .icon(icon)
                            .ghost()
                            .accessibility_label(label)
                            .selected(page == dest)
                            .when(compact, |button| button.tooltip(label))
                            .when(!compact, |button| {
                                button
                                    .w_full()
                                    .child(div().flex_1().truncate().child(label))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.settings_page != dest {
                                    this.clear_form(window, cx);
                                    this.settings_page = dest;
                                    if dest == SettingsPage::Web
                                        && this.web_capabilities == WebCapabilitiesLoad::Idle
                                    {
                                        this.load_web_capabilities(cx);
                                    }
                                    cx.notify();
                                }
                            }))
                    }),
            );
        h_flex()
            .h(height)
            .w_full()
            .items_stretch()
            .gap_3()
            .child(menu)
            .child(div().w_px().bg(cx.theme().border))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id(page.scroll_id())
                    .child(
                        v_flex()
                            .id("settings-section")
                            .test_support()
                            .w_full()
                            .p_1()
                            .gap_4()
                            .when(page == SettingsPage::General, |column| {
                                column.child(self.render_general(cx))
                            })
                            .when_some(self.providers.clone(), |column, panel| {
                                column
                                    .when(page == SettingsPage::Providers, |column| {
                                        column.child(panel.read(cx).catalog().clone())
                                    })
                                    .when(page == SettingsPage::Connections, |column| {
                                        column.child(panel.read(cx).connections().clone())
                                    })
                            })
                            .when(page == SettingsPage::Web, |column| {
                                column.child(self.render_web_research(cx))
                            })
                            .when(page == SettingsPage::Shortcuts, |column| {
                                column.child(self.render_shortcuts(cx))
                            }),
                    ),
            )
    }

    fn render_web_research(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let refresh = Button::new("web-refresh")
            .ghost()
            .small()
            .label("Refresh")
            .disabled(matches!(
                self.web_capabilities,
                WebCapabilitiesLoad::Loading
            ))
            .on_click(cx.listener(|this, _, _window, cx| {
                this.load_web_capabilities(cx);
            }));

        let body = match &self.web_capabilities {
            WebCapabilitiesLoad::Idle | WebCapabilitiesLoad::Loading => div()
                .id("web-loading")
                .test_support()
                .w_full()
                .child(
                    Marker::new()
                        .loading(true)
                        .content(MarkerContent::new().text("Checking web capabilities…")),
                )
                .into_any_element(),
            WebCapabilitiesLoad::Failed(message) => div()
                .id("web-failed")
                .test_support()
                .w_full()
                .child(
                    Alert::error("web-failed-alert", truncate_detail(message, 200))
                        .title("Web capabilities are unavailable"),
                )
                .into_any_element(),
            WebCapabilitiesLoad::Loaded(status) => render_web_status(status, cx),
        };

        v_flex()
            .id("web-research-page")
            .test_support()
            .w_full()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Web & Research"),
                    )
                    .child(refresh),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Chat can search the web and read pages when needed."),
            )
            .child(body)
    }

    fn render_general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let host_row = host_readiness(self.host.is_some(), self.host_error.as_deref());
        let vault_row = vault_readiness(&self.host_status.vault);
        let sidecar_row = sidecar_readiness(&self.host_status.sidecar);
        let gateway_management_row = gateway_management_readiness(&self.host_status.gateway);
        let gateway_inference_row = gateway_inference_readiness(&self.host_status.gateway);
        let provider_connections_row = match &self.providers {
            Some(panel) => {
                provider_connections_readiness(Some(panel.read(cx).connection_health(cx)))
            }
            None => provider_connections_readiness(None),
        };
        let runtime_label = format!(
            "Host {}. Vault bridge {}. Sidecar {}. Gateway management {}. Gateway inference {}. Provider connections {}.",
            host_row.value,
            vault_row.value,
            sidecar_row.value,
            gateway_management_row.value,
            gateway_inference_row.value,
            provider_connections_row.value,
        );
        let restart_enabled = self.host.is_some();
        let gateway = &self.host_status.gateway;
        let sidecar = &self.host_status.sidecar;

        let appearance_group = GroupBox::new()
            .title(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Appearance"),
            )
            .gap_4()
            .child(
                Form::vertical()
                    .child(
                        Field::new()
                            .label("Theme")
                            .child(self.render_appearance_group(cx)),
                    )
                    .child(
                        Field::new().label("Text size").child(
                            div()
                                .id("text-scale-setting")
                                .test_support()
                                .w(gpui_kit::rems(10.))
                                .child(
                                    Select::new(&self.text_scale_select)
                                        .id("text-scale-select")
                                        .small()
                                        .accessibility_label("Text size"),
                                ),
                        ),
                    )
                    .child(
                        Field::new().label("Motion").child(
                            div()
                                .id("motion-setting")
                                .test_support()
                                .child(self.render_motion_group(cx)),
                        ),
                    ),
            )
            .when_some(self.preferences_warning.clone(), |group, warning| {
                group.child(Alert::warning(
                    "preferences-warning-alert",
                    SharedString::from(format!("Couldn't save preferences: {warning}")),
                ))
            });

        let runtime_rows = vec![
            runtime_item(host_row, cx),
            runtime_item(vault_row, cx),
            runtime_item(sidecar_row, cx),
            runtime_item(gateway_management_row, cx),
            runtime_item(gateway_inference_row, cx),
            runtime_item(provider_connections_row, cx),
        ];
        let gateway_details = vec![
            detail_item(
                "runtime-gateway-mode",
                "Mode",
                gateway_mode_label(gateway.mode).to_owned(),
                cx,
            ),
            detail_item(
                "runtime-gateway-id",
                "Gateway ID",
                gateway
                    .gateway_id
                    .clone()
                    .unwrap_or_else(|| "Not assigned".to_owned()),
                cx,
            ),
            detail_item(
                "runtime-gateway-port",
                "Port",
                gateway_port_label(gateway),
                cx,
            ),
            detail_item(
                "runtime-gateway-version",
                "Version",
                gateway
                    .version
                    .clone()
                    .unwrap_or_else(|| "Unknown".to_owned()),
                cx,
            ),
        ];
        let diagnostic_rows = vec![
            detail_item(
                "runtime-sidecar-restarts",
                "Sidecar restarts",
                sidecar.restart_count.to_string(),
                cx,
            ),
            detail_item(
                "runtime-sidecar-last-error",
                "Sidecar last error",
                sidecar
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "None".to_owned()),
                cx,
            ),
            detail_item(
                "runtime-gateway-restarts",
                "Gateway restarts",
                gateway.restart_count.to_string(),
                cx,
            ),
            detail_item(
                "runtime-gateway-last-error",
                "Gateway last error",
                gateway
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "None".to_owned()),
                cx,
            ),
        ];

        v_flex()
            .id("general-page")
            .test_support()
            .gap_4()
            .w_full()
            .child(appearance_group)
            .child(
                GroupBox::new()
                    .title(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Runtime"),
                    )
                    .gap_3()
                    .child(
                        v_flex()
                            .id("runtime-status")
                            .test_support()
                            .role(gpui_kit::Role::Status)
                            .aria_label(runtime_label)
                            .w_full()
                            .gap_3()
                            .child(runtime_list(runtime_rows))
                            .child(
                                v_flex()
                                    .id("managed-gateway-details")
                                    .test_support()
                                    .gap_1()
                                    .child(detail_heading("Managed gateway", cx))
                                    .child(runtime_list(gateway_details)),
                            )
                            .child(
                                v_flex()
                                    .id("restart-diagnostics")
                                    .test_support()
                                    .gap_1()
                                    .child(detail_heading("Restart diagnostics", cx))
                                    .child(runtime_list(diagnostic_rows)),
                            )
                            .child(
                                h_flex().child(
                                    Button::new("restart-sidecar")
                                        .icon(IconName::RefreshCw)
                                        .outline()
                                        .label("Restart sidecar")
                                        .disabled(!restart_enabled)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.restart_sidecar(cx)),
                                        ),
                                ),
                            ),
                    ),
            )
            .child(
                h_flex().child(
                    Button::new("about")
                        .label("About…")
                        .icon(IconName::Info)
                        .ghost()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_about_dialog(window, cx)),
                        ),
                ),
            )
    }

    fn render_shortcuts(&self, cx: &App) -> impl IntoElement {
        v_flex()
            .id("shortcuts-setting")
            .test_support()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Keyboard shortcuts"),
            )
            .child(shortcut_row(cx, "Open or close Settings", "Ctrl+,"))
            .child(shortcut_row(cx, "Open the model picker", "Ctrl+/"))
            .child(shortcut_row(cx, "Close a panel or stop a reply", "Esc"))
            .child(shortcut_row(cx, "Send a message", "Enter"))
            .child(shortcut_row(cx, "Insert a new line", "Shift+Enter"))
    }
}

/// One shortcut row: the action on the left, its keys on the right.
/// One shortcut row: the action on the left, its keys on the right.
fn shortcut_row(cx: &gpui_kit::App, action: &'static str, keys: &'static str) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .w_full()
        .justify_between()
        .gap_2()
        .text_sm()
        .child(div().text_color(muted).child(action))
        .child(Kbd::label(keys).outline())
}
