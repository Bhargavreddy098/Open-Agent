//! Provider connection contract tests: list, connect, rotate, disconnect,
//! recover, models, and the write-outcome safety rule.
//!
//! Each test binds a real loopback listener in-process; no child process is
//! spawned.

use openagent_native::contracts::{
    ConnectionInput, ProviderConnection, ProviderConnectionsResponse, SidecarConnection,
    TypedError, is_valid_custom_base_url,
};
use openagent_native::transport::{
    ConnectionProvider, TransportErrorCode, connect_provider, delete_connection,
    disconnect_connection, fetch_connections, fetch_models, recover_connection, rotate_connection,
    validate_connections,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct FixedConnection {
    connection: SidecarConnection,
}

impl ConnectionProvider for FixedConnection {
    fn current_connection(&self) -> Result<SidecarConnection, TypedError> {
        Ok(self.connection.clone())
    }
}

/// Starts a listener that answers each accepted request with the next scripted
/// response and records the request line + body it saw.
async fn serve_scripted(
    responses: Vec<String>,
) -> (String, tokio::sync::oneshot::Receiver<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let (seen_tx, seen_rx) = tokio::sync::oneshot::channel();

    tokio::spawn(async move {
        let mut seen = Vec::new();
        for response in responses {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buffer = [0_u8; 8192];
            let read = stream.read(&mut buffer).await.unwrap_or(0);
            seen.push(String::from_utf8_lossy(&buffer[..read]).to_string());
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
        let _ = seen_tx.send(seen);
    });

    (format!("http://127.0.0.1:{port}"), seen_rx)
}

fn json_response(status: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
}

fn connection_body() -> &'static str {
    r#"{"id":"11111111-1111-1111-1111-111111111111","providerId":"openai","displayName":"OpenAI","kind":"builtin","status":"connected","modelIds":["gpt-4o-mini"]}"#
}

#[test]
fn lists_connections_and_validates_them() {
    let rt = runtime();
    rt.block_on(async {
        let (base_url, _seen) = serve_scripted(vec![json_response(
            200,
            &format!(r#"{{"connections":[{}]}}"#, connection_body()),
        )])
        .await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token".to_owned(),
            },
        };

        let rows = fetch_connections(&provider)
            .await
            .expect("connections load");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider_id, "openai");
        assert_eq!(rows[0].status, "connected");
        assert_eq!(rows[0].model_ids, vec!["gpt-4o-mini".to_owned()]);
    });
}

#[test]
fn rejects_an_invalid_connection_payload() {
    let cases = [
        (
            "bad provider id",
            r#"{"connections":[{"id":"1","providerId":"Open AI","displayName":"X","kind":"builtin","status":"connected","modelIds":[]}]}"#,
        ),
        (
            "empty name",
            r#"{"connections":[{"id":"1","providerId":"openai","displayName":"  ","kind":"builtin","status":"connected","modelIds":[]}]}"#,
        ),
        (
            "unknown status",
            r#"{"connections":[{"id":"1","providerId":"openai","displayName":"X","kind":"builtin","status":"weird","modelIds":[]}]}"#,
        ),
    ];
    for (label, body) in cases {
        let parsed: ProviderConnectionsResponse = serde_json::from_str(body).expect("shape parses");
        let error = validate_connections(parsed).expect_err(label);
        assert_eq!(error.code, TransportErrorCode::InvalidPayload, "{label}");
    }
}

#[test]
fn connects_a_provider_with_a_post_body() {
    let rt = runtime();
    rt.block_on(async {
        let (base_url, seen) = serve_scripted(vec![json_response(201, connection_body())]).await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token".to_owned(),
            },
        };

        let input = ConnectionInput {
            provider_id: "openai".to_owned(),
            display_name: "OpenAI".to_owned(),
            api_key: "sk-test-not-a-real-key".to_owned(),
            base_url: None,
            custom_base_provider: None,
        };
        let created = connect_provider(&provider, &input)
            .await
            .expect("connect succeeds");
        assert_eq!(created.provider_id, "openai");

        let requests = seen.await.expect("request log");
        assert!(requests[0].starts_with("POST /v1/provider-connections HTTP/1.1"));
        assert!(requests[0].contains("\"providerId\":\"openai\""));
        assert!(requests[0].contains("\"apiKey\":\"sk-test-not-a-real-key\""));
    });
}

#[test]
fn rotates_a_key_and_disconnects() {
    let rt = runtime();
    rt.block_on(async {
        let (base_url, seen) = serve_scripted(vec![
            json_response(200, connection_body()),
            json_response(200, connection_body()),
        ])
        .await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token".to_owned(),
            },
        };

        let id = "11111111-1111-1111-1111-111111111111";
        rotate_connection(&provider, id, "sk-new-key")
            .await
            .expect("rotate succeeds");
        disconnect_connection(&provider, id)
            .await
            .expect("disconnect succeeds");

        let requests = seen.await.expect("request log");
        assert!(requests[0].starts_with(&format!(
            "POST /v1/provider-connections/{id}/rotate HTTP/1.1"
        )));
        assert!(requests[0].contains("\"apiKey\":\"sk-new-key\""));
        assert!(requests[1].starts_with(&format!("DELETE /v1/provider-connections/{id} HTTP/1.1")));
    });
}

#[test]
fn recovers_a_connection() {
    let rt = runtime();
    rt.block_on(async {
        let (base_url, seen) = serve_scripted(vec![json_response(200, connection_body())]).await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token".to_owned(),
            },
        };
        let id = "11111111-1111-1111-1111-111111111111";
        recover_connection(&provider, id)
            .await
            .expect("recover succeeds");

        let requests = seen.await.expect("request log");
        assert!(requests[0].starts_with(&format!(
            "POST /v1/provider-connections/{id}/recover HTTP/1.1"
        )));
    });
}

#[test]
fn deletes_a_connection() {
    let rt = runtime();
    rt.block_on(async {
        let (base_url, seen) = serve_scripted(vec![json_response(200, connection_body())]).await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token".to_owned(),
            },
        };
        let id = "11111111-1111-1111-1111-111111111111";
        delete_connection(&provider, id)
            .await
            .expect("delete succeeds");

        let requests = seen.await.expect("request log");
        assert!(requests[0].starts_with(&format!(
            "POST /v1/provider-connections/{id}/delete HTTP/1.1"
        )));
    });
}

#[test]
fn fetches_models_and_can_refresh() {
    let rt = runtime();
    rt.block_on(async {
        let body = r#"{"providerId":"11111111-1111-1111-1111-111111111111","models":[{"id":"gpt-4o-mini","provider":"11111111-1111-1111-1111-111111111111","kind":"language"}],"source":"cache","stale":false,"fetchedAt":1700000000000}"#;
        let (base_url, seen) =
            serve_scripted(vec![json_response(200, body), json_response(200, body)]).await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token".to_owned(),
            },
        };
        let id = "11111111-1111-1111-1111-111111111111";

        let cached = fetch_models(&provider, id, false).await.expect("cached models");
        assert_eq!(cached.models.len(), 1);
        assert_eq!(cached.source, "cache");

        let refreshed = fetch_models(&provider, id, true).await.expect("refreshed models");
        assert_eq!(refreshed.models[0].id, "gpt-4o-mini");

        let requests = seen.await.expect("request log");
        assert!(requests[0].starts_with(&format!("GET /v1/provider-connections/{id}/models HTTP/1.1")));
        assert!(requests[1].starts_with(&format!("POST /v1/provider-connections/{id}/models/refresh HTTP/1.1")));
    });
}

#[test]
fn a_write_whose_connection_drops_reports_unknown_outcome() {
    let rt = runtime();
    rt.block_on(async {
        // Bind then drop so the port is closed before the write is sent.
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);

        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url: format!("http://127.0.0.1:{port}"),
                token: "session-token".to_owned(),
            },
        };
        let input = ConnectionInput {
            provider_id: "openai".to_owned(),
            display_name: "OpenAI".to_owned(),
            api_key: "sk-test".to_owned(),
            base_url: None,
            custom_base_provider: None,
        };

        let error = connect_provider(&provider, &input)
            .await
            .expect_err("write fails");
        assert_eq!(error.code, TransportErrorCode::UnknownOutcome);
        assert!(error.message.contains("Reload providers before retrying"));
    });
}

#[test]
fn a_connection_conflict_maps_to_a_typed_http_error() {
    let rt = runtime();
    rt.block_on(async {
        let body = r#"{"error":{"code":"CONNECTION_CONFLICT","message":"Connection already exists or is busy"}}"#;
        let (base_url, _seen) = serve_scripted(vec![json_response(409, body)]).await;
        let provider = FixedConnection {
            connection: SidecarConnection {
                base_url,
                token: "session-token".to_owned(),
            },
        };
        let input = ConnectionInput {
            provider_id: "openai".to_owned(),
            display_name: "OpenAI".to_owned(),
            api_key: "sk-test".to_owned(),
            base_url: None,
            custom_base_provider: None,
        };

        let error = connect_provider(&provider, &input)
            .await
            .expect_err("conflict is an error");
        assert_eq!(error.code, TransportErrorCode::Http);
        assert_eq!(error.status, Some(409));
        assert!(error.message.contains("CONNECTION_CONFLICT"));
    });
}

#[test]
fn custom_base_url_accepts_provider_origins_and_path_prefixes() {
    for valid in [
        "https://api.tokenrouter.com",
        "https://api.tokenrouter.com/",
        "https://api.tokenrouter.com/v1",
        "https://gateway.example.com/openai",
        "https://gateway.example.com/proxy/v2/",
        "https://8.8.8.8",
        "https://[2606:4700:4700::1111]",
    ] {
        assert!(is_valid_custom_base_url(valid), "expected valid: {valid}");
    }
}

#[test]
fn custom_base_url_rejects_prohibited_components_and_destinations() {
    for invalid in [
        "",
        "not-a-url",
        "http://api.tokenrouter.com",
        "ftp://api.tokenrouter.com",
        "https://user:password@api.tokenrouter.com",
        "https://api.tokenrouter.com?token=secret",
        "https://api.tokenrouter.com#fragment",
        "https://api.tokenrouter.com:badport",
        "https://",
        "https://.example.com",
        "https://exa_mple.com",
        "https://localhost",
        "https://api.localhost",
        "https://host.docker.internal",
        "https://metadata.google.internal",
        "https://printer.local",
        "https://intranet",
        "https://127.0.0.1",
        "https://10.0.0.1",
        "https://172.16.0.1",
        "https://192.168.1.1",
        "https://169.254.169.254",
        "https://100.100.100.200",
        "https://0.0.0.0",
        "https://[::1]",
        "https://[::ffff:127.0.0.1]",
        "https://[fd00:ec2::254]",
        "https://[fe80::1]",
        "https://[2001:db8::1]",
        "https://api.tokenrouter.com /v1",
    ] {
        assert!(
            !is_valid_custom_base_url(invalid),
            "expected invalid: {invalid}"
        );
    }
}

#[test]
fn a_connection_row_round_trips_through_the_contract() {
    let row: ProviderConnection = serde_json::from_str(connection_body()).expect("parse");
    let json = serde_json::to_string(&row).expect("serialize");
    assert!(json.contains("\"providerId\":\"openai\""));
    assert!(json.contains("\"modelIds\""));
}
