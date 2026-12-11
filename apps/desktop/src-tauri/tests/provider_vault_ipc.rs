use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use openagent_desktop_lib::browser::{
    validate_external_https_url, ExternalUrlOpener, MockExternalUrlOpener,
};
use openagent_desktop_lib::error::TypedErrorCode;
use openagent_desktop_lib::keychain::{InMemorySecretStore, SecretStore, VaultSecretPayload};
use openagent_desktop_lib::supervisor::{SidecarLaunchConfig, SidecarSupervisor};
use openagent_desktop_lib::vault::VaultServer;

async fn raw_http(
    addr: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect to vault");
    let body_str = body.unwrap_or("");
    let auth_line = match token {
        Some(t) => format!("Authorization: Bearer {t}\r\n"),
        None => String::new(),
    };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\n{auth_line}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_str}",
        body_str.len()
    );
    stream.write_all(req.as_bytes()).await.expect("write req");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read resp");
    let text = String::from_utf8(buf).expect("utf8 resp");
    let (head, resp_body) = text.split_once("\r\n\r\n").expect("http split");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("status code");
    (status, resp_body.trim().to_string())
}

#[test]
fn in_memory_secret_store_round_trips_and_deletes() {
    let store = InMemorySecretStore::new();
    assert_eq!(store.get("openai").expect("initial get"), None);

    let payload = VaultSecretPayload {
        api_key: Some("sk-test-secret".to_string()),
        ..Default::default()
    };
    store.set("openai", &payload).expect("set secret");
    assert_eq!(store.get("openai").expect("get secret"), Some(payload));

    store.delete("openai").expect("delete secret");
    assert_eq!(store.get("openai").expect("after delete"), None);
}

#[tokio::test]
async fn vault_server_enforces_auth_validation_and_crud() {
    let store = Arc::new(InMemorySecretStore::new());
    let vault = VaultServer::start(store.clone())
        .await
        .expect("start vault");
    let token = vault.current_token().await;
    let addr = format!("127.0.0.1:{}", vault.port());

    let (status_no_auth, _) = raw_http(&addr, "GET", "/secrets/openai", None, None).await;
    assert_eq!(status_no_auth, 401);

    let (status_bad_auth, _) =
        raw_http(&addr, "GET", "/secrets/openai", Some("wrong-token"), None).await;
    assert_eq!(status_bad_auth, 401);

    let (status_bad_id, _) = raw_http(&addr, "GET", "/secrets/BAD_ID!", Some(&token), None).await;
    assert_eq!(status_bad_id, 400);

    let (status_put, _) = raw_http(
        &addr,
        "PUT",
        "/secrets/openai",
        Some(&token),
        Some(r#"{"apiKey":"sk-vault-123"}"#),
    )
    .await;
    assert_eq!(status_put, 200);

    let (status_get, get_body) =
        raw_http(&addr, "GET", "/secrets/openai", Some(&token), None).await;
    assert_eq!(status_get, 200);
    assert!(get_body.contains("sk-vault-123"));

    let (status_del, _) = raw_http(&addr, "DELETE", "/secrets/openai", Some(&token), None).await;
    assert_eq!(status_del, 200);

    let (status_after_del, after_body) =
        raw_http(&addr, "GET", "/secrets/openai", Some(&token), None).await;
    assert_eq!(status_after_del, 200);
    assert_eq!(after_body, r#"{"secret":null}"#);

    vault.shutdown().await;
}

#[tokio::test]
async fn supervisor_injects_and_rotates_vault_env_on_spawn_and_restart() {
    let store = Arc::new(InMemorySecretStore::new());
    let vault = Arc::new(VaultServer::start(store).await.expect("start vault"));

    let seen_tokens = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let capture_path = std::env::temp_dir().join(format!(
        "openagent_vault_env_capture_{}.txt",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&capture_path);
    let capture_str = capture_path.to_string_lossy().replace('\\', "/");

    let script = format!(
        r#"import {{ appendFileSync }} from "node:fs";
const token = process.env.OPENAGENT_SIDECAR_TOKEN ?? "";
const vUrl = process.env.OPENAGENT_VAULT_URL ?? "";
const vTok = process.env.OPENAGENT_VAULT_TOKEN ?? "";
appendFileSync("{capture_str}", `${{vUrl}}|${{vTok}}\n`);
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
console.log(JSON.stringify({{ type: "ready", host: "127.0.0.1", port: server.port }}));"#
    );

    let config = SidecarLaunchConfig {
        program: "bun".to_string(),
        args: vec!["-e".to_string(), script],
        working_dir: None,
        startup_timeout: Duration::from_secs(5),
        health_timeout: Duration::from_secs(3),
        max_restarts: 1,
        base_backoff: Duration::from_millis(50),
    };

    let supervisor = SidecarSupervisor::new_with_vault(config, Some(vault.clone()));
    let _ = supervisor.start().await.expect("start with vault");
    let _ = supervisor
        .restart()
        .await
        .expect("restart rotates vault token");
    supervisor.shutdown().await.expect("shutdown");

    let lines_raw = std::fs::read_to_string(&capture_path).expect("read capture file");
    let lines: Vec<&str> = lines_raw.lines().collect();
    assert_eq!(lines.len(), 2);

    let first_parts: Vec<&str> = lines[0].split('|').collect();
    let second_parts: Vec<&str> = lines[1].split('|').collect();
    assert_eq!(first_parts[0], vault.base_url());
    assert_eq!(second_parts[0], vault.base_url());
    assert_eq!(first_parts[1].len(), 64);
    assert_eq!(second_parts[1].len(), 64);
    assert_ne!(first_parts[1], second_parts[1]);

    drop(seen_tokens);
    let _ = std::fs::remove_file(&capture_path);
    vault.shutdown().await;
}

#[test]
fn external_url_validation_rejects_non_https_and_shell_metacharacters() {
    for invalid in [
        "",
        "http://example.com/auth",
        "http://127.0.0.1:8080/callback",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "https:///missing-host",
        "https://auth.example.com/path with spaces",
        "https://auth.example.com/a$calc",
        "https://auth.example.com/a|whoami",
        "https://auth.example.com/a;rm",
        "https://auth.example.com/\nnewline",
    ] {
        let err = validate_external_https_url(invalid).expect_err("must reject unsafe url");
        assert_eq!(
            err.code,
            TypedErrorCode::InvalidExternalUrl,
            "url={invalid}"
        );
    }

    let valid = "https://auth.example.com/oauth/authorize?client_id=openagent&state=abc_123";
    assert_eq!(
        validate_external_https_url(valid).expect("valid https"),
        valid
    );

    let opener = MockExternalUrlOpener::new();
    opener.open_validated(valid).expect("mock open valid url");
    assert_eq!(opener.opened_urls(), vec![valid.to_string()]);
    assert!(opener.open_validated("http://127.0.0.1:1234").is_err());
}

#[test]
fn tauri_ipc_exposes_zero_sandbox_execution_commands() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lib_rs =
        std::fs::read_to_string(manifest_dir.join("src").join("lib.rs")).expect("read src/lib.rs");
    let commands_rs = std::fs::read_to_string(manifest_dir.join("src").join("commands.rs"))
        .expect("read src/commands.rs");
    let capabilities_json =
        std::fs::read_to_string(manifest_dir.join("capabilities").join("default.json"))
            .expect("read capabilities/default.json");

    assert!(
        !lib_rs.contains("sandbox_"),
        "lib.rs must not register sandbox IPC commands"
    );
    assert!(
        !commands_rs.contains("sandbox_"),
        "commands.rs must not define sandbox IPC commands"
    );
    assert!(
        !capabilities_json.contains("sandbox") && !capabilities_json.contains("shell:"),
        "default capability must not grant sandbox or shell permissions"
    );
}
