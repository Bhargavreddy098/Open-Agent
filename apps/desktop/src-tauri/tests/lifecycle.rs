use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use openagent_desktop_lib::error::TypedErrorCode;
use openagent_desktop_lib::state::{validate_ready_handshake, SidecarLifecycleState};
use openagent_desktop_lib::supervisor::{
    compute_backoff_duration, SidecarLaunchConfig, SidecarSupervisor,
};
use openagent_desktop_lib::token::generate_session_token;

fn repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .map(PathBuf::from)
        .unwrap_or(manifest_dir)
}

#[test]
fn tokens_are_unique_64_hex_chars() {
    let first = generate_session_token().expect("token 1");
    let second = generate_session_token().expect("token 2");

    assert_eq!(first.len(), 64);
    assert_eq!(second.len(), 64);
    assert_ne!(first, second);
    assert!(first
        .chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
}

#[test]
fn handshake_parser_rejects_non_loopback_hosts() {
    let ok = validate_ready_handshake(r#"{"type":"ready","host":"127.0.0.1","port":51234}"#);
    assert!(ok.is_ok());
    let parsed = ok.expect("valid handshake");
    assert_eq!(parsed.port, 51234);

    let bad_host = validate_ready_handshake(r#"{"type":"ready","host":"0.0.0.0","port":51234}"#);
    assert_eq!(
        bad_host.expect_err("must reject 0.0.0.0").code,
        TypedErrorCode::InvalidHandshake
    );

    let bad_port = validate_ready_handshake(r#"{"type":"ready","host":"127.0.0.1","port":0}"#);
    assert_eq!(
        bad_port.expect_err("must reject port 0").code,
        TypedErrorCode::InvalidHandshake
    );
}

#[test]
fn exponential_backoff_is_bounded() {
    let base = Duration::from_millis(250);
    assert_eq!(
        compute_backoff_duration(1, base),
        Duration::from_millis(250)
    );
    assert_eq!(
        compute_backoff_duration(2, base),
        Duration::from_millis(500)
    );
    assert_eq!(
        compute_backoff_duration(3, base),
        Duration::from_millis(1000)
    );
    assert_eq!(
        compute_backoff_duration(4, base),
        Duration::from_millis(2000)
    );
    assert_eq!(
        compute_backoff_duration(10, base),
        Duration::from_millis(2000)
    );
}

#[test]
fn capability_file_grants_least_privilege_only() {
    let cap_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("capabilities")
        .join("default.json");
    let raw = fs::read_to_string(&cap_path).expect("read default capabilities");
    let parsed: serde_json::Value = serde_json::from_str(&raw).expect("parse capabilities JSON");

    let permissions = parsed["permissions"]
        .as_array()
        .expect("permissions array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>();

    assert_eq!(permissions, vec!["core:default"]);
    assert!(!raw.contains("shell:"));
    assert!(!raw.contains("fs:"));
    assert!(!raw.contains("http:"));
}

#[test]
fn production_rust_sources_contain_no_unwrap_expect_or_panic() {
    let src_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in fs::read_dir(&src_dir).expect("read src dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read rs file");
        let prod_section = text.split("#[cfg(test)]").next().unwrap_or(&text);
        assert!(
            !prod_section.contains(".unwrap("),
            "unexpected .unwrap( in production path {}",
            path.display()
        );
        assert!(
            !prod_section.contains(".expect("),
            "unexpected .expect( in production path {}",
            path.display()
        );
        for line in prod_section.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("#![cfg_attr") || trimmed.starts_with("//") {
                continue;
            }
            assert!(
                !trimmed.contains("panic!("),
                "unexpected panic!( in production path {}: {}",
                path.display(),
                trimmed
            );
        }
    }
}

#[tokio::test]
async fn supervisor_spawns_restarts_rotates_token_and_recovers_from_crash() {
    let root = repo_root();
    let sidecar_main = root
        .join("apps")
        .join("sidecar")
        .join("src")
        .join("main.ts");

    let config = SidecarLaunchConfig {
        program: "bun".to_string(),
        args: vec![
            "run".to_string(),
            sidecar_main.to_string_lossy().into_owned(),
        ],
        working_dir: Some(root),
        startup_timeout: Duration::from_secs(10),
        health_timeout: Duration::from_secs(5),
        max_restarts: 2,
        base_backoff: Duration::from_millis(50),
    };

    let supervisor = SidecarSupervisor::new(config);
    let conn1 = supervisor.start().await.expect("initial start");
    assert!(conn1.base_url.starts_with("http://127.0.0.1:"));
    assert_eq!(conn1.token.len(), 64);

    let status1 = supervisor.status().await;
    assert_eq!(status1.state, SidecarLifecycleState::Running);
    assert!(status1.port.is_some());
    assert_eq!(status1.restart_count, 0);

    // Concurrent manual restarts should serialize cleanly and rotate token.
    let (res_a, res_b) = tokio::join!(supervisor.restart(), supervisor.restart());
    let conn_a = res_a.expect("restart A");
    let conn_b = res_b.expect("restart B");
    assert_ne!(conn_a.token, conn1.token);
    assert_ne!(conn_b.token, conn1.token);

    let status_after_manual = supervisor.status().await;
    assert_eq!(status_after_manual.state, SidecarLifecycleState::Running);
    assert_eq!(status_after_manual.restart_count, 0);

    supervisor.shutdown().await.expect("graceful shutdown");
    let stopped_status = supervisor.status().await;
    assert_eq!(stopped_status.state, SidecarLifecycleState::Stopped);
}

#[tokio::test]
async fn supervisor_recovers_after_unexpected_crash_and_stops_at_max_restarts() {
    let marker =
        std::env::temp_dir().join(format!("openagent_crash_test_{}.flag", std::process::id()));
    let _ = fs::remove_file(&marker);
    let marker_str = marker.to_string_lossy().replace('\\', "/");

    let script = format!(
        r#"import {{ existsSync, writeFileSync }} from "node:fs";
const token = process.env.OPENAGENT_SIDECAR_TOKEN ?? "";
const marker = "{marker_str}";
const shouldCrash = !existsSync(marker);
if (shouldCrash) writeFileSync(marker, "1");
const server = Bun.serve({{
  hostname: "127.0.0.1",
  port: 0,
  fetch(req) {{
    if (req.headers.get("authorization") !== `Bearer ${{token}}`) {{
      return new Response("unauthorized", {{ status: 401 }});
    }}
    return new Response(JSON.stringify({{ status: "ok", port: server.port, uptimeMs: 1 }}), {{
      headers: {{ "content-type": "application/json" }},
    }});
  }},
}});
console.log(JSON.stringify({{ type: "ready", host: "127.0.0.1", port: server.port }}));
if (shouldCrash) {{
  setTimeout(() => process.exit(1), 120);
}}"#
    );

    let config = SidecarLaunchConfig {
        program: "bun".to_string(),
        args: vec!["-e".to_string(), script],
        working_dir: None,
        startup_timeout: Duration::from_secs(5),
        health_timeout: Duration::from_secs(3),
        max_restarts: 2,
        base_backoff: Duration::from_millis(50),
    };

    let supervisor = SidecarSupervisor::new(config);
    let first_conn = supervisor.start().await.expect("start crash-once child");

    let mut recovered = false;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(75)).await;
        let st = supervisor.status().await;
        if st.state == SidecarLifecycleState::Running && st.restart_count >= 1 {
            let second_conn = supervisor.connection().await.expect("recovered connection");
            assert_ne!(second_conn.token, first_conn.token);
            assert_eq!(st.restart_count, 1);
            recovered = true;
            break;
        }
    }
    assert!(
        recovered,
        "supervisor should automatically restart after child crash"
    );
    supervisor
        .shutdown()
        .await
        .expect("shutdown recovered child");
    let _ = fs::remove_file(&marker);

    // Exhausted retries should transition to Error state.
    let fail_config = SidecarLaunchConfig {
        program: "bun".to_string(),
        args: vec!["-e".to_string(), "process.exit(1);".to_string()],
        working_dir: None,
        startup_timeout: Duration::from_secs(3),
        health_timeout: Duration::from_secs(2),
        max_restarts: 1,
        base_backoff: Duration::from_millis(20),
    };
    let failing = SidecarSupervisor::new(fail_config);
    let start_err = failing
        .start()
        .await
        .expect_err("must fail when child exits before ready");
    assert_eq!(start_err.code, TypedErrorCode::StartupFailed);
    assert_eq!(failing.status().await.state, SidecarLifecycleState::Error);
}
