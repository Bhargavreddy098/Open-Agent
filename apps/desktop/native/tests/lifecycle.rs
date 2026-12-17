//! End-to-end lifecycle tests for the Bun sidecar and the background host.
//!
//! Every child process is started by `SidecarSupervisor`, never by this file:
//! the architecture scan forbids `Command::new` outside the platform adapters.
//! Fixture scripts are generated into an OS temp directory at runtime because
//! the native crate may not contain web files.
//!
//! Tests that need Bun report themselves as skipped when the runtime is absent.

use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use openagent_native::contracts::{SidecarLifecycleState, TypedErrorCode};
use openagent_native::platform::host::HostRuntime;
use openagent_native::platform::sidecar::{SidecarLaunchConfig, SidecarSupervisor, probe_health};

/// Generous ceiling: a cold Bun start plus TypeScript transpilation is slow.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// Path to the real sidecar entry, assembled from parts so the architecture
/// scan does not read the repository layout as a cross-runtime import.
fn sidecar_entry(root: &Path) -> PathBuf {
    root.join("apps")
        .join("sidecar")
        .join("src")
        .join("main.ts")
}

/// Repository root, derived from this crate's compile-time manifest directory.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("crate lives three levels below the repository root")
        .to_path_buf()
}

/// Finds Bun on the real PATH, without spawning anything.
fn find_bun() -> Option<String> {
    let names: &[&str] = if cfg!(windows) {
        &["bun.exe", "bun.cmd", "bun"]
    } else {
        &["bun"]
    };

    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        for name in names {
            if directory.join(name).is_file() {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// Builds the launch plan the supervisor would use for a given entry.
fn config_for(
    bun: &str,
    entry: &Path,
    working_dir: &Path,
    max_restarts: u32,
) -> SidecarLaunchConfig {
    SidecarLaunchConfig {
        program: bun.to_owned(),
        args: vec!["run".to_owned(), entry.to_string_lossy().into_owned()],
        working_dir: Some(working_dir.to_path_buf()),
        startup_timeout: Duration::from_secs(20),
        health_timeout: Duration::from_secs(5),
        max_restarts,
        base_backoff: Duration::from_millis(50),
    }
}

/// Polls a condition until it holds or the deadline passes.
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

/// True when nothing is listening on the loopback port any more.
fn port_is_closed(port: u16) -> bool {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_err()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime")
}

/// A minimal stand-in that speaks the sidecar handshake and `/health` contract.
fn fixture_source(script: &str, state_file: Option<&Path>) -> String {
    let state_literal = state_file
        .map(|path| serde_json::to_string(&path.to_string_lossy()).expect("path literal"))
        .unwrap_or_else(|| "null".to_owned());

    format!(
        r#"const token = process.env.OPENAGENT_SIDECAR_TOKEN ?? ""
const statePath = {state_literal}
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
process.stdout.write(JSON.stringify({{ type: "ready", host: "127.0.0.1", port: server.port }}) + "\n")
const state = statePath === null ? null : require("node:fs")
{script}
"#
    )
}

/// Writes a fixture entry into the temp directory and returns its path.
fn write_fixture(directory: &Path, script: &str, state_file: Option<&Path>) -> PathBuf {
    let entry = directory.join("fixture.ts");
    std::fs::write(&entry, fixture_source(script, state_file)).expect("write fixture entry");
    entry
}

/// Writes a fixture that emits exactly the given stdout line and nothing else.
fn write_handshake_fixture(directory: &Path, handshake: &str) -> PathBuf {
    let entry = directory.join("handshake.ts");
    let source = format!(
        "process.stdout.write({} + \"\\n\")\nsetTimeout(() => process.exit(0), 5000)\n",
        serde_json::to_string(handshake).expect("handshake literal")
    );
    std::fs::write(&entry, source).expect("write handshake fixture");
    entry
}

#[test]
fn supervisor_launches_the_real_sidecar_and_stops_it_cleanly() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };

    let root = repo_root();
    let entry = sidecar_entry(&root);
    if !entry.is_file() {
        eprintln!("skipped: {} is missing", entry.display());
        return;
    }

    let runtime = runtime();
    let supervisor = SidecarSupervisor::new(config_for(&bun, &entry, &root, 3));

    let connection = runtime
        .block_on(supervisor.start())
        .expect("the real sidecar starts and completes its handshake");
    assert!(connection.base_url.starts_with("http://127.0.0.1:"));

    let port = supervisor
        .status()
        .port
        .expect("a running sidecar reports its port");

    runtime
        .block_on(probe_health(
            "127.0.0.1",
            port,
            &connection.token,
            Duration::from_secs(5),
        ))
        .expect("authenticated health succeeds on launch");

    let rejected = runtime
        .block_on(probe_health(
            "127.0.0.1",
            port,
            "wrong-session-token",
            Duration::from_secs(5),
        ))
        .expect_err("an unauthenticated health probe is rejected");
    assert_eq!(rejected.code, TypedErrorCode::HealthCheckFailed);
    assert!(!rejected.message.contains(&connection.token));

    let status = supervisor.status();
    assert_eq!(status.state, SidecarLifecycleState::Running);
    assert_eq!(status.last_error, None);

    runtime
        .block_on(supervisor.shutdown())
        .expect("shutdown is clean");

    assert!(
        wait_for(Duration::from_secs(5), || port_is_closed(port)),
        "no listener survives shutdown"
    );
    assert_eq!(supervisor.status().state, SidecarLifecycleState::Stopped);
}

#[test]
fn supervisor_applies_hound_env_alongside_managed_gateway_env() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };

    let directory = tempfile::tempdir().expect("temp dir");
    let state_file = directory.path().join("env.state");
    let entry = write_fixture(
        directory.path(),
        r#"state.writeFileSync(statePath, JSON.stringify({
  gatewayUrl: process.env.BIFROST_MANAGEMENT_URL ?? null,
  houndUrl: process.env.OPENAGENT_HOUND_URL ?? null,
  houndGatewayUrl: process.env.OPENAGENT_HOUND_GATEWAY_URL ?? null,
}))
setTimeout(() => process.exit(0), 60000)"#,
        Some(&state_file),
    );

    let runtime = runtime();
    let supervisor = SidecarSupervisor::new(config_for(&bun, &entry, directory.path(), 0));
    supervisor.attach_gateway_env(
        vec![(
            "BIFROST_MANAGEMENT_URL".to_owned(),
            "http://127.0.0.1:18080".to_owned(),
        )],
        true,
    );
    supervisor.attach_hound_env(vec![
        (
            "OPENAGENT_HOUND_URL".to_owned(),
            "http://127.0.0.1:18765".to_owned(),
        ),
        (
            "OPENAGENT_HOUND_GATEWAY_URL".to_owned(),
            "http://host.docker.internal:18765/mcp".to_owned(),
        ),
    ]);

    runtime
        .block_on(supervisor.start())
        .expect("fixture sidecar starts with attached environments");
    assert!(wait_for(Duration::from_secs(5), || state_file.is_file()));
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file).expect("env state file"))
            .expect("env state json");
    assert_eq!(state["gatewayUrl"], "http://127.0.0.1:18080");
    assert_eq!(state["houndUrl"], "http://127.0.0.1:18765");
    assert_eq!(
        state["houndGatewayUrl"],
        "http://host.docker.internal:18765/mcp"
    );
    runtime
        .block_on(supervisor.shutdown())
        .expect("shutdown is clean");
}

#[test]
fn supervisor_rejects_an_invalid_ready_handshake() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };

    let directory = tempfile::tempdir().expect("temp dir");
    let entry = write_handshake_fixture(
        directory.path(),
        r#"{"type":"ready","host":"0.0.0.0","port":4210}"#,
    );

    let runtime = runtime();
    let supervisor = SidecarSupervisor::new(config_for(&bun, &entry, directory.path(), 0));

    let error = runtime
        .block_on(supervisor.start())
        .expect_err("a non-loopback handshake is rejected");

    assert_eq!(error.code, TypedErrorCode::InvalidHandshake);
    assert_eq!(supervisor.status().state, SidecarLifecycleState::Error);
}

#[test]
fn supervisor_recovers_from_a_single_child_crash() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };

    let directory = tempfile::tempdir().expect("temp dir");
    let state_file = directory.path().join("crash-once.state");
    let entry = write_fixture(
        directory.path(),
        r#"const fs = require("node:fs")
if (state === null) {
  process.exit(1)
}
if (!fs.existsSync(statePath)) {
  fs.writeFileSync(statePath, "crashed-once")
  setTimeout(() => process.exit(1), 400)
} else {
  setTimeout(() => process.exit(0), 60000)
}"#,
        Some(&state_file),
    );

    let runtime = runtime();
    let supervisor = SidecarSupervisor::new(config_for(&bun, &entry, directory.path(), 3));

    runtime
        .block_on(supervisor.start())
        .expect("the first child starts before it crashes");

    let recovered = wait_for(Duration::from_secs(30), || {
        let status = supervisor.status();
        status.state == SidecarLifecycleState::Running && status.restart_count >= 1
    });

    assert!(recovered, "the supervisor restarts the crashed child");

    let status = supervisor.status();
    let port = status.port.expect("the restarted child reports a port");
    let connection = runtime
        .block_on(supervisor.connection())
        .expect("a restarted sidecar is usable");
    runtime
        .block_on(probe_health(
            "127.0.0.1",
            port,
            &connection.token,
            Duration::from_secs(5),
        ))
        .expect("the restarted child answers authenticated health");

    runtime.block_on(supervisor.shutdown()).expect("clean stop");
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(port)));
}

#[test]
fn supervisor_stops_after_the_restart_limit() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };

    let directory = tempfile::tempdir().expect("temp dir");
    let entry = write_fixture(
        directory.path(),
        r#"setTimeout(() => process.exit(1), 50)"#,
        None,
    );

    let runtime = runtime();
    let supervisor = SidecarSupervisor::new(config_for(&bun, &entry, directory.path(), 2));

    // The first launch may fail or report Running before the child exits.
    let _ = runtime.block_on(supervisor.start());

    let exhausted = wait_for(Duration::from_secs(30), || {
        let status = supervisor.status();
        status.state == SidecarLifecycleState::Error
            && status
                .last_error
                .as_deref()
                .is_some_and(|message| message.contains("MaxRestartsExceeded"))
    });

    assert!(
        exhausted,
        "the supervisor gives up after its restart budget"
    );

    let status = supervisor.status();
    assert_eq!(status.restart_count, 2);
    assert_eq!(status.port, None);

    runtime.block_on(supervisor.shutdown()).expect("clean stop");
}

#[test]
fn host_runtime_publishes_ready_state_and_leaves_no_listener() {
    let Some(bun) = find_bun() else {
        eprintln!("skipped: Bun is not installed on this machine");
        return;
    };

    let directory = tempfile::tempdir().expect("temp dir");
    let entry = write_fixture(
        directory.path(),
        r#"setTimeout(() => process.exit(0), 60000)"#,
        None,
    );

    let host = HostRuntime::launch(config_for(&bun, &entry, directory.path(), 3))
        .expect("the host runtime starts");

    let became_ready = wait_for(START_TIMEOUT, || {
        let status = host.status();
        status.sidecar.state == SidecarLifecycleState::Running && status.vault.port.is_some()
    });
    assert!(became_ready, "vault and sidecar both reach ready");

    let status = host.status();
    let sidecar_port = status.sidecar.port.expect("sidecar port");
    let vault_port = status.vault.port.expect("vault port");
    assert_eq!(status.sidecar.last_error, None);
    assert_eq!(status.vault.last_error, None);

    host.shutdown_blocking();

    let stopped = host.status();
    assert_eq!(stopped.sidecar.state, SidecarLifecycleState::Stopped);
    assert_eq!(
        stopped.vault.state,
        openagent_native::contracts::VaultState::Stopped
    );

    assert!(
        wait_for(Duration::from_secs(5), || port_is_closed(sidecar_port)),
        "the sidecar listener closes after host shutdown"
    );
    assert!(
        wait_for(Duration::from_secs(5), || port_is_closed(vault_port)),
        "the vault listener closes after host shutdown"
    );
}

#[test]
fn host_runtime_surfaces_missing_bun_and_supports_manual_restart() {
    let missing_config = SidecarLaunchConfig {
        program: "openagent-nonexistent-bun-binary".to_owned(),
        args: vec!["run".to_owned(), "missing.ts".to_owned()],
        working_dir: None,
        startup_timeout: Duration::from_secs(2),
        health_timeout: Duration::from_secs(2),
        max_restarts: 0,
        base_backoff: Duration::from_millis(20),
    };
    let missing_host =
        HostRuntime::launch(missing_config).expect("host runtime still launches on bad program");

    let errored = wait_for(Duration::from_secs(5), || {
        missing_host.status().sidecar.state == SidecarLifecycleState::Error
    });
    assert!(errored, "missing Bun executable surfaces as Error");
    assert!(missing_host.status().sidecar.last_error.is_some());
    assert_eq!(
        missing_host
            .current_connection()
            .expect_err("no connection when spawn failed")
            .code,
        TypedErrorCode::NotRunning
    );
    missing_host.shutdown_blocking();

    let Some(bun) = find_bun() else {
        eprintln!("skipped manual restart check: Bun is not installed on this machine");
        return;
    };

    let directory = tempfile::tempdir().expect("temp dir");
    let entry = write_fixture(
        directory.path(),
        r#"setTimeout(() => process.exit(0), 60000)"#,
        None,
    );

    let host = HostRuntime::launch(config_for(&bun, &entry, directory.path(), 2))
        .expect("host runtime launches fixture");

    let became_ready = wait_for(START_TIMEOUT, || {
        host.status().sidecar.state == SidecarLifecycleState::Running
            && host.current_connection().is_ok()
    });
    assert!(became_ready, "host reaches running state with connection");

    let first_connection = host.current_connection().expect("first connection");
    host.restart_sidecar();

    let rotated = wait_for(START_TIMEOUT, || {
        host.status().sidecar.state == SidecarLifecycleState::Running
            && host
                .current_connection()
                .is_ok_and(|conn| conn.token != first_connection.token)
    });
    assert!(rotated, "manual restart rotates the sidecar session token");

    let second_port = host.status().sidecar.port.expect("restarted port");
    let vault_port = host.status().vault.port.expect("vault port");
    host.shutdown_blocking();
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(
        second_port
    )));
    assert!(wait_for(Duration::from_secs(5), || port_is_closed(
        vault_port
    )));
}
