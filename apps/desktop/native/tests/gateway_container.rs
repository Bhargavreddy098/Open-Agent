//! Live managed-container gateway verification.
//!
//! These tests are ignored by default and require Docker plus the pinned
//! Bifrost image. Run explicitly with:
//!   OPENAGENT_RUN_GATEWAY_CONTAINER_TESTS=1 cargo test --test gateway_container -- --ignored --test-threads=1

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use openagent_native::contracts::{GatewayLifecycleState, GatewayMode, TypedErrorCode};
use openagent_native::platform::gateway::GatewaySupervisor;
use openagent_native::platform::gateway::artifact::{
    ArtifactLocations, GatewayArtifactManifest, resolve_artifact_locations, target_platform,
};
use openagent_native::platform::gateway::container::{
    ContainerGatewayConfig, resolve_docker_executable,
};
use openagent_native::platform::gateway::state::{
    GatewaySecretStore, InMemoryGatewaySecretStore, ManagedGatewayPaths,
};

const LIVE_ENV: &str = "OPENAGENT_RUN_GATEWAY_CONTAINER_TESTS";

fn require_live() {
    assert!(
        std::env::var(LIVE_ENV).ok().as_deref() == Some("1"),
        "{LIVE_ENV}=1 is required to run live container gateway tests"
    );
}

fn manifest_for_repo() -> GatewayArtifactManifest {
    let manifest_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("gateway-artifact.json");
    GatewayArtifactManifest::load_verified(
        &ArtifactLocations {
            manifest_path,
            package_manifest_path: None,
        },
        target_platform(),
    )
    .expect("repository gateway artifact manifest")
}

fn docker_path() -> PathBuf {
    let paths: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    resolve_docker_executable(&|name| std::env::var(name).ok(), &paths)
        .expect("Docker CLI must be available for live gateway tests")
}

fn run_docker(docker: &Path, args: &[&str]) -> Output {
    Command::new(docker)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run docker CLI")
}

fn docker_ok(docker: &Path, args: &[&str]) -> String {
    let output = run_docker(docker, args);
    assert!(
        output.status.success(),
        "docker {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn inspect_json(docker: &Path, target: &str) -> Option<serde_json::Value> {
    let output = run_docker(
        docker,
        &["container", "inspect", "--format", "{{json .}}", target],
    );
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind free port");
    listener.local_addr().expect("free port addr").port()
}

fn managed_container_name(gateway_id: &str) -> String {
    format!("openagent-managed-gateway-{}", &gateway_id[..16])
}

fn config_for(
    base: &Path,
    docker: &Path,
    store: Arc<InMemoryGatewaySecretStore>,
    port: u16,
) -> ContainerGatewayConfig {
    let artifact = manifest_for_repo();
    let exe = std::env::current_exe().expect("current exe");
    let locations = resolve_artifact_locations(&exe, &|name| std::env::var(name).ok())
        .expect("artifact locations");
    ContainerGatewayConfig {
        paths: ManagedGatewayPaths::from_base(base, &artifact),
        artifact,
        artifact_locations: locations,
        docker_executable: docker.to_path_buf(),
        port,
        secret_store: store,
        startup_timeout: Duration::from_secs(60),
        health_timeout: Duration::from_secs(3),
        stop_timeout: Duration::from_secs(10),
        cleanup_timeout: Duration::from_secs(10),
        max_restarts: 2,
        base_backoff: Duration::from_millis(100),
    }
}

struct FixtureGuard {
    docker: PathBuf,
    name: String,
    active: bool,
}

impl FixtureGuard {
    fn create(docker: &Path, name: String, reference: &str) -> Self {
        let output = run_docker(docker, &["create", "--name", &name, reference]);
        assert!(
            output.status.success(),
            "docker create fixture failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Self {
            docker: docker.to_path_buf(),
            name,
            active: true,
        }
    }

    fn remove_and_defuse(&mut self) {
        if self.active {
            let _ = run_docker(&self.docker, &["rm", "-f", &self.name]);
            self.active = false;
        }
    }
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        self.remove_and_defuse();
    }
}

async fn wait_for<F>(timeout: Duration, mut predicate: F) -> bool
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        if predicate() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

fn unique_suffix() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires OPENAGENT_RUN_GATEWAY_CONTAINER_TESTS=1 and Docker with the pinned Bifrost image"]
async fn managed_bifrost_container_lifecycle_and_ownership_live() {
    require_live();
    let docker = docker_path();
    let manifest = manifest_for_repo();
    let temp = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(InMemoryGatewaySecretStore::new());
    let port = free_port();
    let config = config_for(temp.path(), &docker, store.clone(), port);
    let supervisor = GatewaySupervisor::new_container(config.clone());

    let external_before = inspect_json(&docker, "openagent-bifrost");
    let mut unrelated = FixtureGuard::create(
        &docker,
        format!("openagent-unrelated-fixture-{}", unique_suffix()),
        &manifest.image.reference,
    );
    let unrelated_id = inspect_json(&docker, &unrelated.name)
        .and_then(|value| {
            value
                .get("Id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .expect("unrelated fixture identity");

    supervisor.start().await.expect("managed gateway starts");
    let running = supervisor.status();
    assert_eq!(running.mode, GatewayMode::Managed);
    assert_eq!(running.state, GatewayLifecycleState::Running);
    assert_eq!(running.port, Some(port));
    assert_eq!(running.version.as_deref(), Some("v2.6.0"));
    assert!(running.inference_ready);
    assert_eq!(running.restart_count, 0);
    assert!(running.last_error.is_none());
    let gateway_id = running
        .gateway_id
        .clone()
        .expect("persistent gateway identity");
    assert_eq!(gateway_id.len(), 32);
    assert!(store.get(&gateway_id).unwrap().is_some());
    let initial_credentials = store.get(&gateway_id).unwrap().expect("credentials");
    assert!(config.paths.identity_file.is_file());
    assert!(
        !config.paths.config_file.exists(),
        "bootstrap config removed after startup"
    );
    assert!(config.paths.data_dir.join("config.db").is_file());

    let container_name = managed_container_name(&gateway_id);
    let first_inspect = inspect_json(&docker, &container_name).expect("managed container exists");
    let first_id = first_inspect["Id"]
        .as_str()
        .expect("container id")
        .to_owned();
    assert_eq!(
        first_inspect["State"]["Running"],
        serde_json::Value::Bool(true)
    );
    assert_eq!(
        first_inspect["Config"]["Labels"]["openagent.managed"],
        serde_json::Value::String("true".to_owned())
    );
    assert_eq!(
        first_inspect["Config"]["Labels"]["openagent.gateway.id"],
        serde_json::Value::String(gateway_id.clone())
    );
    assert_eq!(
        first_inspect["HostConfig"]["ReadonlyRootfs"],
        serde_json::Value::Bool(true)
    );
    assert_eq!(
        first_inspect["HostConfig"]["Privileged"],
        serde_json::Value::Bool(false)
    );
    assert_eq!(
        first_inspect["Config"]["User"],
        serde_json::Value::String("1000:0".to_owned())
    );
    let port_map = docker_ok(&docker, &["port", &container_name, "8080/tcp"]);
    assert_eq!(port_map, format!("127.0.0.1:{port}"));
    let status_json = serde_json::to_string(&running).expect("status json");
    assert!(!status_json.contains("management"));
    assert!(!status_json.contains("encryption"));

    #[cfg(windows)]
    {
        let acl_output = Command::new("icacls")
            .arg(&config.paths.identity_file)
            .output()
            .expect("icacls identity");
        assert!(acl_output.status.success());
        let acl_text = String::from_utf8_lossy(&acl_output.stdout).to_ascii_lowercase();
        assert!(
            !acl_text.contains("everyone"),
            "ACL must not grant Everyone"
        );
        assert!(
            !acl_text.contains("builtin\\users"),
            "ACL must not grant Users"
        );
    }

    // Real crash recovery: kill the verified container and let the supervisor
    // recreate it while preserving identity and credentials.
    docker_ok(&docker, &["kill", &first_id]);
    let recovered = wait_for(Duration::from_secs(70), || {
        let status = supervisor.status();
        status.state == GatewayLifecycleState::Running
            && status.restart_count >= 1
            && inspect_json(&docker, &container_name)
                .and_then(|value| value["Id"].as_str().map(str::to_owned))
                .is_some_and(|id| id != first_id)
    })
    .await;
    assert!(recovered, "supervisor recovers the crashed container");
    let after_crash = supervisor.status();
    assert_eq!(after_crash.gateway_id.as_deref(), Some(gateway_id.as_str()));
    assert_eq!(
        store.get(&gateway_id).unwrap(),
        Some(initial_credentials.clone())
    );
    assert!(!config.paths.config_file.exists());

    let before_manual = inspect_json(&docker, &container_name)
        .and_then(|value| value["Id"].as_str().map(str::to_owned))
        .expect("container before manual restart");
    supervisor
        .restart()
        .await
        .expect("manual container restart");
    let after_manual = supervisor.status();
    assert_eq!(after_manual.state, GatewayLifecycleState::Running);
    assert_eq!(
        after_manual.gateway_id.as_deref(),
        Some(gateway_id.as_str())
    );
    let restarted_id = inspect_json(&docker, &container_name)
        .and_then(|value| value["Id"].as_str().map(str::to_owned))
        .expect("container after manual restart");
    assert_ne!(restarted_id, before_manual);
    assert_eq!(
        store.get(&gateway_id).unwrap(),
        Some(initial_credentials.clone())
    );

    supervisor.shutdown().await.expect("clean shutdown");
    let stopped = supervisor.status();
    assert_eq!(stopped.state, GatewayLifecycleState::Stopped);
    assert!(stopped.port.is_none());
    assert!(stopped.version.is_none());
    assert!(stopped.last_error.is_none());
    assert!(
        inspect_json(&docker, &container_name).is_none(),
        "container removed on clean shutdown"
    );
    assert!(
        config.paths.data_dir.join("config.db").is_file(),
        "persistent data retained"
    );
    assert_eq!(
        store.get(&gateway_id).unwrap(),
        Some(initial_credentials.clone())
    );

    // Missing encryption key with existing encrypted data must fail closed and
    // never regenerate credentials; restoring the key recovers the same identity.
    assert_eq!(
        store.remove(&gateway_id).unwrap(),
        Some(initial_credentials.clone())
    );
    let missing_key = supervisor
        .start()
        .await
        .expect_err("missing key must fail closed");
    assert_eq!(
        missing_key.code,
        TypedErrorCode::GatewayEncryptionKeyMissing
    );
    assert_eq!(supervisor.status().state, GatewayLifecycleState::Error);
    assert!(store.get(&gateway_id).unwrap().is_none());
    assert!(inspect_json(&docker, &container_name).is_none());
    assert!(!config.paths.config_file.exists());
    store
        .set(&gateway_id, &initial_credentials)
        .expect("restore key");
    supervisor
        .start()
        .await
        .expect("gateway recovers with restored key");
    assert_eq!(
        supervisor.status().gateway_id.as_deref(),
        Some(gateway_id.as_str())
    );
    assert_eq!(
        store.get(&gateway_id).unwrap(),
        Some(initial_credentials.clone())
    );
    supervisor
        .shutdown()
        .await
        .expect("clean shutdown after restore");

    // Occupied loopback port fails without touching the unrelated listener.
    let occupied_listener = TcpListener::bind(("127.0.0.1", 0)).expect("occupied listener");
    let occupied_port = occupied_listener.local_addr().unwrap().port();
    let occupied_supervisor =
        GatewaySupervisor::new_container(config.clone().with_port(occupied_port));
    let occupied_error = occupied_supervisor
        .start()
        .await
        .expect_err("occupied port fails");
    assert_eq!(occupied_error.code, TypedErrorCode::GatewayStartupFailed);
    assert!(occupied_error.message.contains("already in use"));
    assert!(
        occupied_listener.local_addr().is_ok(),
        "unrelated listener remains bound"
    );
    assert!(inspect_json(&docker, &container_name).is_none());
    drop(occupied_listener);

    // A same-name container without the ownership labels must be rejected and
    // left untouched, never stopped, removed, or relabeled.
    let mut conflicting =
        FixtureGuard::create(&docker, container_name.clone(), &manifest.image.reference);
    let conflicting_id = inspect_json(&docker, &container_name)
        .and_then(|value| value["Id"].as_str().map(str::to_owned))
        .expect("conflicting fixture id");
    let ownership_error = supervisor
        .start()
        .await
        .expect_err("unowned name conflict rejected");
    assert_eq!(
        ownership_error.code,
        TypedErrorCode::GatewayOwnershipConflict
    );
    let conflicting_after = inspect_json(&docker, &container_name).expect("fixture preserved");
    assert_eq!(
        conflicting_after["Id"].as_str(),
        Some(conflicting_id.as_str())
    );
    assert_eq!(
        conflicting_after["State"]["Running"],
        serde_json::Value::Bool(false)
    );
    conflicting.remove_and_defuse();

    // After the unrelated container is removed, startup works again.
    supervisor
        .start()
        .await
        .expect("start after conflict removed");
    assert_eq!(
        supervisor.status().gateway_id.as_deref(),
        Some(gateway_id.as_str())
    );
    supervisor.shutdown().await.expect("final clean shutdown");
    assert!(inspect_json(&docker, &container_name).is_none());

    let unrelated_after =
        inspect_json(&docker, &unrelated.name).expect("unrelated fixture preserved");
    assert_eq!(unrelated_after["Id"].as_str(), Some(unrelated_id.as_str()));
    assert_eq!(
        unrelated_after["State"]["Running"],
        serde_json::Value::Bool(false)
    );
    unrelated.remove_and_defuse();

    if let Some(before) = external_before {
        let after =
            inspect_json(&docker, "openagent-bifrost").expect("external container preserved");
        assert_eq!(after["Id"], before["Id"]);
        assert_eq!(after["State"]["Running"], before["State"]["Running"]);
        assert_eq!(after["State"]["Status"], before["State"]["Status"]);
    }
}
