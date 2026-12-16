//! Background owner of the Bun sidecar and the loopback credential vault.
//!
//! The host owns its own Tokio runtime so no sidecar, vault, or health-check
//! work ever blocks the GPUI thread. The UI only ever reads a `HostStatus`
//! snapshot, which excludes the session token and any raw credential.

use std::future::Future;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::runtime::Runtime;
use tokio::sync::watch;

use crate::contracts::{
    ConnectionProvider, HostStatus, SidecarConnection, SidecarLifecycleState, TypedError,
    TypedErrorCode, VaultState, VaultStatus, sanitize_detail,
};
use crate::platform::keychain::{OsKeyringSecretStore, SecretStore};
use crate::platform::supervisor::{SidecarLaunchConfig, SidecarSupervisor};
use crate::platform::vault::VaultServer;

/// How long a graceful exit waits for the Bun child before giving up.
const CHILD_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a graceful exit waits for the vault listener to close.
const VAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

/// Two worker threads are enough for one child, one listener, and health probes.
const HOST_WORKER_THREADS: usize = 2;

/// Owns the runtime, the sidecar supervisor, and the vault for the app lifetime.
pub struct HostRuntime {
    runtime: Runtime,
    supervisor: Arc<SidecarSupervisor>,
    vault: StdMutex<Option<Arc<VaultServer>>>,
    connection: StdMutex<Option<SidecarConnection>>,
    status: watch::Sender<HostStatus>,
}

impl HostRuntime {
    /// Starts the host and returns immediately; connection happens in the background.
    pub fn launch(config: SidecarLaunchConfig) -> Result<Arc<Self>, TypedError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(HOST_WORKER_THREADS)
            .enable_all()
            .thread_name("openagent-host")
            .build()
            .map_err(|error| {
                TypedError::new(
                    TypedErrorCode::StartupFailed,
                    format!("Failed to start the sidecar host runtime: {error}"),
                )
            })?;

        let (status, _receiver) = watch::channel(HostStatus::default());
        let supervisor = Arc::new(SidecarSupervisor::new(config));

        let host = Arc::new(Self {
            runtime,
            supervisor: supervisor.clone(),
            vault: StdMutex::new(None),
            connection: StdMutex::new(None),
            status: status.clone(),
        });

        host.publish(|current| {
            current.sidecar.state = SidecarLifecycleState::Starting;
            current.vault.state = VaultState::Starting;
        });

        let mut sidecar_status = supervisor.subscribe();
        let connection_cache = host.clone();
        host.runtime.spawn(async move {
            loop {
                if sidecar_status.changed().await.is_err() {
                    return;
                }
                let next = sidecar_status.borrow_and_update().clone();
                let running = next.state == SidecarLifecycleState::Running;
                let connection = if running {
                    connection_cache.supervisor.connection().await.ok()
                } else {
                    None
                };
                if let Ok(mut slot) = connection_cache.connection.lock() {
                    *slot = connection;
                }
                status.send_modify(|current| current.sidecar = next);
            }
        });

        host.runtime.spawn(host.clone().bootstrap());
        Ok(host)
    }

    /// Launches with the launch plan discovered from the running executable.
    pub fn launch_default() -> Result<Arc<Self>, TypedError> {
        Self::launch(SidecarLaunchConfig::resolve()?)
    }

    /// Latest UI-safe snapshot. Cheap enough to poll from a render path.
    pub fn status(&self) -> HostStatus {
        self.status.borrow().clone()
    }

    /// Requests a manual restart without blocking the caller.
    pub fn restart_sidecar(&self) {
        let supervisor = self.supervisor.clone();
        self.runtime.spawn(async move {
            if let Err(error) = supervisor.restart().await {
                eprintln!("[host] sidecar restart failed: {error}");
            }
        });
    }

    /// Current authenticated connection, read from the cached snapshot.
    ///
    /// The watch loop keeps this in step with the supervisor, so the transport
    /// can resolve the live token with a plain lock read and never blocks the
    /// UI thread on the Tokio runtime.
    pub fn current_connection(&self) -> Result<SidecarConnection, TypedError> {
        let guard = self.connection.lock().map_err(|_| {
            TypedError::new(
                TypedErrorCode::LockPoisoned,
                "The sidecar connection cache is unavailable",
            )
        })?;
        guard.clone().ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::NotRunning,
                "Sidecar is not currently running",
            )
        })
    }

    /// Bounded, blocking shutdown for the app-quit path.
    ///
    /// GPUI only gives quit observers 200 ms, so the child and listener are
    /// stopped here, before the quit future is returned.
    pub fn shutdown_blocking(&self) {
        let supervisor = self.supervisor.clone();
        let vault = self.vault.lock().ok().and_then(|slot| slot.clone());

        let child_outcome = self.runtime.block_on(async {
            tokio::time::timeout(CHILD_SHUTDOWN_TIMEOUT, supervisor.shutdown()).await
        });
        let child_error = match child_outcome {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.message),
            Err(_) => Some("Timed out waiting for the sidecar to exit".to_owned()),
        };

        let vault_error = match vault {
            Some(vault) => self
                .runtime
                .block_on(async {
                    tokio::time::timeout(VAULT_SHUTDOWN_TIMEOUT, vault.shutdown()).await
                })
                .err()
                .map(|_| "Timed out waiting for the vault listener to close".to_owned()),
            None => None,
        };

        if let Ok(mut slot) = self.connection.lock() {
            *slot = None;
        }

        self.publish(|current| {
            current.sidecar.state = SidecarLifecycleState::Stopped;
            current.sidecar.port = None;
            current.sidecar.last_error = child_error.as_deref().map(sanitize_detail);
            current.vault = VaultStatus {
                state: VaultState::Stopped,
                port: None,
                last_error: vault_error.as_deref().map(sanitize_detail),
            };
        });
    }

    /// Starts the vault bridge, then the sidecar. Failures stay visible in status.
    async fn bootstrap(self: Arc<Self>) {
        match VaultServer::start(Arc::new(OsKeyringSecretStore::new()) as Arc<dyn SecretStore>)
            .await
        {
            Ok(vault) => {
                let vault = Arc::new(vault);
                self.supervisor.attach_vault(vault.clone());
                let port = vault.port();
                if let Ok(mut slot) = self.vault.lock() {
                    *slot = Some(vault);
                }
                self.publish(|current| {
                    current.vault = VaultStatus {
                        state: VaultState::Ready,
                        port: Some(port),
                        last_error: None,
                    };
                });
            }
            Err(error) => {
                // Provider credentials stay unavailable, but chat still works.
                let message = sanitize_detail(&error.message);
                self.publish(|current| {
                    current.vault = VaultStatus {
                        state: VaultState::Error,
                        port: None,
                        last_error: Some(message),
                    };
                });
            }
        }

        if let Err(error) = self.supervisor.start().await {
            eprintln!("[host] sidecar failed to start: {error}");
        }
    }

    fn publish(&self, apply: impl FnOnce(&mut HostStatus)) {
        self.status.send_modify(apply);
    }

    /// Runs an async future on the host's Tokio runtime and returns a oneshot
    /// receiver so the GPUI thread never blocks on I/O.
    pub fn spawn_task<T, F>(&self, future: F) -> tokio::sync::oneshot::Receiver<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let result = future.await;
            let _ = sender.send(result);
        });
        receiver
    }

    /// Runs a short bounded future synchronously during application shutdown.
    pub fn block_on_bounded<T, F>(&self, timeout: Duration, future: F) -> Option<T>
    where
        F: Future<Output = T>,
    {
        self.runtime
            .block_on(async { tokio::time::timeout(timeout, future).await })
            .ok()
    }
}

impl ConnectionProvider for HostRuntime {
    fn current_connection(&self) -> Result<SidecarConnection, TypedError> {
        HostRuntime::current_connection(self)
    }
}
