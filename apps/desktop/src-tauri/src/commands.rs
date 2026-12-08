use std::sync::Arc;

use crate::browser::ExternalUrlOpener;
use crate::error::TypedError;
use crate::state::{SidecarConnection, SidecarStatus};
use crate::supervisor::SidecarSupervisor;

#[tauri::command]
pub async fn get_sidecar_connection(
    supervisor: tauri::State<'_, SidecarSupervisor>,
) -> Result<SidecarConnection, TypedError> {
    supervisor.connection().await
}

#[tauri::command]
pub async fn get_sidecar_status(
    supervisor: tauri::State<'_, SidecarSupervisor>,
) -> Result<SidecarStatus, TypedError> {
    Ok(supervisor.status().await)
}

#[tauri::command]
pub async fn restart_sidecar(
    supervisor: tauri::State<'_, SidecarSupervisor>,
) -> Result<SidecarConnection, TypedError> {
    supervisor.restart().await
}

#[tauri::command]
pub async fn open_external_url(
    url: String,
    opener: tauri::State<'_, Arc<dyn ExternalUrlOpener>>,
) -> Result<(), TypedError> {
    opener.open_validated(&url)
}
