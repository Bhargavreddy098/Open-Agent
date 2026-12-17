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
    ConnectionProvider, GatewayLifecycleState, GatewayMode, GatewayStatus, HostStatus,
    SidecarConnection, SidecarLifecycleState, TypedError, TypedErrorCode, VaultState, VaultStatus,
    sanitize_detail,
};
use crate::platform::gateway::container::ContainerGatewayConfig;
use crate::platform::gateway::{GatewayLaunchConfig, GatewayStartupPlan, GatewaySupervisor};
use crate::platform::hound::HoundSupervisor;
use crate::platform::secrets::keychain::{OsKeyringSecretStore, SecretStore};
use crate::platform::secrets::vault::VaultServer;
use crate::platform::sidecar::{SidecarLaunchConfig, SidecarSupervisor};

/// How long a graceful exit waits for the Bun child before giving up.
const CHILD_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a graceful exit waits for the managed gateway to exit.
const GATEWAY_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(40);

/// How long a graceful exit waits for the vault listener to close.
const VAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

/// How long a graceful exit waits for Hound to terminate its process tree.
const HOUND_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(6);

/// Two worker threads are enough for one child, one listener, and health probes.
const HOST_WORKER_THREADS: usize = 2;

/// Owns the runtime, the sidecar supervisor, the managed gateway, and the vault.
pub struct HostRuntime {
    runtime: Runtime,
    supervisor: Arc<SidecarSupervisor>,
    gateway: Option<Arc<GatewaySupervisor>>,
    hound: StdMutex<Option<Arc<HoundSupervisor>>>,
    start_hound: bool,
    hound_gateway_host: &'static str,
    vault: StdMutex<Option<Arc<VaultServer>>>,
    connection: StdMutex<Option<SidecarConnection>>,
    status: watch::Sender<HostStatus>,
}

impl HostRuntime {
    /// Starts the host and returns immediately; connection happens in the background.
    pub fn launch(config: SidecarLaunchConfig) -> Result<Arc<Self>, TypedError> {
        Self::launch_with_startup_plan(config, GatewayStartupPlan::Disabled, false)
    }

    /// Starts the host with an optional app-owned gateway launch plan.
    pub fn launch_with_gateway(
        config: SidecarLaunchConfig,
        gateway: Option<GatewayLaunchConfig>,
    ) -> Result<Arc<Self>, TypedError> {
        let plan = match gateway {
            Some(gateway) => GatewayStartupPlan::Managed(gateway),
            None => GatewayStartupPlan::Disabled,
        };
        Self::launch_with_startup_plan(config, plan, false)
    }

    /// Starts the host with an explicit managed container gateway (tests/live).
    pub fn launch_with_container_gateway(
        config: SidecarLaunchConfig,
        gateway: ContainerGatewayConfig,
    ) -> Result<Arc<Self>, TypedError> {
        Self::launch_with_startup_plan(
            config,
            GatewayStartupPlan::ManagedContainer(Box::new(gateway)),
            false,
        )
    }

    /// Launches with the launch plan discovered from the running executable.
    pub fn launch_default() -> Result<Arc<Self>, TypedError> {
        let config = SidecarLaunchConfig::resolve()?;
        let plan = GatewayStartupPlan::resolve_default();
        Self::launch_with_startup_plan(config, plan, true)
    }

    fn launch_with_startup_plan(
        config: SidecarLaunchConfig,
        gateway_plan: GatewayStartupPlan,
        start_hound: bool,
    ) -> Result<Arc<Self>, TypedError> {
        let hound_gateway_host = match &gateway_plan {
            GatewayStartupPlan::ManagedContainer(_) => "host.docker.internal",
            _ => "127.0.0.1",
        };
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
        let (gateway, initial_gateway) = match gateway_plan {
            GatewayStartupPlan::Managed(config) => {
                supervisor.attach_gateway_env(Vec::new(), true);
                let gateway = Arc::new(GatewaySupervisor::new(config));
                let status = GatewayStatus {
                    mode: GatewayMode::Managed,
                    state: GatewayLifecycleState::Starting,
                    ..Default::default()
                };
                (Some(gateway), status)
            }
            GatewayStartupPlan::ManagedContainer(config) => {
                supervisor.attach_gateway_env(Vec::new(), true);
                let gateway = Arc::new(GatewaySupervisor::new_container(*config));
                let status = GatewayStatus {
                    mode: GatewayMode::Managed,
                    state: GatewayLifecycleState::Starting,
                    ..Default::default()
                };
                (Some(gateway), status)
            }
            GatewayStartupPlan::External => (
                None,
                GatewayStatus {
                    mode: GatewayMode::External,
                    state: GatewayLifecycleState::Stopped,
                    ..Default::default()
                },
            ),
            GatewayStartupPlan::Disabled => (None, GatewayStatus::default()),
            GatewayStartupPlan::Unavailable(error) => {
                supervisor.attach_gateway_env(Vec::new(), true);
                (
                    None,
                    GatewayStatus {
                        mode: GatewayMode::Managed,
                        state: GatewayLifecycleState::Error,
                        last_error: Some(error.to_string()),
                        ..Default::default()
                    },
                )
            }
        };

        let host = Arc::new(Self {
            runtime,
            supervisor: supervisor.clone(),
            gateway: gateway.clone(),
            hound: StdMutex::new(None),
            start_hound,
            hound_gateway_host,
            vault: StdMutex::new(None),
            connection: StdMutex::new(None),
            status: status.clone(),
        });

        host.publish(|current| {
            current.sidecar.state = SidecarLifecycleState::Starting;
            current.vault.state = VaultState::Starting;
            current.gateway = initial_gateway;
        });

        let mut sidecar_status = supervisor.subscribe();
        let connection_cache = host.clone();
        let sidecar_status_sender = status.clone();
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
                sidecar_status_sender.send_modify(|current| current.sidecar = next);
            }
        });

        if let Some(gateway) = gateway {
            let mut gateway_status = gateway.subscribe();
            let gateway_status_sender = status;
            host.runtime.spawn(async move {
                loop {
                    if gateway_status.changed().await.is_err() {
                        return;
                    }
                    let next = gateway_status.borrow_and_update().clone();
                    gateway_status_sender.send_modify(|current| current.gateway = next);
                }
            });
        }

        host.runtime.spawn(host.clone().bootstrap());
        Ok(host)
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
    /// GPUI only gives quit observers 200 ms, so the children and listener are
    /// stopped here, before the quit future is returned.
    pub fn shutdown_blocking(&self) {
        let supervisor = self.supervisor.clone();
        let gateway = self.gateway.clone();
        let hound = self.hound.lock().ok().and_then(|mut slot| slot.take());
        let vault = self.vault.lock().ok().and_then(|slot| slot.clone());

        let child_outcome = self.runtime.block_on(async {
            tokio::time::timeout(CHILD_SHUTDOWN_TIMEOUT, supervisor.shutdown()).await
        });
        let child_error = match child_outcome {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.message),
            Err(_) => Some("Timed out waiting for the sidecar to exit".to_owned()),
        };

        let hound_outcome = match hound {
            Some(hound) => self.runtime.block_on(async {
                tokio::time::timeout(HOUND_SHUTDOWN_TIMEOUT, hound.shutdown()).await
            }),
            None => Ok(()),
        };
        if hound_outcome.is_err() {
            eprintln!("[host] timed out waiting for Hound to stop");
        }

        let gateway_status = match gateway {
            Some(gateway) => {
                let outcome = self.runtime.block_on(async {
                    tokio::time::timeout(GATEWAY_SHUTDOWN_TIMEOUT, gateway.shutdown()).await
                });
                let mut status = gateway.status();
                match outcome {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        if status.last_error.is_none() {
                            status.last_error = Some(error.message);
                        }
                        if status.state == GatewayLifecycleState::Stopped {
                            status.state = GatewayLifecycleState::CleanupPending;
                        }
                    }
                    Err(_) => {
                        if status.state != GatewayLifecycleState::Stopped {
                            status.state = GatewayLifecycleState::CleanupPending;
                        }
                        status.last_error = Some(
                            "Timed out waiting for the managed gateway shutdown to complete"
                                .to_owned(),
                        );
                    }
                }
                if let Some(error) = status.last_error.as_mut() {
                    *error = sanitize_detail(error);
                }
                Some(status)
            }
            None => None,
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
            if let Some(status) = gateway_status {
                current.gateway = status;
            }
            current.vault = VaultStatus {
                state: VaultState::Stopped,
                port: None,
                last_error: vault_error.as_deref().map(sanitize_detail),
            };
        });
    }

    /// Starts the vault bridge, managed gateway, then the sidecar. Failures
    /// stay visible in status without blocking the desktop shell.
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

        let gateway = self.gateway.clone();
        let start_hound = self.start_hound;
        let hound_gateway_host = self.hound_gateway_host;
        let gateway_future = async move {
            let mut env = Vec::new();
            if let Some(gateway) = gateway {
                match gateway.start().await {
                    Ok(()) => match gateway.sidecar_env().await {
                        Ok(values) => env = values,
                        Err(error) => {
                            eprintln!("[host] managed gateway environment unavailable: {error}");
                        }
                    },
                    Err(error) => {
                        eprintln!("[host] managed gateway failed to start: {error}");
                    }
                }
            }
            env
        };
        let hound_future = async move {
            if !start_hound {
                return None;
            }
            match HoundSupervisor::start_managed(hound_gateway_host).await {
                Ok(supervisor) => Some(Arc::new(supervisor)),
                Err(error) => {
                    eprintln!(
                        "[host] Hound MCP unavailable: {}",
                        sanitize_detail(&error.message)
                    );
                    None
                }
            }
        };
        let (gateway_env, hound) = tokio::join!(gateway_future, hound_future);
        if !gateway_env.is_empty() {
            self.supervisor.attach_gateway_env(gateway_env, true);
        }
        if let Some(hound) = hound {
            self.supervisor.attach_hound_env(hound.sidecar_env());
            hound.start_supervision();
            if let Ok(mut slot) = self.hound.lock() {
                *slot = Some(hound);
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
