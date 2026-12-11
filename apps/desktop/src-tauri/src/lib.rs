#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod browser;
pub mod commands;
pub mod error;
pub mod keychain;
pub mod state;
pub mod supervisor;
pub mod token;
pub mod vault;

use std::sync::Arc;

use tauri::{Manager, RunEvent};

use crate::browser::{ExternalUrlOpener, OsExternalUrlOpener};
use crate::keychain::{OsKeyringSecretStore, SecretStore};
use crate::supervisor::{SidecarLaunchConfig, SidecarSupervisor};
use crate::vault::VaultServer;

pub fn run() {
    let secret_store: Arc<dyn SecretStore> = Arc::new(OsKeyringSecretStore::new());
    let vault = match tauri::async_runtime::block_on(VaultServer::start(secret_store)) {
        Ok(v) => Some(Arc::new(v)),
        Err(err) => {
            eprintln!("Failed to start internal secret vault bridge: {err}");
            None
        }
    };

    let supervisor =
        SidecarSupervisor::new_with_vault(SidecarLaunchConfig::default_workspace(), vault.clone());
    let setup_supervisor = supervisor.clone();

    let browser_opener: Arc<dyn ExternalUrlOpener> = Arc::new(OsExternalUrlOpener::new());
    let mut builder = tauri::Builder::default()
        .manage(supervisor)
        .manage(browser_opener);
    if let Some(v) = vault {
        builder = builder.manage(v);
    }

    let builder_result = builder
        .setup(move |_app| {
            let boot_supervisor = setup_supervisor.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(err) = boot_supervisor.start().await {
                    eprintln!("Failed to start OpenAgent sidecar on launch: {err}");
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_sidecar_connection,
            commands::get_sidecar_status,
            commands::restart_sidecar,
            commands::open_external_url
        ])
        .build(tauri::generate_context!());

    let app = match builder_result {
        Ok(app) => app,
        Err(err) => {
            eprintln!("Failed to initialize OpenAgent Tauri shell: {err}");
            return;
        }
    };

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            if let Some(supervisor) = app_handle.try_state::<SidecarSupervisor>() {
                let shutdown_supervisor = supervisor.inner().clone();
                tauri::async_runtime::block_on(async move {
                    if let Err(err) = shutdown_supervisor.shutdown().await {
                        eprintln!("Error shutting down OpenAgent sidecar: {err}");
                    }
                });
            }
            if let Some(vault_state) = app_handle.try_state::<Arc<VaultServer>>() {
                let vault_ref = vault_state.inner().clone();
                tauri::async_runtime::block_on(async move {
                    vault_ref.shutdown().await;
                });
            }
        }
    });
}
