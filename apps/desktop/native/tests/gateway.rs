//! Managed connection-gateway supervision tests.
//!
//! Every fixture runs as a real child process so lifecycle transitions,
//! ownership, readiness probes, and restart limits are exercised end to end.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use openagent_native::contracts::{
    GatewayLifecycleState, GatewayMode, GatewayStatus, HostStatus, SidecarLifecycleState,
    TypedErrorCode,
};
use openagent_native::platform::gateway::{
    GatewayLaunchConfig, GatewaySecret, GatewayStartupPlan, GatewaySupervisor,
};
use openagent_native::platform::host::HostRuntime;
use openagent_native::platform::supervisor::SidecarLaunchConfig;

const ADMIN_USER: &str = "openagent-admin";
const ADMIN_PASSWORD: &str = "test-gateway-password-not-real";
const EXTRA_SECRET: &str = "test-gateway-environment-secret-not-real";

fn find_bun() -> Option<String> {
    let names: &[&str] = if cfg!(windows) {
        &["bun.exe", "bun.cmd"]
    } else {
        &["bun"]
    };
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        for name in names {
            if directory.join(name).is_file() {
                return Some((*name).to_owned());
            }
        }
    }
    None
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime")
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind ephemeral port");
    listener.local_addr().expect("local addr").port()
}

fn wait_for(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    condition()
}

fn port_is_closed(port: u16) -> bool {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_err()
}

fn write_gateway_fixture(directory: &Path) -> PathBuf {
    let entry = directory.join("gateway-fixture.ts");
    let source = r#"import { appendFileSync, existsSync, writeFileSync } from "node:fs"

const mode = process.env.FIXTURE_MODE ?? "normal"
const version = process.env.FIXTURE_VERSION ?? "v2.6.0"
const port = Number(process.env.FIXTURE_PORT ?? "0")
const expectedUser = process.env.FIXTURE_ADMIN_USER ?? ""
const expectedPassword = process.env.FIXTURE_ADMIN_PASSWORD ?? ""
const pidFile = process.env.FIXTURE_PID_FILE
const stateFile = process.env.FIXTURE_STATE_FILE

if (pidFile) {
  appendFileSync(pidFile, `${process.pid}\n`)
}

if (mode === "never_ready") {
  setTimeout(() => process.exit(0), 60_000)
} else {
  const expectedAuth = "Basic " + Buffer.from(`${expectedUser}:${expectedPassword}`).toString("base64")
  let crashScheduled = false
  const scheduleCrash = () => {
    if (crashScheduled || (mode !== "crash_once" && mode !== "crash_always")) {
      return
    }
    crashScheduled = true
    setTimeout(() => {
      if (mode === "crash_once") {
        if (stateFile && !existsSync(stateFile)) {
          writeFileSync(stateFile, "crashed-once")
          process.exit(1)
        }
        return
      }
      process.exit(1)
    }, 200)
  }
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port,
    fetch(request) {
      const path = new URL(request.url).pathname
      if (path === "/health") {
        return Response.json({ status: "ok", components: { db_pings: "ok" } })
      }
      if (path === "/api/version") {
        return Response.json(version)
      }
      if (path === "/v1/models") {
        return Response.json({ error: { message: "virtual key is required" } }, { status: 401 })
      }
      if (path === "/api/providers") {
        if (request.headers.get("authorization") !== expectedAuth) {
          return Response.json({ error: { message: "unauthorized" } }, { status: 401 })
        }
        scheduleCrash()
        return Response.json([])
      }
      return new Response("not found", { status: 404 })
    },
  })

  setTimeout(() => server.stop(true), 60_000)
}
"#;
    std::fs::write(&entry, source).expect("write gateway fixture");
    entry
}

fn write_sidecar_fixture(directory: &Path, state_file: &Path) -> PathBuf {
    let entry = directory.join("sidecar-fixture.ts");
    let state_literal =
        serde_json::to_string(&state_file.to_string_lossy()).expect("state path literal");
    let source = format!(
        r#"import {{ writeFileSync }} from "node:fs"

const token = process.env.OPENAGENT_SIDECAR_TOKEN ?? ""
const statePath = {state_literal}
let gatewayHealthy = false
const managementUrl = process.env.BIFROST_MANAGEMENT_URL
if (managementUrl) {{
  try {{
    const response = await fetch(`${{managementUrl}}/health`)
    const payload = await response.json()
    gatewayHealthy = response.ok && payload.status === "ok"
  }} catch {{
    gatewayHealthy = false
  }}
}}

const server = Bun.serve({{
  hostname: "127.0.0.1",
  port: 0,
  fetch(request) {{
    const url = new URL(request.url)
    if (url.pathname !== "/health") {{
      return new Response("not found", {{ status: 404 }})
    }}
    if (request.headers.get("authorization") !== `Bearer ${{token}}`) {{
      return new Response("unauthorized", {{ status: 401 }})
    }}
    return Response.json({{ status: "ok", port: server.port, uptimeMs: 1 }})
  }},
}})

writeFileSync(statePath, JSON.stringify({{
  managementUrl: process.env.BIFROST_MANAGEMENT_URL ?? null,
  managementUsername: process.env.BIFROST_MANAGEMENT_USERNAME ?? null,
  managementPassword: process.env.BIFROST_MANAGEMENT_PASSWORD ?? null,
  inferenceBaseUrl: process.env.BIFROST_BASE_URL ?? null,
  globalVirtualKeyPresent: process.env.BIFROST_VIRTUAL_KEY !== undefined,
  gatewayHealthy,
}}))
process.stdout.write(JSON.stringify({{ type: "ready", host: "127.0.0.1", port: server.port }}) + "\n")
setTimeout(() => process.exit(0), 60_000)
"#
    );
    std::fs::write(&entry, source).expect("write sidecar fixture");
    entry
}

struct FixtureSpec<'a> {
    mode: &'a str,
    version: &'a str,
    expected_password: &'a str,
    pid_file: Option<&'a Path>,
    state_file: Option<&'a Path>,
    max_restarts: u32,
    startup_timeout: Duration,
    base_backoff: Duration,
}

impl Default for FixtureSpec<'_> {
    fn default() -> Self {
        Self {
            mode: "normal",
            version: "v2.6.0",
            expected_password: ADMIN_PASSWORD,
            pid_file: None,
            state_file: None,
            max_restarts: 3,
            startup_timeout: Duration::from_secs(5),
            base_backoff: Duration::from_millis(30),
        }
    }
}

fn gateway_config(
    directory: &Path,
    bun: &str,
    port: u16,
    spec: &FixtureSpec<'_>,
) -> GatewayLaunchConfig {
    let entry = write_gateway_fixture(directory);
    let mut env = vec![
        (
            "FIXTURE_PORT".to_owned(),
            GatewaySecret::new(port.to_string()),
        ),
        (
            "FIXTURE_ADMIN_USER".to_owned(),
            GatewaySecret::new(ADMIN_USER),
        ),
        (
            "FIXTURE_ADMIN_PASSWORD".to_owned(),
            GatewaySecret::new(spec.expected_password),
        ),
        (
            "FIXTURE_VERSION".to_owned(),
            GatewaySecret::new(spec.version),
        ),
        ("FIXTURE_MODE".to_owned(), GatewaySecret::new(spec.mode)),
        (
            "FIXTURE_EXTRA_SECRET".to_owned(),
            GatewaySecret::new(EXTRA_SECRET),
        ),
    ];
    if let Some(pid_file) = spec.pid_file {
        env.push((
            "FIXTURE_PID_FILE".to_owned(),
            GatewaySecret::new(pid_file.to_string_lossy().into_owned()),
        ));
    }
    if let Some(state_file) = spec.state_file {
        env.push((
            "FIXTURE_STATE_FILE".to_owned(),
            GatewaySecret::new(state_file.to_string_lossy().into_owned()),
        ));
    }

    GatewayLaunchConfig {
        program: bun.to_owned(),
        args: vec!["run".to_owned(), entry.to_string_lossy().into_owned()],
        working_dir: Some(directory.to_path_buf()),
        env,
        port,
        expected_version: "v2.6.0".to_owned(),
        management_username: GatewaySecret::new(ADMIN_USER),
        management_password: GatewaySecret::new(ADMIN_PASSWORD),
        startup_timeout: spec.startup_timeout,
        health_timeout: Duration::from_millis(500),
        max_restarts: spec.max_restarts,
        base_backoff: spec.base_backoff,
    }
}

fn sidecar_config(bun: &str, entry: &Path, working_dir: &Path) -> SidecarLaunchConfig {
    SidecarLaunchConfig {
        program: bun.to_owned(),
        args: vec!["run".to_owned(), entry.to_string_lossy().into_owned()],
        working_dir: Some(working_dir.to_path_buf()),
        startup_timeout: Duration::from_secs(20),
        health_timeout: Duration::from_secs(5),
        max_restarts: 3,
        base_backoff: Duration::from_millis(50),
    }
}

#[test]
fn supervisor_starts_managed_gateway_and_validates_readiness() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };
    let directory = tempfile::tempdir().expect("temp dir");
    let port = free_port();
    let config = gateway_config(directory.path(), &bun, port, &FixtureSpec::default());

    let config_debug = format!("{config:?}");
    assert!(!config_debug.contains(ADMIN_PASSWORD));
    assert!(!config_debug.contains(EXTRA_SECRET));

    let runtime = runtime();
    let supervisor = GatewaySupervisor::new(config);
    runtime
        .block_on(supervisor.start())
        .expect("gateway becomes ready");

    let status = supervisor.status();
    assert_eq!(status.mode, GatewayMode::Managed);
    assert_eq!(status.state, GatewayLifecycleState::Running);
    assert_eq!(status.port, Some(port));
    assert_eq!(status.version.as_deref(), Some("v2.6.0"));
    assert!(status.inference_ready);
    assert_eq!(status.restart_count, 0);
    assert_eq!(status.last_error, None);

    let status_text = format!(
        "{status:?} {}",
        serde_json::to_string(&status).expect("json")
    );
    assert!(!status_text.contains(ADMIN_PASSWORD));
    assert!(!status_text.contains(EXTRA_SECRET));

    runtime.block_on(supervisor.shutdown()).expect("clean stop");
    assert_eq!(supervisor.status().state, GatewayLifecycleState::Stopped);
    assert_eq!(supervisor.status().port, None);
    assert!(!supervisor.status().inference_ready);
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(port)));
}

#[test]
fn supervisor_rejects_wrong_version_and_bad_management_credentials() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };
    let directory = tempfile::tempdir().expect("temp dir");
    let runtime = runtime();

    let wrong_version_port = free_port();
    let wrong_version = gateway_config(
        directory.path(),
        &bun,
        wrong_version_port,
        &FixtureSpec {
            version: "v9.9.9",
            ..Default::default()
        },
    );
    let version_supervisor = GatewaySupervisor::new(wrong_version);
    let version_error = runtime
        .block_on(version_supervisor.start())
        .expect_err("wrong version is rejected");
    assert_eq!(version_error.code, TypedErrorCode::GatewayVersionMismatch);
    assert_eq!(
        version_supervisor.status().state,
        GatewayLifecycleState::Error
    );
    assert!(
        version_supervisor
            .status()
            .last_error
            .as_deref()
            .is_some_and(|message| message.contains("GatewayVersionMismatch"))
    );
    runtime
        .block_on(version_supervisor.shutdown())
        .expect("clean stop");
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(
        wrong_version_port
    )));

    let wrong_auth_port = free_port();
    let wrong_auth = gateway_config(
        directory.path(),
        &bun,
        wrong_auth_port,
        &FixtureSpec {
            expected_password: "different-test-password-not-real",
            ..Default::default()
        },
    );
    let auth_supervisor = GatewaySupervisor::new(wrong_auth);
    let auth_error = runtime
        .block_on(auth_supervisor.start())
        .expect_err("bad management auth is rejected");
    assert_eq!(auth_error.code, TypedErrorCode::GatewayAuthFailed);
    let auth_status = auth_supervisor.status();
    assert_eq!(auth_status.state, GatewayLifecycleState::Error);
    let rendered = format!(
        "{} {} {:?}",
        auth_error,
        auth_status.last_error.as_deref().unwrap_or(""),
        auth_status
    );
    assert!(!rendered.contains(ADMIN_PASSWORD));
    assert!(!rendered.contains(EXTRA_SECRET));
    runtime
        .block_on(auth_supervisor.shutdown())
        .expect("clean stop");
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(
        wrong_auth_port
    )));
}

#[test]
fn supervisor_rejects_occupied_port_without_touching_unrelated_listener() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };
    let directory = tempfile::tempdir().expect("temp dir");
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("occupy port");
    let port = listener.local_addr().expect("local addr").port();
    let pid_file = directory.path().join("gateway.pid");
    let config = gateway_config(
        directory.path(),
        &bun,
        port,
        &FixtureSpec {
            pid_file: Some(&pid_file),
            ..Default::default()
        },
    );

    let runtime = runtime();
    let supervisor = GatewaySupervisor::new(config);
    let error = runtime
        .block_on(supervisor.start())
        .expect_err("occupied port is rejected");
    assert_eq!(error.code, TypedErrorCode::GatewayStartupFailed);
    assert!(
        error.message.contains("already in use"),
        "message: {}",
        error.message
    );
    assert!(
        !pid_file.exists(),
        "no gateway child is spawned on a busy port"
    );
    assert!(
        TcpStream::connect(("127.0.0.1", port)).is_ok(),
        "the unrelated listener stays untouched"
    );

    runtime.block_on(supervisor.shutdown()).expect("clean stop");
}

#[test]
fn supervisor_times_out_when_gateway_never_becomes_ready() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };
    let directory = tempfile::tempdir().expect("temp dir");
    let port = free_port();
    let config = gateway_config(
        directory.path(),
        &bun,
        port,
        &FixtureSpec {
            mode: "never_ready",
            startup_timeout: Duration::from_millis(700),
            ..Default::default()
        },
    );

    let runtime = runtime();
    let supervisor = GatewaySupervisor::new(config);
    let error = runtime
        .block_on(supervisor.start())
        .expect_err("never-ready gateway times out");
    assert_eq!(error.code, TypedErrorCode::GatewayStartupFailed);
    assert_eq!(supervisor.status().state, GatewayLifecycleState::Error);
    runtime.block_on(supervisor.shutdown()).expect("clean stop");
}

#[test]
fn supervisor_recovers_from_a_single_crash() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };
    let directory = tempfile::tempdir().expect("temp dir");
    let port = free_port();
    let state_file = directory.path().join("crash-once.state");
    let config = gateway_config(
        directory.path(),
        &bun,
        port,
        &FixtureSpec {
            mode: "crash_once",
            state_file: Some(&state_file),
            ..Default::default()
        },
    );

    let runtime = runtime();
    let supervisor = GatewaySupervisor::new(config);
    runtime
        .block_on(supervisor.start())
        .expect("first gateway starts");

    let recovered = wait_for(Duration::from_secs(15), || {
        let status = supervisor.status();
        status.state == GatewayLifecycleState::Running && status.restart_count >= 1
    });
    assert!(recovered, "supervisor restarts the crashed gateway");

    let status = supervisor.status();
    assert_eq!(status.version.as_deref(), Some("v2.6.0"));
    assert_eq!(status.last_error, None);
    runtime.block_on(supervisor.shutdown()).expect("clean stop");
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(port)));
}

#[test]
fn supervisor_stops_after_the_restart_budget() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };
    let directory = tempfile::tempdir().expect("temp dir");
    let port = free_port();
    let config = gateway_config(
        directory.path(),
        &bun,
        port,
        &FixtureSpec {
            mode: "crash_always",
            max_restarts: 2,
            base_backoff: Duration::from_millis(20),
            ..Default::default()
        },
    );

    let runtime = runtime();
    let supervisor = GatewaySupervisor::new(config);
    let _ = runtime.block_on(supervisor.start());

    let exhausted = wait_for(Duration::from_secs(15), || {
        let status = supervisor.status();
        status.state == GatewayLifecycleState::Error
            && status
                .last_error
                .as_deref()
                .is_some_and(|message| message.contains("MaxRestartsExceeded"))
    });
    assert!(exhausted, "supervisor gives up after its restart budget");
    let status = supervisor.status();
    assert_eq!(status.restart_count, 2);
    assert_eq!(status.port, None);

    runtime.block_on(supervisor.shutdown()).expect("clean stop");
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(port)));
}

#[test]
fn supervisor_manual_restart_replaces_the_owned_child() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };
    let directory = tempfile::tempdir().expect("temp dir");
    let port = free_port();
    let pid_file = directory.path().join("gateway.pid");
    let config = gateway_config(
        directory.path(),
        &bun,
        port,
        &FixtureSpec {
            pid_file: Some(&pid_file),
            ..Default::default()
        },
    );

    let runtime = runtime();
    let supervisor = GatewaySupervisor::new(config);
    runtime
        .block_on(supervisor.start())
        .expect("gateway starts");
    runtime
        .block_on(supervisor.restart())
        .expect("manual restart succeeds");
    assert_eq!(supervisor.status().state, GatewayLifecycleState::Running);

    let pids: Vec<String> = std::fs::read_to_string(&pid_file)
        .expect("pid file")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(pids.len(), 2, "two gateway processes were launched");
    assert_ne!(pids[0], pids[1], "restart spawned a new process");

    runtime.block_on(supervisor.shutdown()).expect("clean stop");
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(port)));
}

#[test]
fn gateway_startup_plan_detects_external_and_partial_configuration() {
    let complete = |name: &str| match name {
        "BIFROST_MANAGEMENT_URL" => Some("http://127.0.0.1:8080".to_owned()),
        "BIFROST_MANAGEMENT_USERNAME" => Some("admin".to_owned()),
        "BIFROST_MANAGEMENT_PASSWORD" => Some("test-only-password".to_owned()),
        _ => None,
    };
    assert!(matches!(
        GatewayStartupPlan::resolve_from_env(&complete),
        GatewayStartupPlan::External
    ));

    let none = |_: &str| None;
    assert!(matches!(
        GatewayStartupPlan::resolve_from_env(&none),
        GatewayStartupPlan::Disabled
    ));

    let partial = |name: &str| match name {
        "BIFROST_MANAGEMENT_URL" => Some("http://127.0.0.1:8080".to_owned()),
        _ => None,
    };
    match GatewayStartupPlan::resolve_from_env(&partial) {
        GatewayStartupPlan::Unavailable(error) => {
            assert_eq!(error.code, TypedErrorCode::GatewayNotConfigured);
            assert!(error.message.contains("BIFROST_MANAGEMENT_URL"));
        }
        _ => panic!("partial management environment must fail closed"),
    }

    assert_eq!(HostStatus::default().gateway, GatewayStatus::default());
}

#[test]
fn host_runtime_starts_managed_gateway_before_sidecar_and_passes_loopback_env() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };
    let directory = tempfile::tempdir().expect("temp dir");
    let gateway_port = free_port();
    let state_file = directory.path().join("sidecar-env.json");
    let sidecar_entry = write_sidecar_fixture(directory.path(), &state_file);
    let gateway = gateway_config(
        directory.path(),
        &bun,
        gateway_port,
        &FixtureSpec::default(),
    );
    let sidecar = sidecar_config(&bun, &sidecar_entry, directory.path());
    // A repository/directory .env must never override trusted managed gateway
    // configuration or reintroduce the retired global virtual key.
    std::fs::write(
        directory.path().join(".env"),
        "BIFROST_VIRTUAL_KEY=retired-global-key\nBIFROST_MANAGEMENT_URL=http://127.0.0.1:1\nBIFROST_BASE_URL=http://169.254.169.254/v1\n",
    )
    .expect("write managed .env fixture");

    let host = HostRuntime::launch_with_gateway(sidecar, Some(gateway))
        .expect("host runtime launches with managed gateway");
    let became_ready = wait_for(Duration::from_secs(20), || {
        let status = host.status();
        status.sidecar.state == SidecarLifecycleState::Running
            && status.gateway.state == GatewayLifecycleState::Running
            && status.vault.port.is_some()
    });
    assert!(became_ready, "gateway and sidecar both reach ready");

    let status = host.status();
    assert_eq!(status.gateway.port, Some(gateway_port));
    assert!(status.gateway.inference_ready);
    let status_text = format!(
        "{status:?} {}",
        serde_json::to_string(&status).expect("host status json")
    );
    assert!(!status_text.contains(ADMIN_PASSWORD));
    assert!(!status_text.contains(EXTRA_SECRET));

    let recorded = std::fs::read_to_string(&state_file).expect("sidecar state file");
    let parsed: serde_json::Value = serde_json::from_str(&recorded).expect("state json");
    assert_eq!(
        parsed
            .get("managementUrl")
            .and_then(serde_json::Value::as_str),
        Some(format!("http://127.0.0.1:{gateway_port}").as_str())
    );
    assert_eq!(
        parsed
            .get("managementUsername")
            .and_then(serde_json::Value::as_str),
        Some(ADMIN_USER)
    );
    assert_eq!(
        parsed
            .get("managementPassword")
            .and_then(serde_json::Value::as_str),
        Some(ADMIN_PASSWORD)
    );
    assert_eq!(
        parsed
            .get("inferenceBaseUrl")
            .and_then(serde_json::Value::as_str),
        Some(format!("http://127.0.0.1:{gateway_port}/v1").as_str())
    );
    assert_eq!(
        parsed
            .get("gatewayHealthy")
            .and_then(serde_json::Value::as_bool),
        Some(true),
        "sidecar starts only after the managed gateway is ready"
    );
    assert_eq!(
        parsed
            .get("globalVirtualKeyPresent")
            .and_then(serde_json::Value::as_bool),
        Some(false),
        "managed mode must not reintroduce a retired global virtual key from .env"
    );

    let sidecar_port = status.sidecar.port.expect("sidecar port");
    let vault_port = status.vault.port.expect("vault port");
    host.shutdown_blocking();
    assert_eq!(host.status().gateway.state, GatewayLifecycleState::Stopped);
    assert!(!host.status().gateway.inference_ready);
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(
        sidecar_port
    )));
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(
        gateway_port
    )));
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(
        vault_port
    )));
}

#[test]
fn host_runtime_degrades_when_managed_gateway_is_unavailable() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };
    let directory = tempfile::tempdir().expect("temp dir");
    let state_file = directory.path().join("sidecar-env.json");
    let sidecar_entry = write_sidecar_fixture(directory.path(), &state_file);
    let gateway = GatewayLaunchConfig {
        program: "openagent-nonexistent-gateway-binary".to_owned(),
        args: Vec::new(),
        working_dir: Some(directory.path().to_path_buf()),
        env: Vec::new(),
        port: free_port(),
        expected_version: "v2.6.0".to_owned(),
        management_username: GatewaySecret::new(ADMIN_USER),
        management_password: GatewaySecret::new(ADMIN_PASSWORD),
        startup_timeout: Duration::from_secs(2),
        health_timeout: Duration::from_millis(300),
        max_restarts: 0,
        base_backoff: Duration::from_millis(20),
    };
    let sidecar = sidecar_config(&bun, &sidecar_entry, directory.path());
    std::fs::write(
        directory.path().join(".env"),
        "BIFROST_VIRTUAL_KEY=retired-global-key
BIFROST_MANAGEMENT_URL=http://127.0.0.1:1
BIFROST_MANAGEMENT_USERNAME=dev
BIFROST_MANAGEMENT_PASSWORD=dev
BIFROST_BASE_URL=http://127.0.0.1:1/v1
",
    )
    .expect("write card .env fixture");

    let host = HostRuntime::launch_with_gateway(sidecar, Some(gateway))
        .expect("host runtime still launches on gateway failure");
    let sidecar_running = wait_for(Duration::from_secs(20), || {
        let status = host.status();
        status.sidecar.state == SidecarLifecycleState::Running
            && status.gateway.state == GatewayLifecycleState::Error
    });
    assert!(
        sidecar_running,
        "sidecar runs even though the managed gateway failed"
    );

    let status = host.status();
    assert_eq!(status.gateway.state, GatewayLifecycleState::Error);
    assert!(!status.gateway.inference_ready);
    assert!(
        status
            .gateway
            .last_error
            .as_deref()
            .is_some_and(|message| message.contains("GatewayStartupFailed"))
    );
    assert!(host.current_connection().is_ok());
    let recorded = std::fs::read_to_string(&state_file).expect("sidecar state file");
    let parsed: serde_json::Value = serde_json::from_str(&recorded).expect("state json");
    assert!(
        parsed
            .get("managementUrl")
            .and_then(serde_json::Value::as_str)
            .is_none()
    );
    assert_eq!(
        parsed
            .get("globalVirtualKeyPresent")
            .and_then(serde_json::Value::as_bool),
        Some(false)
    );

    let rendered = format!(
        "{status:?} {}",
        serde_json::to_string(&status).expect("status json")
    );
    assert!(!rendered.contains(ADMIN_PASSWORD));
    assert!(!rendered.contains(EXTRA_SECRET));

    let sidecar_port = status.sidecar.port.expect("sidecar port");
    let gateway_port = status.gateway.port.unwrap_or_default();
    host.shutdown_blocking();
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(
        sidecar_port
    )));
    if gateway_port != 0 {
        assert!(wait_for(Duration::from_secs(5), || port_is_closed(
            gateway_port
        )));
    }
}

#[test]
fn managed_mode_defaults_on_and_ignores_inherited_external_credentials() {
    use openagent_native::platform::gateway::state::InMemoryGatewaySecretStore;
    use std::sync::Arc;

    let temp = tempfile::tempdir().expect("temp");
    let manifest = temp
        .path()
        .join("apps")
        .join("desktop")
        .join("native")
        .join("gateway-artifact.json");
    std::fs::create_dir_all(manifest.parent().unwrap()).expect("manifest dir");
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("gateway-artifact.json"),
        &manifest,
    )
    .expect("copy manifest");
    let exe = temp
        .path()
        .join("apps")
        .join("desktop")
        .join("native")
        .join("target")
        .join("debug")
        .join("openagent-native.exe");
    std::fs::create_dir_all(exe.parent().unwrap()).expect("exe dir");
    let docker = temp.path().join("docker.exe");
    std::fs::write(&docker, b"fixture").expect("docker fixture");
    let data_root = temp.path().join("data-root");
    let docker_text = docker.to_string_lossy().into_owned();
    let data_root_text = data_root.to_string_lossy().into_owned();
    let inherited = |name: &str| match name {
        "OPENAGENT_DATA_DIR" => Some(data_root_text.clone()),
        "OPENAGENT_DOCKER_PATH" => Some(docker_text.clone()),
        "BIFROST_MANAGEMENT_URL" => Some("http://localhost:8080".to_owned()),
        "BIFROST_MANAGEMENT_USERNAME" => Some("dev-user".to_owned()),
        "BIFROST_MANAGEMENT_PASSWORD" => Some("dev-password".to_owned()),
        "BIFROST_BASE_URL" => Some("http://localhost:8080/v1".to_owned()),
        "BIFROST_VIRTUAL_KEY" => Some("retired-global-key".to_owned()),
        _ => None,
    };
    let plan = GatewayStartupPlan::resolve_for(
        &exe,
        &inherited,
        &[],
        Arc::new(InMemoryGatewaySecretStore::new()),
    );
    match plan {
        GatewayStartupPlan::ManagedContainer(config) => {
            assert_eq!(config.artifact.version, "v2.6.0");
            assert!(config.paths.data_dir.starts_with(data_root));
        }
        other => panic!("managed mode must win over inherited env: {other:?}"),
    }

    let external_env = |name: &str| match name {
        "OPENAGENT_GATEWAY_MODE" => Some("external".to_owned()),
        other => inherited(other),
    };
    assert!(matches!(
        GatewayStartupPlan::resolve_for(
            &exe,
            &external_env,
            &[],
            Arc::new(InMemoryGatewaySecretStore::new()),
        ),
        GatewayStartupPlan::External
    ));

    let partial_external = |name: &str| match name {
        "OPENAGENT_GATEWAY_MODE" => Some("external".to_owned()),
        "OPENAGENT_DATA_DIR" => Some(data_root_text.clone()),
        "OPENAGENT_DOCKER_PATH" => Some(docker_text.clone()),
        "BIFROST_MANAGEMENT_URL" => Some("http://localhost:8080".to_owned()),
        _ => None,
    };
    match GatewayStartupPlan::resolve_for(
        &exe,
        &partial_external,
        &[],
        Arc::new(InMemoryGatewaySecretStore::new()),
    ) {
        GatewayStartupPlan::Unavailable(error) => {
            assert_eq!(error.code, TypedErrorCode::GatewayNotConfigured);
        }
        other => panic!("partial external config must fail closed: {other:?}"),
    }
}
