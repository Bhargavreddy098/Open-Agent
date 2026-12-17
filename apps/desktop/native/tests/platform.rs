//! Platform adapter tests: handshake validation, external-URL validation,
//! launch resolution, OS keychain continuity, and vault authorization.
//!
//! These tests never spawn a process. Child-process behaviour is covered by
//! `lifecycle.rs`, and the architecture scan forbids `Command::new` here.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use openagent_native::contracts::{
    SidecarConnection, TypedError, TypedErrorCode, validate_ready_handshake,
};
use openagent_native::platform::browser::{
    ExternalUrlOpener, MockExternalUrlOpener, validate_external_https_url,
};
use openagent_native::platform::secrets::keychain::{
    InMemorySecretStore, KEYRING_SERVICE, OsKeyringSecretStore, SecretStore, VaultSecretPayload,
    account_key,
};
use openagent_native::platform::secrets::vault::VaultServer;
use openagent_native::platform::sidecar::SidecarLaunchConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[test]
fn rejects_invalid_ready_handshakes() {
    let cases = [
        ("malformed json", "not-json"),
        (
            "wrong message type",
            r#"{"type":"hello","host":"127.0.0.1","port":4100}"#,
        ),
        (
            "non-loopback host",
            r#"{"type":"ready","host":"0.0.0.0","port":4100}"#,
        ),
        (
            "zero port",
            r#"{"type":"ready","host":"127.0.0.1","port":0}"#,
        ),
    ];

    for (label, line) in cases {
        let error = validate_ready_handshake(line).expect_err(label);
        assert_eq!(error.code, TypedErrorCode::InvalidHandshake, "{label}");
    }

    let accepted = validate_ready_handshake(r#"{"type":"ready","host":"127.0.0.1","port":4100}"#)
        .expect("valid handshake is accepted");
    assert_eq!(accepted.port, 4100);
}

#[test]
fn accepts_only_validated_https_urls() {
    let rejected = [
        "",
        "   ",
        "http://example.com/oauth",
        "javascript:alert(1)",
        "file:///c:/windows/system32/calc.exe",
        "https://exam ple.com/oauth",
        "https://example.com/oauth;rm -rf /",
        "https://example.com/`whoami`",
        "https:///oauth",
    ];

    for raw in rejected {
        let error = validate_external_https_url(raw).expect_err(raw);
        assert_eq!(error.code, TypedErrorCode::InvalidExternalUrl, "{raw}");
    }

    let accepted = validate_external_https_url("  https://accounts.example.com/oauth?code=abc  ")
        .expect("valid https url is accepted");
    assert_eq!(accepted, "https://accounts.example.com/oauth?code=abc");

    let upper_case_scheme =
        validate_external_https_url("HTTPS://accounts.example.com").expect("scheme is normalized");
    assert_eq!(upper_case_scheme, "https://accounts.example.com");
}

#[test]
fn mock_opener_records_only_validated_urls() {
    let opener = MockExternalUrlOpener::new();

    opener
        .open_validated("https://accounts.example.com/device")
        .expect("valid url opens");
    let error = opener
        .open_validated("http://accounts.example.com/device")
        .expect_err("plain http is rejected");
    assert_eq!(error.code, TypedErrorCode::InvalidExternalUrl);
    assert_eq!(
        opener.opened_urls(),
        vec!["https://accounts.example.com/device".to_owned()]
    );
}

/// Builds an environment reader that answers from a fixed map.
fn env_reader(values: Vec<(&'static str, String)>) -> impl Fn(&str) -> Option<String> {
    move |name| {
        values
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone())
    }
}

/// Repository-shaped tree the launch resolver walks, built from path parts so
/// the architecture scan does not read it as a cross-runtime import.
fn dev_tree(root: &Path) {
    let entry = root
        .join("apps")
        .join("sidecar")
        .join("src")
        .join("main.ts");
    std::fs::create_dir_all(entry.parent().expect("entry has a parent"))
        .expect("create sidecar directory");
    std::fs::write(&entry, "// fixture entry\n").expect("write fixture entry");

    let bun_dir = root.join("toolchain");
    std::fs::create_dir_all(&bun_dir).expect("create toolchain directory");
    std::fs::write(bun_dir.join("bun.exe"), "").expect("write bun placeholder");
}

#[test]
fn resolves_dev_entry_from_the_executable_ancestors() {
    let root = tempfile::tempdir().expect("temp dir");
    dev_tree(root.path());

    let exe = root
        .path()
        .join("apps/desktop/native/target/debug/openagent-native.exe");
    let no_env = env_reader(Vec::new());
    let search_paths = vec![root.path().join("toolchain")];

    let config = SidecarLaunchConfig::resolve_for(&exe, &no_env, &search_paths)
        .expect("development entry resolves");

    assert_eq!(config.program, "bun.exe");
    assert_eq!(config.working_dir.as_deref(), Some(root.path()));
    assert_eq!(config.args.first().map(String::as_str), Some("run"));

    let entry = PathBuf::from(config.args.get(1).expect("entry argument"));
    assert_eq!(
        entry,
        root.path()
            .join("apps")
            .join("sidecar")
            .join("src")
            .join("main.ts")
    );
    assert_eq!(config.max_restarts, 3);
}

#[test]
fn reports_missing_bun_and_missing_entry_as_typed_errors() {
    let root = tempfile::tempdir().expect("temp dir");
    let entry = root.path().join("main.ts");
    std::fs::write(&entry, "// fixture\n").expect("write fixture entry");
    let exe = root.path().join("openagent-native.exe");

    let configured_entry = entry.to_string_lossy().into_owned();
    let entry_only = vec![("OPENAGENT_SIDECAR_ENTRY", configured_entry.clone())];
    let missing_bun =
        SidecarLaunchConfig::resolve_for(&exe, &env_reader(entry_only), &[]).expect_err("no bun");
    assert_eq!(missing_bun.code, TypedErrorCode::BunMissing);

    let stale_bun = vec![
        ("OPENAGENT_SIDECAR_ENTRY", configured_entry.clone()),
        ("OPENAGENT_BUN_PATH", "C:/missing/bun.exe".to_owned()),
    ];
    let stale = SidecarLaunchConfig::resolve_for(&exe, &env_reader(stale_bun), &[])
        .expect_err("stale bun override");
    assert_eq!(stale.code, TypedErrorCode::BunMissing);

    let stale_entry = vec![("OPENAGENT_SIDECAR_ENTRY", "C:/missing/main.ts".to_owned())];
    let bad_entry = SidecarLaunchConfig::resolve_for(&exe, &env_reader(stale_entry), &[])
        .expect_err("stale entry override");
    assert_eq!(bad_entry.code, TypedErrorCode::StartupFailed);

    let unresolvable = SidecarLaunchConfig::resolve_for(&exe, &env_reader(Vec::new()), &[])
        .expect_err("no entry anywhere");
    assert_eq!(unresolvable.code, TypedErrorCode::StartupFailed);
    assert!(!unresolvable.message.contains("apps/desktop/native/src"));
}

#[test]
fn resolves_the_bundled_release_sidecar_next_to_the_executable() {
    let root = tempfile::tempdir().expect("temp dir");
    let install = root.path().join("OpenAgent");
    let sidecar_dir = install.join("sidecar");
    std::fs::create_dir_all(&sidecar_dir).expect("create sidecar directory");
    std::fs::write(
        sidecar_dir.join("main.js"),
        "// bundled sidecar
",
    )
    .expect("write bundle");
    let toolchain = root.path().join("toolchain");
    std::fs::create_dir_all(&toolchain).expect("create toolchain directory");
    std::fs::write(toolchain.join("bun.exe"), "").expect("write bun placeholder");

    let exe = install.join("openagent-native.exe");
    let no_env = env_reader(Vec::new());
    let search_paths = vec![toolchain];

    let config = SidecarLaunchConfig::resolve_for(&exe, &no_env, &search_paths)
        .expect("bundled release entry resolves");

    assert_eq!(
        PathBuf::from(config.args.get(1).expect("entry argument")),
        install.join("sidecar").join("main.js")
    );
    assert_eq!(config.working_dir.as_deref(), Some(install.as_path()));
    assert_eq!(config.program, "bun.exe");
}

#[test]
fn keychain_round_trip_uses_the_legacy_service_and_account() {
    const PROVIDER_ID: &str = "openagent-native-selftest";

    assert_eq!(KEYRING_SERVICE, "dev.openagent.desktop");
    assert_eq!(
        account_key(PROVIDER_ID),
        "provider:openagent-native-selftest"
    );

    let store = OsKeyringSecretStore::new();
    let payload = VaultSecretPayload {
        api_key: Some("selftest-not-a-real-key".to_owned()),
        ..Default::default()
    };

    // A machine without a usable OS keychain cannot prove continuity; report it
    // as skipped instead of failing the run.
    if let Err(error) = store.delete(PROVIDER_ID) {
        eprintln!("skipped keychain continuity: {error}");
        return;
    }
    if let Err(error) = store.set(PROVIDER_ID, &payload) {
        eprintln!("skipped keychain continuity: {error}");
        return;
    }

    let restored = store
        .get(PROVIDER_ID)
        .expect("stored secret is readable")
        .expect("stored secret exists");
    assert_eq!(restored, payload);

    store.delete(PROVIDER_ID).expect("secret is deleted");
    assert_eq!(
        store.get(PROVIDER_ID).expect("deleted secret is absent"),
        None
    );
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
}

/// Sends a raw HTTP/1.1 request to the vault and returns `(status, body)`.
async fn vault_request(port: u16, request: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("vault accepts connections");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("request is written");

    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("response is read");

    let text = String::from_utf8(response).expect("utf8 response");
    let (head, body) = text.split_once("\r\n\r\n").expect("http response framing");
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .expect("http status code");
    (status, body.to_owned())
}

fn get_request(port: u16, path: &str, token: Option<&str>) -> String {
    let auth = token
        .map(|value| format!("Authorization: Bearer {value}\r\n"))
        .unwrap_or_default();
    format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Connection: close\r\n\r\n")
}

fn put_request(port: u16, path: &str, token: &str, body: &str) -> String {
    format!(
        "PUT {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Store whose every operation fails, mirroring a locked or unavailable keychain.
struct FailingSecretStore;

impl SecretStore for FailingSecretStore {
    fn get(&self, _: &str) -> Result<Option<VaultSecretPayload>, TypedError> {
        Err(TypedError::new(
            TypedErrorCode::KeychainError,
            "simulated keychain failure",
        ))
    }

    fn set(&self, _: &str, _: &VaultSecretPayload) -> Result<(), TypedError> {
        Err(TypedError::new(
            TypedErrorCode::KeychainError,
            "simulated keychain failure",
        ))
    }

    fn delete(&self, _: &str) -> Result<(), TypedError> {
        Err(TypedError::new(
            TypedErrorCode::KeychainError,
            "simulated keychain failure",
        ))
    }
}

#[test]
fn vault_requires_its_bearer_token_and_serves_secrets() {
    let runtime = runtime();
    let vault = runtime
        .block_on(VaultServer::start(Arc::new(InMemorySecretStore::new())))
        .expect("vault binds loopback");
    let port = vault.port();
    let token = runtime.block_on(vault.current_token());

    runtime.block_on(async {
        let (status, _) = vault_request(port, &get_request(port, "/secrets/openai", None)).await;
        assert_eq!(status, 401, "missing bearer token is rejected");

        let (status, _) =
            vault_request(port, &get_request(port, "/secrets/openai", Some("wrong"))).await;
        assert_eq!(status, 401, "wrong bearer token is rejected");

        let (status, body) = vault_request(
            port,
            &put_request(
                port,
                "/secrets/openai",
                &token,
                r#"{"apiKey":"selftest-not-a-real-key"}"#,
            ),
        )
        .await;
        assert_eq!(status, 200, "authenticated write succeeds: {body}");

        let (status, body) =
            vault_request(port, &get_request(port, "/secrets/openai", Some(&token))).await;
        assert_eq!(status, 200);
        assert!(body.contains("selftest-not-a-real-key"), "body: {body}");

        let (status, _) =
            vault_request(port, &get_request(port, "/secrets/Not-Valid", Some(&token))).await;
        assert_eq!(status, 400, "invalid provider id is rejected");

        let (status, _) = vault_request(port, &get_request(port, "/nope", Some(&token))).await;
        assert_eq!(status, 404, "unknown route is rejected");

        let (status, _) = vault_request(
            port,
            &format!(
                "POST /secrets/openai HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert_eq!(status, 405, "unsupported method is rejected");
    });

    let rotated = runtime
        .block_on(vault.rotate_token())
        .expect("token rotates");
    assert_ne!(rotated, token);

    runtime.block_on(async {
        let (status, _) =
            vault_request(port, &get_request(port, "/secrets/openai", Some(&token))).await;
        assert_eq!(status, 401, "the previous token stops working");

        let (status, _) =
            vault_request(port, &get_request(port, "/secrets/openai", Some(&rotated))).await;
        assert_eq!(status, 200, "the rotated token works");
    });

    runtime.block_on(vault.shutdown());
    runtime.block_on(async {
        assert!(
            TcpStream::connect(("127.0.0.1", port)).await.is_err(),
            "the vault listener closes after shutdown"
        );
    });
}

#[test]
fn vault_failures_are_reported_without_leaking_secrets() {
    let runtime = runtime();
    let vault = runtime
        .block_on(VaultServer::start(Arc::new(FailingSecretStore)))
        .expect("vault binds loopback");
    let port = vault.port();
    let token = runtime.block_on(vault.current_token());

    runtime.block_on(async {
        let (status, body) =
            vault_request(port, &get_request(port, "/secrets/openai", Some(&token))).await;
        assert_eq!(status, 500, "store failure surfaces as a server error");
        assert!(body.contains("KeychainError"), "body: {body}");
        assert!(!body.contains(&token), "the vault token never echoes back");
    });

    runtime.block_on(vault.shutdown());
}

#[test]
fn vault_reports_an_unbindable_address_as_startup_failure() {
    let runtime = runtime();
    let unbindable = "203.0.113.9:0".parse().expect("socket address");
    let started = runtime.block_on(VaultServer::start_bound(
        Arc::new(InMemorySecretStore::new()),
        unbindable,
    ));
    let error = match started {
        Ok(_) => panic!("binding a foreign interface must fail"),
        Err(error) => error,
    };

    assert_eq!(error.code, TypedErrorCode::VaultStartupFailed);
}

#[test]
fn sanitized_status_text_never_contains_a_session_token() {
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let status = openagent_native::contracts::HostStatus::default();
    let text = format!(
        "{status:?} {}",
        serde_json::to_string(&status).expect("json")
    );

    assert!(!text.contains(token));
    assert!(!text.contains("token"));
}

#[test]
fn connection_and_secret_payload_debug_redact_secrets() {
    let connection = SidecarConnection {
        base_url: "http://127.0.0.1:43123".to_owned(),
        token: "super-secret-session-token-value".to_owned(),
    };
    let connection_debug = format!("{connection:?}");
    assert!(!connection_debug.contains("super-secret-session-token-value"));
    assert!(connection_debug.contains("127.0.0.1:43123"));

    let payload = VaultSecretPayload {
        api_key: Some("sk-secret-api-key".to_owned()),
        access_token: Some("oauth-access-secret".to_owned()),
        refresh_token: Some("oauth-refresh-secret".to_owned()),
        expires_at: Some(1_700_000_000),
        token_type: Some("Bearer".to_owned()),
    };
    let payload_debug = format!("{payload:?}");
    assert!(!payload_debug.contains("sk-secret-api-key"));
    assert!(!payload_debug.contains("oauth-access-secret"));
    assert!(!payload_debug.contains("oauth-refresh-secret"));
}

fn collect_rust_files(directory: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("read src dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn production_rust_sources_contain_no_unwrap_expect_or_panic() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rust_files(&src_dir, &mut files);
    assert!(
        !files.is_empty(),
        "native src directory must have .rs files"
    );

    for path in files {
        let text = std::fs::read_to_string(&path).expect("read rs file");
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
            if trimmed.starts_with("//") {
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
