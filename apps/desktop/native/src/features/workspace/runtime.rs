//! Runtime readiness projection: pure mapping from host snapshots to the
//! rows the Settings pages render. No state, no fetching.

use crate::contracts::{
    GatewayLifecycleState, GatewayMode, GatewayStatus, ProviderConnectionHealth,
    SidecarLifecycleState, SidecarStatus, VaultState, VaultStatus, WebCapabilityStatus,
};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    description_list::{DescriptionItem, DescriptionList, DescriptionText},
    status_bar::StatusBar,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, FontWeight, Hsla, IntoElement, TestSupportExt as _, div};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadinessTone {
    Neutral,
    Progress,
    Success,
    Warning,
    Danger,
}

/// One capability row derived from the sidecar snapshot.
pub(super) fn web_capability_rows(status: &WebCapabilityStatus) -> Vec<RuntimeRow> {
    let flags = &status.capabilities;
    let row = |id: &'static str, label: &'static str, enabled: bool| RuntimeRow {
        id,
        label,
        value: if enabled { "Available" } else { "Unavailable" }.to_owned(),
        tone: if enabled {
            ReadinessTone::Success
        } else {
            ReadinessTone::Neutral
        },
    };
    vec![
        row("web-search", "Web search", flags.web_search),
        row("web-fetch", "Page reading", flags.web_fetch),
        row("web-crawl", "Website crawling", flags.web_crawl),
        row("web-browser", "Browser rendering", flags.browser_rendering),
        row("web-pdf", "PDF reading", flags.pdf_extraction),
        row("web-ocr", "Scanned document text", flags.ocr),
        row("web-rank", "Semantic ranking", flags.neural_ranking),
    ]
}

pub(super) fn web_runtime_row(status: &WebCapabilityStatus) -> RuntimeRow {
    if status.configured {
        RuntimeRow {
            id: "web-runtime",
            label: "Hound runtime",
            value: format!("Running · {}", status.engine_version),
            tone: ReadinessTone::Success,
        }
    } else {
        RuntimeRow {
            id: "web-runtime",
            label: "Hound runtime",
            value: "Unavailable".to_owned(),
            tone: ReadinessTone::Neutral,
        }
    }
}

pub(super) fn web_profiles_row(status: &WebCapabilityStatus) -> RuntimeRow {
    RuntimeRow {
        id: "web-profiles",
        label: "Installed profiles",
        value: if status.profiles.is_empty() {
            "None".to_owned()
        } else {
            status.profiles.join(", ")
        },
        tone: ReadinessTone::Neutral,
    }
}

/// Shell command an operator can run to add a missing optional profile.
pub(super) fn provision_command(profiles: &[String]) -> String {
    let missing: Vec<&str> = ["documents", "browser"]
        .into_iter()
        .filter(|profile| !profiles.iter().any(|installed| installed == profile))
        .collect();
    if missing.is_empty() {
        return "bun run provision:hound".to_owned();
    }
    let flags = missing
        .into_iter()
        .map(|profile| format!("--profile {profile}"))
        .collect::<Vec<_>>()
        .join(" ");
    format!("bun run provision:hound -- {flags}")
}

pub(super) fn render_web_status(status: &WebCapabilityStatus, cx: &gpui_kit::App) -> AnyElement {
    let rows = web_capability_rows(status);
    let disabled = if status.disabled.is_empty() {
        None
    } else {
        Some(
            v_flex()
                .gap_1()
                .children(status.disabled.iter().map(|entry| {
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{}: {}", entry.capability, entry.reason))
                })),
        )
    };
    let runtime = web_runtime_row(status);
    let mut items = vec![runtime_item(web_profiles_row(status), cx)];
    items.extend(rows.into_iter().map(|row| runtime_item(row, cx)));
    v_flex()
        .id("web-status")
        .test_support()
        .w_full()
        .gap_3()
        .child(
            StatusBar::new()
                .border_0()
                .left(
                    div()
                        .size_2()
                        .rounded_full()
                        .bg(tone_color(runtime.tone, cx)),
                )
                .left(format!("Research tools · {}", runtime.value)),
        )
        .child(runtime_list(items))
        .when_some(disabled, |column, disabled| column.child(disabled))
        .when(
            !status.configured
                || !status.capabilities.pdf_extraction
                || !status.capabilities.browser_rendering,
            |column| {
                column.child(
                    gpui_kit::component::clipboard::Clipboard::new("web-provision-command")
                        .label("Copy setup command")
                        .value(provision_command(&status.profiles))
                        .tooltip("Copy setup command")
                        .accessibility_label("Copy capability install command"),
                )
            },
        )
        .into_any_element()
}

pub(super) fn truncate_detail(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut shortened: String = text.chars().take(limit.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RuntimeRow {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
    pub(super) value: String,
    pub(super) tone: ReadinessTone,
}

pub(super) fn tone_color(tone: ReadinessTone, cx: &gpui_kit::App) -> Hsla {
    let theme = cx.theme();
    match tone {
        ReadinessTone::Neutral => theme.muted_foreground,
        ReadinessTone::Progress => theme.warning,
        ReadinessTone::Success => theme.success,
        ReadinessTone::Warning => theme.warning,
        ReadinessTone::Danger => theme.danger,
    }
}

pub(super) fn host_readiness(host_present: bool, host_error: Option<&str>) -> RuntimeRow {
    let (value, tone) = if host_present {
        ("Running".to_owned(), ReadinessTone::Success)
    } else if let Some(error) = host_error {
        (format!("Failed: {error}"), ReadinessTone::Danger)
    } else {
        ("Unavailable".to_owned(), ReadinessTone::Neutral)
    };
    RuntimeRow {
        id: "runtime-host",
        label: "Host",
        value,
        tone,
    }
}

pub(super) fn vault_readiness(status: &VaultStatus) -> RuntimeRow {
    let (value, tone) = match status.state {
        VaultState::Starting => ("Starting…".to_owned(), ReadinessTone::Progress),
        VaultState::Ready => match status.port {
            Some(port) => (format!("Ready on 127.0.0.1:{port}"), ReadinessTone::Success),
            None => ("Ready".to_owned(), ReadinessTone::Success),
        },
        VaultState::Stopped => ("Stopped".to_owned(), ReadinessTone::Neutral),
        VaultState::Error => match &status.last_error {
            Some(error) => (format!("Failed: {error}"), ReadinessTone::Danger),
            None => ("Failed".to_owned(), ReadinessTone::Danger),
        },
    };
    RuntimeRow {
        id: "runtime-vault",
        label: "Vault bridge",
        value,
        tone,
    }
}

pub(super) fn sidecar_readiness(status: &SidecarStatus) -> RuntimeRow {
    let (value, tone) = match status.state {
        SidecarLifecycleState::Starting => ("Starting…".to_owned(), ReadinessTone::Progress),
        SidecarLifecycleState::Running => match status.port {
            Some(port) => (
                format!("Running on 127.0.0.1:{port}"),
                ReadinessTone::Success,
            ),
            None => ("Running".to_owned(), ReadinessTone::Success),
        },
        SidecarLifecycleState::Restarting => {
            if status.restart_count == 0 {
                ("Restarting".to_owned(), ReadinessTone::Progress)
            } else {
                (
                    format!("Restarting (attempt {})", status.restart_count),
                    ReadinessTone::Progress,
                )
            }
        }
        SidecarLifecycleState::Stopped => ("Stopped".to_owned(), ReadinessTone::Neutral),
        SidecarLifecycleState::Error => match &status.last_error {
            Some(error) => (format!("Failed: {error}"), ReadinessTone::Danger),
            None => ("Failed".to_owned(), ReadinessTone::Danger),
        },
    };
    RuntimeRow {
        id: "runtime-sidecar",
        label: "Sidecar",
        value,
        tone,
    }
}

pub(super) fn gateway_management_readiness(status: &GatewayStatus) -> RuntimeRow {
    let row = |value: String, tone: ReadinessTone| RuntimeRow {
        id: "runtime-gateway-management",
        label: "Gateway management",
        value,
        tone,
    };
    match status.mode {
        GatewayMode::Unconfigured => row("Not configured".to_owned(), ReadinessTone::Neutral),
        GatewayMode::External => row(
            "External (operator managed)".to_owned(),
            ReadinessTone::Neutral,
        ),
        GatewayMode::Managed => match status.state {
            GatewayLifecycleState::Starting => row("Starting…".to_owned(), ReadinessTone::Progress),
            GatewayLifecycleState::Running => match (status.port, status.version.as_deref()) {
                (Some(port), Some(version)) => row(
                    format!("Running on 127.0.0.1:{port} ({version})"),
                    ReadinessTone::Success,
                ),
                (Some(port), None) => row(
                    format!("Running on 127.0.0.1:{port}"),
                    ReadinessTone::Success,
                ),
                (None, Some(version)) => {
                    row(format!("Running ({version})"), ReadinessTone::Success)
                }
                (None, None) => row("Running".to_owned(), ReadinessTone::Success),
            },
            GatewayLifecycleState::Restarting => {
                if status.restart_count == 0 {
                    row("Restarting".to_owned(), ReadinessTone::Progress)
                } else {
                    row(
                        format!("Restarting (attempt {})", status.restart_count),
                        ReadinessTone::Progress,
                    )
                }
            }
            GatewayLifecycleState::Stopped => row("Stopped".to_owned(), ReadinessTone::Neutral),
            GatewayLifecycleState::CleanupPending => row(
                match &status.last_error {
                    Some(error) => format!("Cleanup pending: {error}"),
                    None => "Cleanup pending".to_owned(),
                },
                ReadinessTone::Danger,
            ),
            GatewayLifecycleState::Error => row(
                match &status.last_error {
                    Some(error) => format!("Failed: {error}"),
                    None => "Failed".to_owned(),
                },
                ReadinessTone::Danger,
            ),
        },
    }
}

pub(super) fn gateway_inference_readiness(status: &GatewayStatus) -> RuntimeRow {
    let row = |value: String, tone: ReadinessTone| RuntimeRow {
        id: "runtime-gateway-inference",
        label: "Gateway inference",
        value,
        tone,
    };
    match status.mode {
        GatewayMode::Unconfigured => row("Not configured".to_owned(), ReadinessTone::Neutral),
        GatewayMode::External => row(
            "External (operator managed)".to_owned(),
            ReadinessTone::Neutral,
        ),
        GatewayMode::Managed => match status.state {
            GatewayLifecycleState::Running if status.inference_ready => match status.port {
                Some(port) => row(
                    format!("Ready on 127.0.0.1:{port}/v1"),
                    ReadinessTone::Success,
                ),
                None => row("Ready".to_owned(), ReadinessTone::Success),
            },
            GatewayLifecycleState::Running => row("Unavailable".to_owned(), ReadinessTone::Danger),
            GatewayLifecycleState::Starting | GatewayLifecycleState::Restarting => {
                row("Waiting for gateway…".to_owned(), ReadinessTone::Progress)
            }
            GatewayLifecycleState::CleanupPending | GatewayLifecycleState::Error => {
                row("Unavailable".to_owned(), ReadinessTone::Danger)
            }
            GatewayLifecycleState::Stopped => row("Stopped".to_owned(), ReadinessTone::Neutral),
        },
    }
}

pub(super) fn provider_connections_readiness(
    state: Option<ProviderConnectionHealth>,
) -> RuntimeRow {
    let row = |value: String, tone: ReadinessTone| RuntimeRow {
        id: "runtime-provider-connections",
        label: "Provider connections",
        value,
        tone,
    };
    let Some(state) = state else {
        return row("Unavailable".to_owned(), ReadinessTone::Neutral);
    };
    match state {
        ProviderConnectionHealth::NotLoaded => row("Not loaded".to_owned(), ReadinessTone::Neutral),
        ProviderConnectionHealth::Loading => row("Loading…".to_owned(), ReadinessTone::Progress),
        ProviderConnectionHealth::Failed(error) => {
            row(format!("Failed: {error}"), ReadinessTone::Danger)
        }
        ProviderConnectionHealth::Summary {
            total,
            healthy,
            stale,
            recovery,
            in_progress,
            disconnected,
        } => {
            if total == 0 {
                return row("No connections".to_owned(), ReadinessTone::Neutral);
            }
            let mut parts = Vec::new();
            if healthy > 0 {
                parts.push(format!("{healthy} connected"));
            }
            if stale > 0 {
                parts.push(format!("{stale} stale"));
            }
            if recovery > 0 {
                parts.push(format!("{recovery} need recovery"));
            }
            if in_progress > 0 {
                parts.push(format!("{in_progress} in progress"));
            }
            if disconnected > 0 {
                parts.push(format!("{disconnected} disconnected"));
            }
            let tone = if recovery > 0 {
                ReadinessTone::Danger
            } else if stale > 0 || in_progress > 0 {
                ReadinessTone::Warning
            } else if healthy > 0 {
                ReadinessTone::Success
            } else {
                ReadinessTone::Neutral
            };
            row(parts.join(", "), tone)
        }
    }
}

pub(super) fn gateway_mode_label(mode: GatewayMode) -> &'static str {
    match mode {
        GatewayMode::Managed => "Managed by OpenAgent",
        GatewayMode::External => "External (operator managed)",
        GatewayMode::Unconfigured => "Not configured",
    }
}

pub(super) fn gateway_port_label(status: &GatewayStatus) -> String {
    match status.port {
        Some(port) => format!("127.0.0.1:{port}"),
        None => "Not bound".to_owned(),
    }
}

pub(super) fn detail_heading(label: &'static str, cx: &gpui_kit::App) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

pub(super) fn runtime_list(items: Vec<DescriptionItem>) -> impl IntoElement {
    DescriptionList::horizontal()
        .columns(1)
        .xsmall()
        .label_width(gpui_kit::rems(8.))
        .children(items)
}

pub(super) fn runtime_item(row: RuntimeRow, cx: &gpui_kit::App) -> DescriptionItem {
    let tone = tone_color(row.tone, cx);
    let accessible = format!("{} {}", row.label, row.value);
    let value = div()
        .id(row.id)
        .test_support()
        .aria_label(accessible)
        .min_w_0()
        .text_color(tone)
        .child(row.value);
    DescriptionItem::new(row.label).value(DescriptionText::AnyElement(value.into_any_element()))
}

pub(super) fn detail_item(
    id: &'static str,
    label: &'static str,
    value: String,
    cx: &gpui_kit::App,
) -> DescriptionItem {
    let accessible = format!("{label} {value}");
    let value = div()
        .id(id)
        .test_support()
        .aria_label(accessible)
        .min_w_0()
        .text_color(cx.theme().foreground)
        .child(value);
    DescriptionItem::new(label).value(DescriptionText::AnyElement(value.into_any_element()))
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn host_vault_and_sidecar_readiness_are_distinct() {
        let host_running = host_readiness(true, None);
        assert_eq!(host_running.value, "Running");
        assert_eq!(host_running.tone, ReadinessTone::Success);

        let host_failed = host_readiness(false, Some("Bun runtime not found"));
        assert_eq!(host_failed.value, "Failed: Bun runtime not found");
        assert_eq!(host_failed.tone, ReadinessTone::Danger);

        let vault = vault_readiness(&VaultStatus {
            state: VaultState::Ready,
            port: Some(41000),
            last_error: None,
        });
        assert_eq!(vault.label, "Vault bridge");
        assert_eq!(vault.value, "Ready on 127.0.0.1:41000");
        assert_eq!(vault.tone, ReadinessTone::Success);

        let sidecar = sidecar_readiness(&SidecarStatus {
            state: SidecarLifecycleState::Error,
            port: None,
            restart_count: 2,
            last_error: Some("health probe failed".to_owned()),
        });
        assert_eq!(sidecar.value, "Failed: health probe failed");
        assert_eq!(sidecar.tone, ReadinessTone::Danger);
    }

    #[test]
    fn gateway_management_and_inference_are_reported_separately() {
        let running = GatewayStatus {
            mode: GatewayMode::Managed,
            state: GatewayLifecycleState::Running,
            port: Some(42000),
            version: Some("v2.6.0".to_owned()),
            inference_ready: true,
            gateway_id: Some("0123456789abcdef0123456789abcdef".to_owned()),
            restart_count: 1,
            last_error: None,
        };
        let management = gateway_management_readiness(&running);
        assert_eq!(management.value, "Running on 127.0.0.1:42000 (v2.6.0)");
        assert_eq!(management.tone, ReadinessTone::Success);
        let inference = gateway_inference_readiness(&running);
        assert_eq!(inference.value, "Ready on 127.0.0.1:42000/v1");
        assert_eq!(inference.tone, ReadinessTone::Success);

        let management_only = GatewayStatus {
            inference_ready: false,
            ..running.clone()
        };
        assert_eq!(
            gateway_management_readiness(&management_only).tone,
            ReadinessTone::Success
        );
        let unavailable = gateway_inference_readiness(&management_only);
        assert_eq!(unavailable.value, "Unavailable");
        assert_eq!(unavailable.tone, ReadinessTone::Danger);

        let cleanup_pending = GatewayStatus {
            state: GatewayLifecycleState::CleanupPending,
            port: None,
            version: None,
            inference_ready: true,
            last_error: Some("container removal unconfirmed".to_owned()),
            ..running.clone()
        };
        let cleanup = gateway_management_readiness(&cleanup_pending);
        assert_eq!(
            cleanup.value,
            "Cleanup pending: container removal unconfirmed"
        );
        assert_eq!(cleanup.tone, ReadinessTone::Danger);

        let unconfigured = gateway_management_readiness(&GatewayStatus::default());
        assert_eq!(unconfigured.value, "Not configured");
        assert_eq!(
            gateway_inference_readiness(&GatewayStatus::default()).value,
            "Not configured"
        );
    }

    #[test]
    fn provider_connection_health_summarizes_lifecycle_states() {
        assert_eq!(provider_connections_readiness(None).value, "Unavailable");

        let loading = provider_connections_readiness(Some(ProviderConnectionHealth::Loading));
        assert_eq!(loading.tone, ReadinessTone::Progress);

        let empty = provider_connections_readiness(Some(ProviderConnectionHealth::Summary {
            total: 0,
            healthy: 0,
            stale: 0,
            recovery: 0,
            in_progress: 0,
            disconnected: 0,
        }));
        assert_eq!(empty.value, "No connections");

        let mixed = provider_connections_readiness(Some(ProviderConnectionHealth::Summary {
            total: 5,
            healthy: 1,
            stale: 1,
            recovery: 1,
            in_progress: 1,
            disconnected: 1,
        }));
        assert_eq!(
            mixed.value,
            "1 connected, 1 stale, 1 need recovery, 1 in progress, 1 disconnected"
        );
        assert_eq!(mixed.tone, ReadinessTone::Danger);

        let healthy = provider_connections_readiness(Some(ProviderConnectionHealth::Summary {
            total: 1,
            healthy: 1,
            stale: 0,
            recovery: 0,
            in_progress: 0,
            disconnected: 0,
        }));
        assert_eq!(healthy.value, "1 connected");
        assert_eq!(healthy.tone, ReadinessTone::Success);
    }

    fn sample_web_status(profiles: Vec<&str>, browser: bool) -> WebCapabilityStatus {
        WebCapabilityStatus {
            provider: "hound".to_owned(),
            engine_version: "12.4.1".to_owned(),
            configured: !profiles.is_empty(),
            profiles: profiles.into_iter().map(str::to_owned).collect(),
            capabilities: crate::contracts::WebCapabilityFlags {
                web_search: true,
                web_fetch: true,
                web_crawl: true,
                browser_rendering: browser,
                pdf_extraction: true,
                ocr: true,
                neural_ranking: false,
            },
            disabled: vec![crate::contracts::WebDisabledCapability {
                capability: "web_screenshot".to_owned(),
                reason: "Hound's screenshot tool opens a browser that ignores OpenAgent's egress proxy, so it stays disabled.".to_owned(),
            }],
        }
    }

    #[test]
    fn web_capability_rows_reflect_only_reported_availability() {
        let installed = sample_web_status(vec!["core", "documents"], false);
        let rows = web_capability_rows(&installed);
        let by_id = |id: &str| rows.iter().find(|row| row.id == id).cloned();

        let search = by_id("web-search").expect("search row");
        assert_eq!(search.value, "Available");
        assert_eq!(search.tone, ReadinessTone::Success);

        let browser = by_id("web-browser").expect("browser row");
        assert_eq!(browser.value, "Unavailable");
        assert_eq!(browser.tone, ReadinessTone::Neutral);

        let pdf = by_id("web-pdf").expect("pdf row");
        assert_eq!(pdf.value, "Available");

        let ranking = by_id("web-rank").expect("ranking row");
        assert_eq!(ranking.value, "Unavailable");
    }

    #[test]
    fn web_runtime_and_profiles_rows_describe_the_snapshot() {
        let status = sample_web_status(vec!["core", "documents"], false);
        assert_eq!(web_runtime_row(&status).value, "Running · 12.4.1");
        assert_eq!(web_runtime_row(&status).tone, ReadinessTone::Success);
        assert_eq!(web_profiles_row(&status).value, "core, documents");

        let missing = sample_web_status(vec![], false);
        assert_eq!(web_runtime_row(&missing).value, "Unavailable");
        assert_eq!(web_runtime_row(&missing).tone, ReadinessTone::Neutral);
        assert_eq!(web_profiles_row(&missing).value, "None");
    }

    #[test]
    fn provision_command_names_only_missing_installable_profiles() {
        assert_eq!(
            provision_command(&["core".to_owned(), "documents".to_owned()]),
            "bun run provision:hound -- --profile browser"
        );
        assert_eq!(
            provision_command(&["core".to_owned()]),
            "bun run provision:hound -- --profile documents --profile browser"
        );
        assert_eq!(
            provision_command(&[
                "core".to_owned(),
                "documents".to_owned(),
                "browser".to_owned(),
            ]),
            "bun run provision:hound"
        );
    }
}
