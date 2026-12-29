use super::*;

use crate::store::new_id;

fn memory_store_for_tests(dir: &std::path::Path) -> SecretStore {
    SecretStore::open_in_memory_for_test(dir)
}

#[test]
fn parses_dotenv_and_scopes_bifrost_env_fallback_to_loopback_self_hosted() {
    use openagent_protocol::{AuthHeaderMode, ProviderSourceKind};

    let parsed = parse_dotenv_entries(
        "# comment\nexport BIFROST_VIRTUAL_KEY=\"bf-test-secret-12345\"\nEMPTY=\nOPENAI_API_KEY='sk-proj-abc123456'\nBAD LINE\n",
    );
    assert_eq!(
        parsed,
        vec![
            (
                "BIFROST_VIRTUAL_KEY".to_owned(),
                "bf-test-secret-12345".to_owned()
            ),
            ("EMPTY".to_owned(), String::new()),
            ("OPENAI_API_KEY".to_owned(), "sk-proj-abc123456".to_owned()),
        ]
    );

    // Seed dev env cache safely (no unsafe set_var).
    #[cfg(debug_assertions)]
    {
        env::insert_dev_env_for_test("BIFROST_VIRTUAL_KEY", "bf-loopback-test-key-9999");
        env::insert_dev_env_for_test("OPENROUTER_API_KEY", "sk-or-test-key-9999");

        // Allowed: loopback + SelfHostedGateway + BifrostVirtualKey.
        for url in [
            "http://127.0.0.1:8080/v1",
            "http://localhost:8080/v1",
            "http://[::1]:8080/v1",
        ] {
            let found = env_fallback_for_target(
                url,
                AuthHeaderMode::BifrostVirtualKey,
                ProviderSourceKind::SelfHostedGateway,
            );
            assert_eq!(
                found.as_ref().map(|(v, n)| (v.as_str(), *n)),
                Some(("bf-loopback-test-key-9999", "BIFROST_VIRTUAL_KEY")),
                "expected loopback fallback for {url}"
            );
        }

        // Denied: remote HTTPS/HTTP, spoofed loopback, Bearer mode, or Byok mode.
        for (url, mode, kind) in [
            (
                "https://bifrost.example.com/v1",
                AuthHeaderMode::BifrostVirtualKey,
                ProviderSourceKind::SelfHostedGateway,
            ),
            (
                "http://127.0.0.1.evil.com/v1",
                AuthHeaderMode::BifrostVirtualKey,
                ProviderSourceKind::SelfHostedGateway,
            ),
            (
                "http://localhost@evil.com/v1",
                AuthHeaderMode::BifrostVirtualKey,
                ProviderSourceKind::SelfHostedGateway,
            ),
            (
                "http://127.0.0.1:8080/v1",
                AuthHeaderMode::Bearer,
                ProviderSourceKind::SelfHostedGateway,
            ),
            (
                "http://127.0.0.1:8080/v1",
                AuthHeaderMode::BifrostVirtualKey,
                ProviderSourceKind::Byok,
            ),
            (
                "http://127.0.0.1:9999/v1",
                AuthHeaderMode::Bearer,
                ProviderSourceKind::Byok,
            ),
        ] {
            assert!(
                env_fallback_for_target(url, mode, kind).is_none(),
                "must not leak BIFROST_VIRTUAL_KEY to ({url}, {mode:?}, {kind:?})"
            );
        }

        // Spoofed OpenRouter host and plaintext HTTP BYOK URL must never receive OPENROUTER_API_KEY.
        assert!(
            env_fallback_for_target(
                "https://evil-openrouter.ai/api/v1",
                AuthHeaderMode::Bearer,
                ProviderSourceKind::Byok
            )
            .is_none()
        );
        assert!(
            env_fallback_for_target(
                "http://openrouter.ai/api/v1",
                AuthHeaderMode::Bearer,
                ProviderSourceKind::Byok
            )
            .is_none()
        );
        assert!(
            env_fallback_for_target(
                "https://openrouter.ai/api/v1",
                AuthHeaderMode::None,
                ProviderSourceKind::Byok
            )
            .is_none()
        );
        assert!(
            env_fallback_for_target(
                "https://openrouter.ai/api/v1",
                AuthHeaderMode::Bearer,
                ProviderSourceKind::Byok
            )
            .is_some()
        );

        // Keychain / session store entry takes precedence over BIFROST_VIRTUAL_KEY.
        let mut store = memory_store_for_tests(std::path::Path::new("unused"));
        store
            .keys
            .insert("prov-bf".to_owned(), "bf-keychain-override".to_owned());
        let resolved = store.get_key_for_target(
            "prov-bf",
            "http://127.0.0.1:8080/v1",
            AuthHeaderMode::BifrostVirtualKey,
            ProviderSourceKind::SelfHostedGateway,
        );
        assert_eq!(
            resolved.map(|(v, _)| v),
            Some("bf-keychain-override".to_owned())
        );

        // Resolved env fallback secret is registered in telemetry redaction, and
        // Bifrost key/header patterns are scrubbed by redact_secrets.
        assert!(
            crate::telemetry::redact_for_log("err bf-loopback-test-key-9999")
                .contains("[REDACTED]")
        );
        assert!(redact_secrets("err sk-bf-loopback-test-key-9999").contains("[REDACTED]"));
        assert!(redact_secrets("x-bf-vk: arbitrary-bf-key-9999").contains("[REDACTED]"));
    }
}

#[test]
fn redact_secrets_handles_quoted_escaped_unicode_and_prose_safely() {
    for header in ["x-bf-vk", "x-api-key", "x-goog-api-key"] {
        let plain = format!("{header}: arb-secret-1234");
        assert!(!redact_secrets(&plain).contains("arb-secret-1234"));

        let quoted = format!(r#"{{"{header}": "arb-secret-1234"}}"#);
        assert!(!redact_secrets(&quoted).contains("arb-secret-1234"));

        let single_esc = format!(r#"{{\"{header}\": \"arb-secret-1234\"}}"#);
        assert!(!redact_secrets(&single_esc).contains("arb-secret-1234"));

        let double_esc = format!(r#"\\"{header}\\": \\"arb-secret-1234\\""#);
        assert!(!redact_secrets(&double_esc).contains("arb-secret-1234"));

        let single_quoted = format!("{{'{header}': 'arb-secret-1234'}}");
        assert!(!redact_secrets(&single_quoted).contains("arb-secret-1234"));
    }

    // Unicode case-expanding characters (e.g. 'İ' U+0130: 2 bytes -> 3 bytes under to_lowercase)
    // must never panic or mis-align byte offsets.
    let unicode_msg = "İstanbul x-bf-vk: unicode-safe-9999";
    let scrubbed = redact_secrets(unicode_msg);
    assert!(scrubbed.contains("İstanbul"));
    assert!(!scrubbed.contains("unicode-safe-9999"));
    assert!(scrubbed.contains("[REDACTED]"));

    // Non-adjacent colon in prose must not over-redact unrelated words.
    let prose = "x-api-key missing; reason: timeout-error";
    assert_eq!(redact_secrets(prose), prose);

    // Unrelated backslash paths and short values stay untouched.
    let benign = r#"path: "C:\Users\demo\notes.txt" and status: ok"#;
    assert_eq!(redact_secrets(benign), benign);
    assert_eq!(
        redact_secrets(r#"{"x-bf-vk": "ok"}"#),
        r#"{"x-bf-vk": "ok"}"#
    );
}

#[test]
fn secret_store_debug_never_prints_values() {
    let dir = std::env::temp_dir().join(format!("openagent-sec-dbg-{}", new_id("sec")));
    let mut store = memory_store_for_tests(&dir);
    store.keys.insert(
        "plugin:github:GITHUB_TOKEN".to_owned(),
        "ghp_superSecretValue12345".to_owned(),
    );
    let dbg = format!("{store:?}");
    assert!(!dbg.contains("ghp_superSecretValue12345"));
    assert!(dbg.contains("key_count: 1"));
}

#[test]
fn session_only_store_reports_warning_and_refuses_persistence() {
    let dir = std::env::temp_dir().join(format!("openagent-sec-warn-{}", new_id("sec")));
    let mut store = memory_store_for_tests(&dir);
    assert!(!store.is_keychain_active());
    let warning = store.storage_warning().unwrap_or_default();
    assert!(warning.contains("keychain is unavailable"));
    assert!(
        store
            .set_scoped_secret("plugin", "p", "TOKEN", "ghp_memSecret123456")
            .is_err()
    );
    // The secret stays usable for this session only.
    assert_eq!(
        store.get_scoped_secret("plugin", "p", "TOKEN").as_deref(),
        Some("ghp_memSecret123456")
    );
    assert!(!dir.join(SECRETS_FILE).exists());
}

#[test]
fn legacy_dpapi_file_is_preserved_and_reported() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("openagent-sec-legacy-{}", new_id("sec")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let legacy = dir.join(SECRETS_FILE);
    let bytes = br#"{"dpapi":true,"payload":"AAAA"}"#;
    std::fs::write(&legacy, bytes).map_err(|e| e.to_string())?;
    let store =
        SecretStore::open_with_service(&dir, &format!("openagent-test-{}", new_id("svc")), true);
    let warning = store.storage_warning().unwrap_or_default();
    assert!(warning.contains("Legacy provider-secrets.json"));
    assert_eq!(std::fs::read(&legacy).map_err(|e| e.to_string())?, bytes);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn redact_secrets_handles_short_prefix_without_early_break() {
    let text = "note sk-short then real sk-1234567890abcdef here";
    let scrubbed = redact_secrets(text);
    assert!(scrubbed.contains("sk-short"));
    assert!(!scrubbed.contains("1234567890abcdef"));
    assert!(scrubbed.contains("[REDACTED]"));
}

#[test]
fn redact_secrets_covers_provider_plugin_and_bearer_tokens() {
    let samples = [
        "ghp_abcdefghijklmnopqrstuvwxyz1234",
        "github_pat_11AAABBBCCC_1234567890",
        "glpat-1234567890abcdefghij",
        "figd_1234567890abcdefghij",
        "xoxb-1234567890-abcdefghij",
        "ntn_1234567890abcdefghij",
        "lin_api_1234567890abcdefghij",
        "tvly-1234567890abcdefghij",
        "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.abc",
    ];
    for tok in samples {
        let line = format!("error calling api with {tok} failed");
        let scrubbed = redact_secrets(&line);
        assert!(
            scrubbed.contains("[REDACTED]"),
            "expected redaction for: {tok} -> {scrubbed}"
        );
        if let Some(raw_bearer) = tok.strip_prefix("Bearer ") {
            assert!(!scrubbed.contains(raw_bearer), "bearer leaked: {scrubbed}");
        } else {
            assert!(!scrubbed.contains(tok), "token leaked: {scrubbed}");
        }
    }
}

#[test]
fn redact_known_secrets_scrubs_exact_values_in_large_log() {
    let mut store = memory_store_for_tests(std::path::Path::new("unused"));
    for i in 0..20 {
        store.keys.insert(
            scoped_secret_key("plugin", &format!("p{i}"), "API_TOKEN"),
            format!("custom-secret-token-{i:02}-xyz"),
        );
    }
    let mut log = "log entry line for redaction padding.\n".repeat(1650);
    log.push_str("leaked custom-secret-token-07-xyz and custom-secret-token-19-xyz");
    assert!(log.len() >= 60_000);

    let scrubbed = store.redact_known_secrets(&log);

    assert!(!scrubbed.contains("custom-secret-token-07-xyz"));
    assert!(!scrubbed.contains("custom-secret-token-19-xyz"));
    assert!(scrubbed.contains("[REDACTED]"));
    for value in store.keys.values() {
        assert!(!scrubbed.contains(value.as_str()), "secret leaked: {value}");
    }
    assert!(scrubbed.contains("log entry line for redaction padding."));
    // Redacting an already scrubbed log is a no-op.
    assert_eq!(store.redact_known_secrets(&scrubbed), scrubbed);
    // A large log with no secret material passes through unchanged.
    let benign = "log entry line for redaction padding.\n".repeat(1650);
    assert_eq!(store.redact_known_secrets(&benign), benign);
}

#[test]
fn scoped_secret_crud_and_keychain_atomic_roundtrip() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("openagent-sec-rt-{}", new_id("sec")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let service = format!("openagent-test-{}", new_id("svc"));
    let mut store = SecretStore::open_with_service(&dir, &service, false);

    if store.is_keychain_active() {
        store.set_scoped_secret(
            "plugin",
            "github",
            "GITHUB_TOKEN",
            "ghp_testRoundTrip123456",
        )?;
        assert_eq!(
            store.list_scoped_keys("plugin", "github"),
            vec!["GITHUB_TOKEN".to_owned()]
        );
        assert!(store.has_scoped_secret_or_env("plugin", "github", "GITHUB_TOKEN"));

        // No plaintext file is written and no .tmp files are left behind.
        assert!(!dir.join(SECRETS_FILE).exists());
        for entry in std::fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .flatten()
        {
            assert!(!entry.file_name().to_string_lossy().ends_with(".tmp"));
        }

        let reopened = SecretStore::open_with_service(&dir, &service, false);
        assert_eq!(
            reopened
                .get_scoped_secret("plugin", "github", "GITHUB_TOKEN")
                .as_deref(),
            Some("ghp_testRoundTrip123456")
        );
        store.remove_all_scoped_secrets("plugin", "github")?;
        assert_eq!(
            store.list_scoped_keys("plugin", "github"),
            [] as [std::string::String; 0]
        );
        let after_cleanup = SecretStore::open_with_service(&dir, &service, false);
        assert_eq!(
            after_cleanup.get_scoped_secret("plugin", "github", "GITHUB_TOKEN"),
            None
        );
    } else {
        eprintln!("SKIP keychain roundtrip: OS keychain backend unavailable");
        let err = store
            .set_scoped_secret("plugin", "github", "GITHUB_TOKEN", "ghp_memOnly123456")
            .err()
            .unwrap_or_default();
        assert!(err.contains("unavailable"));
        assert_eq!(
            store
                .get_scoped_secret("plugin", "github", "GITHUB_TOKEN")
                .as_deref(),
            Some("ghp_memOnly123456")
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn decode_base64_strict_accepts_valid_and_padded_inputs() -> Result<(), String> {
    assert_eq!(decode_base64_strict("AAAA")?, vec![0, 0, 0]);
    assert_eq!(decode_base64_strict("TWFu")?, b"Man");
    assert_eq!(decode_base64_strict("TWE=")?, b"Ma");
    assert_eq!(decode_base64_strict("TQ==")?, b"M");
    assert_eq!(decode_base64_strict("TWFuTQ==")?, b"ManM");
    assert_eq!(decode_base64_strict("+/8=")?, vec![0xFB, 0xFF]);
    Ok(())
}

#[test]
fn decode_base64_strict_rejects_invalid_whitespace_and_padding() {
    let invalid_inputs = [
        "", "A", "AAA", "AA AA", "AAAA\n", " AAAA", "\tAAAA", "AA!A", "AA-A", "AA_A", "A=AA",
        "====", "AA==AAAA", "AB==", "TWF=",
    ];
    for input in invalid_inputs {
        assert!(
            decode_base64_strict(input).is_err(),
            "expected rejection for base64 input: {input:?}"
        );
    }
}

#[test]
fn legacy_envelope_validation_rejects_malformed_envelopes() -> Result<(), String> {
    // Valid 24-byte payload ("AAAAAAAAAAAAAAAAAAAAAAAA" = 18 bytes; 32 chars = 24 bytes).
    let valid = br#"{"dpapi":true,"payload":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#;
    let decoded = parse_legacy_dpapi_envelope(valid)?;
    assert_eq!(decoded.len(), 24);

    let cases: &[&[u8]] = &[
        br#"{"dpapi":false,"payload":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#,
        br#"{"payload":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#,
        br#"{"dpapi":true}"#,
        br#"{"dpapi":true,"payload":""}"#,
        br#"{"dpapi":true,"payload":"not valid base64!"}"#,
        br#"{"dpapi":true,"payload":"AAAA"}"#,
        br#"{"dpapi":true,"payload":"AAAAAAAAAAAAAAAAAAAAAAAA"}"#,
        br"not-json-SENTINEL_RAW_INPUT",
    ];
    for raw in cases {
        let err = parse_legacy_dpapi_envelope(raw).err().unwrap_or_default();
        assert!(!err.is_empty(), "expected error for invalid envelope");
        assert!(
            !err.contains("SENTINEL_RAW_INPUT"),
            "error leaked raw input: {err}"
        );
    }
    Ok(())
}

#[test]
fn decrypted_secret_map_validation_enforces_schema_and_limits() -> Result<(), String> {
    let valid = br#"{"openai":"sk-test1234567890","empty":"   ","plugin:p:K":"val"}"#;
    let parsed = parse_decrypted_secret_map(valid)?;
    assert_eq!(parsed.len(), 2);
    assert_eq!(
        parsed.get("openai").map(String::as_str),
        Some("sk-test1234567890")
    );
    assert!(!parsed.contains_key("empty"));

    assert!(parse_decrypted_secret_map(&[0xFF, 0xFE]).is_err());
    assert!(parse_decrypted_secret_map(br#"["not","an","object"]"#).is_err());
    assert!(parse_decrypted_secret_map(br#"{"  ":"val"}"#).is_err());
    assert!(parse_decrypted_secret_map(br#"{"bad\nkey":"val"}"#).is_err());

    let oversize_val = "x".repeat(MAX_KEYCHAIN_SECRET_CHARS + 1);
    let oversize_json = serde_json::json!({ "openai": oversize_val }).to_string();
    let err = parse_decrypted_secret_map(oversize_json.as_bytes())
        .err()
        .unwrap_or_default();
    assert!(err.contains("limit"));
    assert!(!err.contains(&oversize_val));
    Ok(())
}

#[test]
fn migration_marker_prevents_rerunning_legacy_migration() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("openagent-sec-marker-{}", new_id("sec")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let legacy = dir.join(SECRETS_FILE);
    let marker = dir.join(MIGRATION_MARKER_FILE);
    let legacy_bytes = br#"{"dpapi":false,"payload":"AAAA"}"#;
    let marker_bytes = serde_json::to_vec(&MigrationMarker {
        version: 1,
        source_sha256: sha256_hex(legacy_bytes),
        migrated_count: 0,
        completed_at_ms: 1,
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(&legacy, legacy_bytes).map_err(|e| e.to_string())?;
    std::fs::write(&marker, &marker_bytes).map_err(|e| e.to_string())?;

    let store =
        SecretStore::open_with_service(&dir, &format!("openagent-test-{}", new_id("svc")), true);
    assert!(!store.legacy_dpapi_present);
    assert!(store.migration_warning.is_none());
    if store.is_keychain_active() {
        assert!(store.storage_warning().is_none());
    }
    assert_eq!(
        std::fs::read(&legacy).map_err(|e| e.to_string())?,
        legacy_bytes
    );
    assert_eq!(
        std::fs::read(&marker).map_err(|e| e.to_string())?,
        marker_bytes
    );
    assert!(!dir.join(MIGRATION_BACKUP_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn failed_migration_preserves_legacy_file_and_never_leaks_bytes() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("openagent-sec-failmig-{}", new_id("sec")));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let legacy = dir.join(SECRETS_FILE);
    // Base64 of "SENTINEL_BAD_DPAPI_HEADER_2026!!" (32 bytes, wrong DPAPI header).
    let sentinel_plain = "SENTINEL_BAD_DPAPI_HEADER_2026!!";
    let sentinel_b64 = "U0VOVElORUxfQkFEX0RQQVBJX0hFQURFUl8yMDI2ISE=";
    assert_eq!(
        decode_base64_strict(sentinel_b64)?,
        sentinel_plain.as_bytes()
    );
    let legacy_bytes = format!(r#"{{"dpapi":true,"payload":"{sentinel_b64}"}}"#);
    std::fs::write(&legacy, legacy_bytes.as_bytes()).map_err(|e| e.to_string())?;

    let store =
        SecretStore::open_with_service(&dir, &format!("openagent-test-{}", new_id("svc")), true);
    let warning = store.storage_warning().unwrap_or_default();
    assert!(warning.contains("Legacy provider-secrets.json"));
    assert!(!warning.contains(sentinel_plain));
    assert!(!warning.contains(sentinel_b64));
    assert_eq!(
        std::fs::read(&legacy).map_err(|e| e.to_string())?,
        legacy_bytes.as_bytes()
    );
    assert!(!dir.join(MIGRATION_BACKUP_FILE).exists());
    assert!(!dir.join(MIGRATION_MARKER_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn redact_with_values_scrubs_compound_secret_before_pattern_pass() {
    let secret = "sk-bf-abc1234567890.sigSECRET";
    let input = format!("err {secret}");
    let out = redact_with_values(&input, &[secret]);
    assert!(
        !out.contains("abc1234567890"),
        "prefix leaked in redact_with_values output: {out}"
    );
    assert!(
        !out.contains("sigSECRET"),
        "compound suffix leaked in redact_with_values output: {out}"
    );
    assert!(out.contains("[REDACTED]"));
}

#[test]
fn redact_with_values_scrubs_url_and_json_escaped_forms() {
    let secret = "my/secret+val=1234";
    let url_upper = "my%2Fsecret%2Bval%3D1234";
    let url_lower = "my%2fsecret%2bval%3d1234";
    let json_esc = r"my\/secret+val=1234";
    let input = format!("a={url_upper} b={url_lower} c={json_esc}");
    let out = redact_with_values(&input, &[secret]);
    assert!(!out.contains(url_upper), "url upper leaked: {out}");
    assert!(!out.contains(url_lower), "url lower leaked: {out}");
    assert!(!out.contains(json_esc), "json escaped leaked: {out}");
    assert!(!out.contains("secret"), "secret fragment leaked: {out}");
}

#[test]
fn redact_secrets_scrubs_basic_cookie_proxy_and_extra_query_keys() {
    let samples = [
        ("Authorization: Basic dXNlcjpzZWNyZXQ=", "dXNlcjpzZWNyZXQ="),
        (
            "Proxy-Authorization: Basic cHJveHk6cGFzcw==",
            "cHJveHk6cGFzcw==",
        ),
        (
            "Cookie: session_id=superSecretCookie99",
            "superSecretCookie99",
        ),
        (
            "Set-Cookie: session_id=respSecretCookie88",
            "respSecretCookie88",
        ),
        ("https://example.com?api_key=abc123secret", "abc123secret"),
        ("https://example.com?token=tok123secret", "tok123secret"),
        (
            "https://example.com?x=1&access_token=acc123secret",
            "acc123secret",
        ),
    ];
    for (input, secret) in samples {
        let out = redact_secrets(input);
        assert!(
            !out.contains(secret),
            "expected {secret} to be redacted in {input:?}, got {out:?}"
        );
        assert!(out.contains("[REDACTED]"), "missing marker in {out:?}");
    }
}

#[test]
fn redact_secrets_scrubs_all_multi_cookie_values_and_set_cookie() {
    let cases: &[(&str, &[&str])] = &[
        (
            "Cookie: session=abc123; csrf=secretToken999",
            &["abc123", "secretToken999"],
        ),
        (
            "Cookie: a=1; csrf=secretToken999; b=opaqueVALUE123456",
            &["secretToken999", "opaqueVALUE123456"],
        ),
        (
            "Cookie: token=short; session=anotherOpaqueToken",
            &["short", "anotherOpaqueToken"],
        ),
        (
            "cookie: s1=firstOpaque99;s2=secondOpaque88",
            &["firstOpaque99", "secondOpaque88"],
        ),
        (
            r#"{"Cookie": "a=1; csrf=jsonSecretVal77; b=secondJsonVal88"}"#,
            &["jsonSecretVal77", "secondJsonVal88"],
        ),
        (
            r#"{\"cookie\": \"a=1; csrf=escSecretVal99; b=escSecondVal00\"}"#,
            &["escSecretVal99", "escSecondVal00"],
        ),
        (
            "Cookie: a=1; csrf=lineSecretVal55\r\nX-Trace: ok",
            &["lineSecretVal55"],
        ),
        (
            r"Cookie: a=1; csrf=escLineSecret44\r\nX-Trace: ok",
            &["escLineSecret44"],
        ),
        (
            "Set-Cookie: sid=opaqueVal1; Path=/; HttpOnly; Secure; SameSite=Strict",
            &["opaqueVal1"],
        ),
        (
            r#"{"Set-Cookie": "sid=opaqueSetJson2; Path=/; HttpOnly; Secure"}"#,
            &["opaqueSetJson2"],
        ),
        (
            r#"{\"set-cookie\": \"sid=opaqueSetEsc3; Path=/; HttpOnly\"}"#,
            &["opaqueSetEsc3"],
        ),
        (
            "Set-Cookie: sid=opaqueSetTrail4; extra=opaqueExtra5; Path=/; HttpOnly",
            &["opaqueSetTrail4", "opaqueExtra5"],
        ),
    ];

    for (input, secrets) in cases {
        let out = redact_secrets(input);
        for secret in *secrets {
            assert!(
                !out.contains(secret),
                "cookie secret {secret:?} leaked in redact_secrets({input:?}) -> {out:?}"
            );
        }
        assert!(out.contains("[REDACTED]"), "missing [REDACTED] in {out:?}");

        let err = crate::gateway::client::GatewayError::connect(input);
        let disp = format!("{err}");
        let dbg = format!("{err:?}");
        let log = crate::telemetry::redact_for_log(input);
        for secret in *secrets {
            assert!(!disp.contains(secret), "Display leaked {secret:?}: {disp}");
            assert!(!dbg.contains(secret), "Debug leaked {secret:?}: {dbg}");
            assert!(
                !log.contains(secret),
                "redact_for_log leaked {secret:?}: {log}"
            );
        }
    }

    // Exact-before-pattern ordering in redact_with_values remains intact for compound secrets.
    let compound = "sk-bf-abc1234567890.cookieSig";
    let with_cookie = format!("Cookie: a=1; tok={compound}; b=otherOpaque777");
    let scrubbed = redact_with_values(&with_cookie, &[compound]);
    assert!(
        !scrubbed.contains("cookieSig"),
        "compound suffix leaked: {scrubbed}"
    );
    assert!(
        !scrubbed.contains("otherOpaque777"),
        "second cookie leaked: {scrubbed}"
    );
    assert!(scrubbed.contains("[REDACTED]"));

    // Preserve non-secret Set-Cookie attributes while redacting the cookie value.
    let set_cookie =
        redact_secrets("Set-Cookie: sid=opaqueVal1; Path=/; HttpOnly; Secure; SameSite=Strict");
    assert!(!set_cookie.contains("opaqueVal1"));
    assert!(set_cookie.contains("Path=/"));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("Secure"));
    assert!(set_cookie.contains("SameSite=Strict"));
    // Non-adjacent colon in prose must not be redacted.
    let prose = "cookie missing; reason: timeout-error";
    assert_eq!(redact_secrets(prose), prose);
    // Escaped newline tail after cookie value is preserved outside redaction.
    let esc_nl = redact_secrets(r"Cookie: a=1; csrf=escLineSecret44\r\nX-Trace: ok");
    assert!(
        esc_nl.contains(r"\r\nX-Trace: ok"),
        "lost trailing header: {esc_nl:?}"
    );
}

#[test]
fn crit4_pem_containing_literal_redacted_reports_nonzero_and_scrubs() -> Result<(), String> {
    let pem = format!(
        "{}\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw\n[REDACTED]\nAgEAAoIBAQCsecretTailBytes9999\n{}",
        "-----BEGIN RSA PRIVATE KEY-----", "-----END RSA PRIVATE KEY-----"
    );
    let outcome = protect_outbound_text(&pem, &[], false);
    match outcome {
        SecretProtectionOutcome::Scrubbed {
            text,
            redacted_count,
        } => {
            assert!(
                redacted_count >= 1,
                "CRIT-4: PEM containing literal [REDACTED] must report redacted_count >= 1, got {redacted_count}"
            );
            assert!(
                !text.contains("BEGIN RSA PRIVATE KEY"),
                "PEM header leaked: {text}"
            );
            assert!(
                !text.contains("secretTailBytes9999"),
                "PEM body leaked: {text}"
            );
            Ok(())
        }
        SecretProtectionOutcome::BlockOutbound { reason } => Err(format!(
            "unexpected BlockOutbound without crypto meta: {reason}"
        )),
    }
}

#[test]
fn short_registered_credential_protected_on_outbound_gate_without_breaking_logs()
-> Result<(), String> {
    crate::telemetry::register_redaction_value("z7q");
    crate::telemetry::register_redaction_value("k9x4");
    crate::telemetry::register_redaction_value("p5w8m");

    // Ordinary prose logs must still skip short values (< 6 chars).
    assert_eq!(
        crate::telemetry::redact_for_log("z7q k9x4 p5w8m stays readable"),
        "z7q k9x4 p5w8m stays readable"
    );

    // Non-crypto JSON body with no crypto markers still scrubs >=4 char short credential.
    let plain_body = r#"{"messages":[{"role":"user","content":"my key is p5w8m"}]}"#;
    match protect_outbound_text(plain_body, &[], true) {
        SecretProtectionOutcome::Scrubbed {
            text,
            redacted_count,
        } => {
            assert!(
                !text.contains("p5w8m") && redacted_count >= 1,
                "short credential p5w8m escaped outbound gate: {text} (count={redacted_count})"
            );
        }
        SecretProtectionOutcome::BlockOutbound { reason } => {
            return Err(format!("unexpected BlockOutbound: {reason}"));
        }
    }

    // Mixed JSON body with clean crypto meta scrubs 4-char registered secret without mutating signature.
    let mixed = r#"{"messages":[{"role":"user","content":"k9x4 k9x4z"}],"thoughtSignature":"clean-sig-value"}"#;
    match protect_outbound_text(mixed, &[], true) {
        SecretProtectionOutcome::Scrubbed {
            text,
            redacted_count,
        } => {
            assert!(
                redacted_count >= 1 && !text.contains("\"k9x4 "),
                "short credential k9x4 escaped mixed outbound gate: {text}"
            );
            assert!(
                text.contains("k9x4z"),
                "word-bounded match must not corrupt longer unrelated token k9x4z: {text}"
            );
            assert!(
                text.contains("clean-sig-value"),
                "clean crypto metadata must stay intact: {text}"
            );
        }
        SecretProtectionOutcome::BlockOutbound { reason } => {
            return Err(format!("unexpected BlockOutbound on clean sig: {reason}"));
        }
    }

    // Short 3-char credential inside crypto metadata must block outbound.
    let bad_meta_3 = r#"{"thoughtSignature":"sig with z7q inside"}"#;
    assert!(
        matches!(
            protect_outbound_text(bad_meta_3, &[], true),
            SecretProtectionOutcome::BlockOutbound { .. }
        ),
        "expected BlockOutbound for 3-char registered secret inside thoughtSignature"
    );

    // Exact 2-char extra secret inside crypto metadata must block outbound.
    let bad_meta_2 = r#"{"thoughtSignature":"q8"}"#;
    assert!(
        matches!(
            protect_outbound_text(bad_meta_2, &["q8".to_owned()], true),
            SecretProtectionOutcome::BlockOutbound { .. }
        ),
        "expected BlockOutbound for exact 2-char secret inside thoughtSignature"
    );
    Ok(())
}

#[test]
fn imp31_jwt_pgp_aws_and_image_data_url_bypasses() -> Result<(), String> {
    // 1. JWT with whitespace JSON header `{ "alg": "HS256" }` -> starts with `eyAi`.
    let jwt_ws = "eyAiYWxnIjogIkhTMjU2IiB9.eyAic3ViIjogInVzZXIiIH0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
    let out_ws = redact_secrets(&format!("tok={jwt_ws}"));
    assert!(
        !out_ws.contains("SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"),
        "JWT with leading JSON whitespace leaked: {out_ws}"
    );

    // 2. Oversized JWT payload (> 4 KiB).
    let huge_payload = format!("eyJ{}", "A".repeat(4500));
    let jwt_big = format!("eyJhbGciOiJIUzI1NiJ9.{huge_payload}.signaturePart12345");
    let out_big = redact_secrets(&jwt_big);
    assert!(
        !out_big.contains("signaturePart12345"),
        "oversized JWT leaked: len={}",
        out_big.len()
    );

    // 3. Unsigned alg:none JWT (`hdr.payload.`).
    let jwt_none = "eyJhbGciOiJub25lIn0.eyJzdWIiOiJhZG1pbiJ9.";
    let out_none = redact_secrets(&format!("auth {jwt_none} end"));
    assert!(
        !out_none.contains("eyJzdWIiOiJhZG1pbiJ9"),
        "unsigned alg:none JWT leaked: {out_none}"
    );

    // 4. PGP PRIVATE KEY BLOCK.
    let pgp = "-----BEGIN PGP PRIVATE KEY BLOCK-----\nlQOYBFtestkeydata1234567890\n-----END PGP PRIVATE KEY BLOCK-----";
    let out_pgp = redact_secrets(pgp);
    assert!(
        !out_pgp.contains("lQOYBFtestkeydata1234567890"),
        "PGP private key leaked: {out_pgp}"
    );

    // 5. Unclosed PEM exceeding MAX_PEM_BLOCK_BYTES (16 KiB) with contiguous base64 lines.
    let mut unclosed = "-----BEGIN PRIVATE KEY-----\n".to_owned();
    let line = format!("{}\n", "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw".repeat(2));
    while unclosed.len() < 18 * 1024 {
        unclosed.push_str(&line);
    }
    unclosed.push_str("TRAILINGBASE64SECRETKEYMATERIAL9999\nplain prose after blank\n");
    let out_unclosed = redact_secrets(&unclosed);
    assert!(
        !out_unclosed.contains("TRAILINGBASE64SECRETKEYMATERIAL9999"),
        "unclosed PEM tail past 16 KiB leaked"
    );

    // 6. AWS ABIA and ACCA prefixes.
    for prefix in ["AKIA", "ASIA", "ABIA", "ACCA"] {
        let key = format!("{prefix}IOSFODNN7EXAMPLE");
        let aws_scrubbed = redact_secrets(&format!("aws={key}"));
        assert!(
            !aws_scrubbed.contains(&key),
            "AWS {prefix} key leaked: {aws_scrubbed}"
        );
    }

    // 7. JSON-escaped and URL-encoded registered secrets inside data:image/...;base64,...
    let secret = "imgsec/tok+val=9999";
    let json_esc = r"imgsec\/tok+val=9999";
    let url_upper = "imgsec%2Ftok%2Bval%3D9999";
    let payload = serde_json::json!({
        "thoughtSignature": "clean-sig",
        "image": format!("data:image/png;base64,AAAA{json_esc}BBBB{url_upper}CCCC")
    })
    .to_string();
    match protect_outbound_text(&payload, &[secret.to_owned()], true) {
        SecretProtectionOutcome::Scrubbed {
            text,
            redacted_count,
        } => {
            assert!(redacted_count >= 1, "expected image data URL redaction");
            assert!(
                !text.contains("imgsec"),
                "encoded secret leaked inside image data URL: {text}"
            );
            Ok(())
        }
        SecretProtectionOutcome::BlockOutbound { reason } => {
            Err(format!("unexpected BlockOutbound: {reason}"))
        }
    }
}

#[test]
fn f_new_1_jwt_lf_and_tab_headers_redacted() {
    let lf_jwt = format!(
        "{}.{}.abcdefgh12345678",
        "ewoiYWxnIjoiSFMyNTYiLCJ0eXAiOiJKV1QifQ", "ewoic3ViIjoiMTIzNDU2Nzg5MCJ9"
    );
    let tab_jwt = format!(
        "{}.{}.abcdefgh12345678",
        "ewkiYWxnIjoiSFMyNTYiLCJ0eXAiOiJKV1QifQ", "ewkic3ViIjoiMTIzNDU2Nzg5MCJ9"
    );
    let out_lf = redact_secrets(&format!("token={lf_jwt};"));
    assert!(
        !out_lf.contains("ewoiYWxnIjoiSFMyNTYi"),
        "LF-indented JWT leaked: {out_lf}"
    );
    let out_tab = redact_secrets(&format!("token={tab_jwt};"));
    assert!(
        !out_tab.contains("ewkiYWxnIjoiSFMyNTYi"),
        "tab-indented JWT leaked: {out_tab}"
    );
}

#[test]
fn f_new_3_short_secret_preserves_json_protocol_enum_keys() -> Result<(), String> {
    let payload = serde_json::json!({
        "role": "user",
        "type": "text",
        "tool_choice": "auto",
        "finish_reason": "stop",
        "name": "tool",
        "content": "leaked user token with auto stop"
    })
    .to_string();
    let short = vec![
        "user".to_owned(),
        "auto".to_owned(),
        "stop".to_owned(),
        "tool".to_owned(),
        "text".to_owned(),
    ];
    let SecretProtectionOutcome::Scrubbed { text, .. } =
        protect_outbound_text(&payload, &short, true)
    else {
        return Err("unexpected BlockOutbound for non-crypto payload".to_owned());
    };
    let parsed: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("invalid scrubbed json: {e}"))?;
    assert_eq!(parsed["role"], "user");
    assert_eq!(parsed["type"], "text");
    assert_eq!(parsed["tool_choice"], "auto");
    assert_eq!(parsed["finish_reason"], "stop");
    assert_eq!(parsed["name"], "tool");
    let content = parsed["content"].as_str().unwrap_or_default();
    assert!(
        !content.contains("user") && !content.contains("auto") && !content.contains("stop"),
        "short secrets leaked into prose content: {content}"
    );
    Ok(())
}
