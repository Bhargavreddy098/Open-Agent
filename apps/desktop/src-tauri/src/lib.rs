#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod commands;
pub mod error;
pub mod state;
pub mod supervisor;
pub mod token;

use tauri::{Manager, RunEvent};

use crate::supervisor::{SidecarLaunchConfig, SidecarSupervisor};

pub fn run() {
    let supervisor = SidecarSupervisor::new(SidecarLaunchConfig::default_workspace());
    let setup_supervisor = supervisor.clone();

    let builder_result = tauri::Builder::default()
        .manage(supervisor)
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
            commands::restart_sidecar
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
        }
    });
}
