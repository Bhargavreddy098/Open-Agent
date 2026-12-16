//! Provider connection lifecycle: list, connect, rotate, disconnect, recover,
//! and model discovery.
//!
//! The state machine owns one in-flight write at a time. A write is never
//! replayed automatically: when the outcome is unknown the UI tells the user to
//! reload before retrying. The API key lives only in the transient input state
//! and is cleared on submit or cancel.

use std::sync::Arc;

use crate::contracts::{ConnectionInput, DiscoveredModelCatalog, ProviderConnection};
use crate::platform::host::HostRuntime;
use crate::transport::{self, TransportError};

/// Supplies every provider-connection operation.
///
/// The host implements this over its Tokio runtime; tests implement it with
/// deterministic answers so busy, error, and recovery states can be driven
/// without a child process.
pub trait ConnectionActions: Send + Sync {
    fn list_connections(
        &self,
    ) -> tokio::sync::oneshot::Receiver<Result<Vec<ProviderConnection>, TransportError>>;

    fn connect(
        &self,
        input: ConnectionInput,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>>;

    fn rotate(
        &self,
        connection_id: String,
        api_key: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>>;

    fn disconnect(
        &self,
        connection_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>>;

    fn delete(
        &self,
        connection_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>>;

    fn recover(
        &self,
        connection_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>>;

    fn models(
        &self,
        connection_id: String,
        refresh: bool,
    ) -> tokio::sync::oneshot::Receiver<Result<DiscoveredModelCatalog, TransportError>>;
}

impl ConnectionActions for Arc<HostRuntime> {
    fn list_connections(
        &self,
    ) -> tokio::sync::oneshot::Receiver<Result<Vec<ProviderConnection>, TransportError>> {
        let host = self.clone();
        self.spawn_task(async move { transport::fetch_connections(host.as_ref()).await })
    }

    fn connect(
        &self,
        input: ConnectionInput,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        let host = self.clone();
        self.spawn_task(async move { transport::connect_provider(host.as_ref(), &input).await })
    }

    fn rotate(
        &self,
        connection_id: String,
        api_key: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        let host = self.clone();
        self.spawn_task(async move {
            transport::rotate_connection(host.as_ref(), &connection_id, &api_key).await
        })
    }

    fn disconnect(
        &self,
        connection_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        let host = self.clone();
        self.spawn_task(async move {
            transport::disconnect_connection(host.as_ref(), &connection_id).await
        })
    }

    fn delete(
        &self,
        connection_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        let host = self.clone();
        self.spawn_task(
            async move { transport::delete_connection(host.as_ref(), &connection_id).await },
        )
    }

    fn recover(
        &self,
        connection_id: String,
    ) -> tokio::sync::oneshot::Receiver<Result<ProviderConnection, TransportError>> {
        let host = self.clone();
        self.spawn_task(async move {
            transport::recover_connection(host.as_ref(), &connection_id).await
        })
    }

    fn models(
        &self,
        connection_id: String,
        refresh: bool,
    ) -> tokio::sync::oneshot::Receiver<Result<DiscoveredModelCatalog, TransportError>> {
        let host = self.clone();
        self.spawn_task(async move {
            transport::fetch_models(host.as_ref(), &connection_id, refresh).await
        })
    }
}

/// Load state of the connection list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionsLoad {
    Idle,
    Loading,
    Loaded(Vec<ProviderConnection>),
    Failed(String),
}

/// Load state of one provider's model catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelsState {
    Idle,
    Loading,
    Loaded {
        connection_id: String,
        models: Vec<crate::contracts::DiscoveredModel>,
        source: String,
    },
    Failed(String),
}

/// What the connection panel currently holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionsState {
    pub load: ConnectionsLoad,
    /// Connection id (or `"connect"`) of the write currently in flight.
    pub busy: Option<String>,
    /// Last write failure, already safe to display.
    pub error: Option<String>,
    pub models: ModelsState,
}

impl Default for ConnectionsState {
    fn default() -> Self {
        Self {
            load: ConnectionsLoad::Idle,
            busy: None,
            error: None,
            models: ModelsState::Idle,
        }
    }
}

impl ConnectionsState {
    /// True when a write is in flight; the UI disables mutating actions.
    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    /// Connected rows only, for the configured list.
    pub fn connected(&self) -> Vec<&ProviderConnection> {
        match &self.load {
            ConnectionsLoad::Loaded(rows) => rows
                .iter()
                .filter(|row| row.status == "connected")
                .collect(),
            _ => Vec::new(),
        }
    }

    /// All rows from the last successful load.
    pub fn rows(&self) -> &[ProviderConnection] {
        match &self.load {
            ConnectionsLoad::Loaded(rows) => rows,
            _ => &[],
        }
    }
}

/// Renders a transport failure as one short, secret-free sentence.
pub fn describe_connection_error(error: &TransportError) -> String {
    match error.code {
        transport::TransportErrorCode::NotRunning => "The sidecar is not running yet.".to_owned(),
        transport::TransportErrorCode::Timeout => {
            "The sidecar did not answer in time.".to_owned()
        }
        transport::TransportErrorCode::Network => "Could not reach the sidecar.".to_owned(),
        transport::TransportErrorCode::Http => match error.status {
            Some(400) => "The provider configuration was rejected.".to_owned(),
            Some(401) => "The sidecar rejected the session token.".to_owned(),
            Some(404) => "That connection no longer exists.".to_owned(),
            Some(409) => "That connection already exists or is busy.".to_owned(),
            Some(502) => {
                let detail = error
                    .message
                    .strip_prefix("GATEWAY_UNAVAILABLE: ")
                    .unwrap_or(&error.message)
                    .trim();
                if detail.is_empty() || detail.starts_with("Sidecar responded with HTTP") {
                    "The sidecar answered with HTTP 502.".to_owned()
                } else {
                    detail.to_owned()
                }
            }
            Some(503) => "Provider management is not available.".to_owned(),
            Some(status) => format!("The sidecar answered with HTTP {status}."),
            None => "The sidecar rejected the request.".to_owned(),
        },
        transport::TransportErrorCode::InvalidPayload => {
            "The sidecar returned an unexpected payload.".to_owned()
        }
        transport::TransportErrorCode::UnknownOutcome => {
            "The connection dropped before the result was confirmed. Reload providers before retrying."
                .to_owned()
        }
    }
}
