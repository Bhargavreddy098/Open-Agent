//! Bounded loopback HTTP probes for the managed Bifrost gateway.
//!
//! The native crate deliberately avoids HTTP client crates (the dependency
//! policy bans reqwest and hyper here), so this module owns a strict,
//! bounded HTTP/1.1 response parser that handles Content-Length, chunked
//! transfer encoding, trailers, malformed framing, and large catalog bodies.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::contracts::{TypedError, TypedErrorCode};
use crate::platform::gateway::GatewaySecret;

/// Probe bodies (including large provider catalogs) are capped at 4 MiB.
pub const MAX_GATEWAY_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 32 * 1024;
const MAX_RAW_RESPONSE_BYTES: usize = MAX_GATEWAY_RESPONSE_BYTES + 64 * 1024;
const MAX_HEADERS: usize = 128;
const MAX_CHUNK_LINE_BYTES: usize = 128;

#[derive(Debug)]
pub struct GatewayHttpResponse {
    pub status: u16,
    pub body: String,
}

pub(crate) fn base64_encode(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied();
        let third = chunk.get(2).copied();
        encoded.push(ALPHABET[(first >> 2) as usize] as char);
        encoded
            .push(ALPHABET[(((first & 0x03) << 4) | (second.unwrap_or(0) >> 4)) as usize] as char);
        if let Some(second) = second {
            encoded.push(
                ALPHABET[(((second & 0x0f) << 2) | (third.unwrap_or(0) >> 6)) as usize] as char,
            );
        } else {
            encoded.push('=');
        }
        if let Some(third) = third {
            encoded.push(ALPHABET[(third & 0x3f) as usize] as char);
        } else {
            encoded.push('=');
        }
    }
    encoded
}

pub async fn http_get(
    port: u16,
    path: &str,
    authorization: Option<&str>,
    timeout_duration: Duration,
) -> Result<GatewayHttpResponse, TypedError> {
    if !path.starts_with('/') || path.contains(['\r', '\n']) {
        return Err(unavailable("Managed gateway probe path is invalid"));
    }
    let address = format!("127.0.0.1:{port}");
    let authorization_header = authorization
        .map(|value| format!("Authorization: {value}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {address}\r\n{authorization_header}Accept: application/json\r\nConnection: close\r\n\r\n"
    );

    let raw_response = tokio::time::timeout(timeout_duration, async {
        let mut stream = TcpStream::connect(&address).await.map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayUnavailable,
                format!("Failed to connect to managed gateway at {address}: {error}"),
            )
        })?;
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|error| {
                TypedError::new(
                    TypedErrorCode::GatewayUnavailable,
                    format!("Failed to send managed gateway probe for {path}: {error}"),
                )
            })?;

        let mut buffer = Vec::with_capacity(2048);
        let mut chunk = [0_u8; 8192];
        loop {
            let read = stream.read(&mut chunk).await.map_err(|error| {
                TypedError::new(
                    TypedErrorCode::GatewayUnavailable,
                    format!("Failed to read managed gateway probe for {path}: {error}"),
                )
            })?;
            if read == 0 {
                break;
            }
            if buffer.len().saturating_add(read) > MAX_RAW_RESPONSE_BYTES {
                return Err(unavailable(
                    "Managed gateway response exceeded the probe size limit",
                ));
            }
            buffer.extend_from_slice(&chunk[..read]);
        }
        Ok::<Vec<u8>, TypedError>(buffer)
    })
    .await
    .map_err(|_| {
        TypedError::new(
            TypedErrorCode::GatewayUnavailable,
            format!("Timed out waiting for managed gateway probe {path}"),
        )
    })??;

    parse_http_response(&raw_response, path)
}

fn parse_http_response(raw: &[u8], path: &str) -> Result<GatewayHttpResponse, TypedError> {
    let (header_bytes, body_bytes) = split_headers(raw, path)?;
    let header_text = std::str::from_utf8(header_bytes).map_err(|_| {
        unavailable(format!(
            "Malformed HTTP headers from managed gateway for {path}"
        ))
    })?;
    let mut lines = header_text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line));
    let status_line = lines
        .next()
        .ok_or_else(|| unavailable(format!("Missing HTTP status line for {path}")))?;
    let status = parse_status_line(status_line, path)?;

    let mut content_length: Option<u64> = None;
    let mut transfer_encoding: Vec<String> = Vec::new();
    let mut header_count = 0_usize;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        header_count += 1;
        if header_count > MAX_HEADERS || line.starts_with([' ', '\t']) {
            return Err(unavailable(format!(
                "Malformed HTTP header framing from managed gateway for {path}"
            )));
        }
        let (name, value) = line.split_once(':').ok_or_else(|| {
            unavailable(format!(
                "Malformed HTTP header from managed gateway for {path}"
            ))
        })?;
        if !is_header_name(name) || !is_header_value(value) {
            return Err(unavailable(format!(
                "Malformed HTTP header from managed gateway for {path}"
            )));
        }
        let normalized_name = name.to_ascii_lowercase();
        let trimmed_value = value.trim_matches([' ', '\t']);
        if normalized_name == "content-length" {
            let parsed = trimmed_value.parse::<u64>().map_err(|_| {
                unavailable(format!(
                    "Invalid Content-Length from managed gateway for {path}"
                ))
            })?;
            if let Some(existing) = content_length
                && existing != parsed
            {
                return Err(unavailable(format!(
                    "Conflicting Content-Length headers from managed gateway for {path}"
                )));
            }
            content_length = Some(parsed);
        } else if normalized_name == "transfer-encoding" {
            transfer_encoding.extend(
                trimmed_value
                    .split(',')
                    .map(|value| value.trim().to_ascii_lowercase())
                    .filter(|value| !value.is_empty()),
            );
        }
    }

    let decoded_body = if !transfer_encoding.is_empty() {
        if content_length.is_some() {
            return Err(unavailable(format!(
                "Ambiguous HTTP framing from managed gateway for {path}"
            )));
        }
        if transfer_encoding != ["chunked"] {
            return Err(unavailable(format!(
                "Unsupported Transfer-Encoding from managed gateway for {path}"
            )));
        }
        decode_chunked_body(body_bytes, path)?
    } else if let Some(expected_length) = content_length {
        let expected = usize::try_from(expected_length).map_err(|_| {
            unavailable(format!(
                "Managed gateway response exceeded the probe size limit for {path}"
            ))
        })?;
        if expected > MAX_GATEWAY_RESPONSE_BYTES {
            return Err(unavailable(format!(
                "Managed gateway response exceeded the probe size limit for {path}"
            )));
        }
        if body_bytes.len() != expected {
            return Err(unavailable(format!(
                "Managed gateway response body length did not match Content-Length for {path}"
            )));
        }
        body_bytes.to_vec()
    } else {
        if body_bytes.len() > MAX_GATEWAY_RESPONSE_BYTES {
            return Err(unavailable(format!(
                "Managed gateway response exceeded the probe size limit for {path}"
            )));
        }
        body_bytes.to_vec()
    };

    let body = String::from_utf8(decoded_body).map_err(|_| {
        unavailable(format!(
            "Managed gateway returned a non-UTF8 response body for {path}"
        ))
    })?;
    Ok(GatewayHttpResponse { status, body })
}

fn split_headers<'a>(raw: &'a [u8], path: &str) -> Result<(&'a [u8], &'a [u8]), TypedError> {
    if let Some(index) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
        if index > MAX_HEADER_BYTES {
            return Err(unavailable(format!(
                "Managed gateway response headers exceeded the probe limit for {path}"
            )));
        }
        return Ok((&raw[..index], &raw[index + 4..]));
    }
    if let Some(index) = raw.windows(2).position(|window| window == b"\n\n") {
        if index > MAX_HEADER_BYTES {
            return Err(unavailable(format!(
                "Managed gateway response headers exceeded the probe limit for {path}"
            )));
        }
        return Ok((&raw[..index], &raw[index + 2..]));
    }
    Err(unavailable(format!(
        "Malformed HTTP response from managed gateway for {path}"
    )))
}

fn parse_status_line(line: &str, path: &str) -> Result<u16, TypedError> {
    if line.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return Err(unavailable(format!(
            "Malformed HTTP status line for {path}"
        )));
    }
    let mut parts = line.split_ascii_whitespace();
    let version = parts
        .next()
        .ok_or_else(|| unavailable(format!("Missing HTTP version for {path}")))?;
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(unavailable(format!("Unsupported HTTP version for {path}")));
    }
    let code = parts
        .next()
        .ok_or_else(|| unavailable(format!("Missing HTTP status code for {path}")))?;
    if code.len() != 3 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(unavailable(format!("Invalid HTTP status code for {path}")));
    }
    code.parse::<u16>()
        .map_err(|_| unavailable(format!("Invalid HTTP status code for {path}")))
}

fn is_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn is_header_value(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte))
}

fn decode_chunked_body(body: &[u8], path: &str) -> Result<Vec<u8>, TypedError> {
    let mut decoded = Vec::new();
    let mut index = 0_usize;
    loop {
        let line_end = find_crlf(body, index).ok_or_else(|| {
            unavailable(format!(
                "Malformed chunked response from managed gateway for {path}"
            ))
        })?;
        if line_end - index > MAX_CHUNK_LINE_BYTES {
            return Err(unavailable(format!(
                "Chunk header exceeded the probe limit for {path}"
            )));
        }
        let line = std::str::from_utf8(&body[index..line_end]).map_err(|_| {
            unavailable(format!(
                "Malformed chunk size from managed gateway for {path}"
            ))
        })?;
        let size_text = line.split(';').next().unwrap_or("").trim();
        if size_text.is_empty()
            || size_text.len() > 16
            || !size_text.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(unavailable(format!(
                "Malformed chunk size from managed gateway for {path}"
            )));
        }
        let size = usize::from_str_radix(size_text, 16).map_err(|_| {
            unavailable(format!(
                "Malformed chunk size from managed gateway for {path}"
            ))
        })?;
        index = line_end + 2;
        if size == 0 {
            index = consume_trailers(body, index, path)?;
            if index != body.len() {
                return Err(unavailable(format!(
                    "Unexpected trailing data after chunked response for {path}"
                )));
            }
            break;
        }
        if decoded.len().saturating_add(size) > MAX_GATEWAY_RESPONSE_BYTES {
            return Err(unavailable(format!(
                "Managed gateway response exceeded the probe size limit for {path}"
            )));
        }
        let data_end = index.checked_add(size).ok_or_else(|| {
            unavailable(format!(
                "Malformed chunk size from managed gateway for {path}"
            ))
        })?;
        let chunk_end = data_end.checked_add(2).ok_or_else(|| {
            unavailable(format!(
                "Malformed chunked response from managed gateway for {path}"
            ))
        })?;
        if chunk_end > body.len() || &body[data_end..chunk_end] != b"\r\n" {
            return Err(unavailable(format!(
                "Truncated chunked response from managed gateway for {path}"
            )));
        }
        decoded.extend_from_slice(&body[index..data_end]);
        index = chunk_end;
    }
    Ok(decoded)
}

fn find_crlf(bytes: &[u8], from: usize) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(2)
        .position(|window| window == b"\r\n")
        .map(|offset| from + offset)
}

fn consume_trailers(body: &[u8], mut index: usize, path: &str) -> Result<usize, TypedError> {
    let trailer_start = index;
    let mut lines = 0_usize;
    loop {
        let line_end = find_crlf(body, index).ok_or_else(|| {
            unavailable(format!(
                "Malformed chunk trailers from managed gateway for {path}"
            ))
        })?;
        if line_end - trailer_start > MAX_HEADER_BYTES || lines > MAX_HEADERS {
            return Err(unavailable(format!(
                "Chunk trailers exceeded the probe limit for {path}"
            )));
        }
        let line = &body[index..line_end];
        index = line_end + 2;
        if line.is_empty() {
            return Ok(index);
        }
        lines += 1;
    }
}

fn unavailable(message: impl Into<String>) -> TypedError {
    TypedError::new(TypedErrorCode::GatewayUnavailable, message)
}

/// Confirms the managed gateway inference listener is reachable.
///
/// Bifrost protects `/v1/models` with virtual-key auth, so an unauthenticated
/// request is expected to return 401 or 403. A 200 is accepted when inference
/// auth is disabled; any other status means the inference route is unavailable.
pub async fn probe_gateway_inference(
    port: u16,
    health_timeout: Duration,
) -> Result<(), TypedError> {
    let response = http_get(port, "/v1/models", None, health_timeout).await?;
    match response.status {
        200 | 401 | 403 => Ok(()),
        status => Err(unavailable(format!(
            "Managed gateway inference probe returned HTTP {status}"
        ))),
    }
}

/// Runs the complete readiness probe for a managed gateway: health, version,
/// authenticated management access, then inference listener reachability.
pub async fn probe_gateway_ready(
    port: u16,
    management_username: &GatewaySecret,
    management_password: &GatewaySecret,
    expected_version: &str,
    health_timeout: Duration,
) -> Result<String, TypedError> {
    let version = probe_gateway(
        port,
        management_username,
        management_password,
        expected_version,
        health_timeout,
    )
    .await?;
    probe_gateway_inference(port, health_timeout).await?;
    Ok(version)
}

pub async fn probe_gateway(
    port: u16,
    management_username: &GatewaySecret,
    management_password: &GatewaySecret,
    expected_version: &str,
    health_timeout: Duration,
) -> Result<String, TypedError> {
    let health = http_get(port, "/health", None, health_timeout).await?;
    if health.status != 200 {
        return Err(unavailable(format!(
            "Managed gateway health probe returned HTTP {}",
            health.status
        )));
    }
    let health_payload: serde_json::Value =
        serde_json::from_str(health.body.trim()).map_err(|error| {
            unavailable(format!(
                "Managed gateway returned invalid health JSON: {error}"
            ))
        })?;
    if health_payload
        .get("status")
        .and_then(serde_json::Value::as_str)
        != Some("ok")
    {
        return Err(unavailable(
            "Managed gateway health probe did not report ok",
        ));
    }

    let version_response = http_get(port, "/api/version", None, health_timeout).await?;
    if version_response.status != 200 {
        return Err(unavailable(format!(
            "Managed gateway version probe returned HTTP {}",
            version_response.status
        )));
    }
    let version = parse_gateway_version(&version_response.body)?;
    if version != expected_version {
        return Err(TypedError::new(
            TypedErrorCode::GatewayVersionMismatch,
            format!("Managed gateway reported version '{version}', expected '{expected_version}'"),
        ));
    }

    let credentials = format!(
        "{}:{}",
        management_username.expose(),
        management_password.expose()
    );
    let authorization = format!("Basic {}", base64_encode(credentials.as_bytes()));
    let providers = http_get(port, "/api/providers", Some(&authorization), health_timeout).await?;
    match providers.status {
        200 => Ok(version),
        401 | 403 => Err(TypedError::new(
            TypedErrorCode::GatewayAuthFailed,
            "Managed gateway rejected the configured management credentials",
        )),
        status => Err(unavailable(format!(
            "Managed gateway management probe returned HTTP {status}"
        ))),
    }
}

pub fn parse_gateway_version(body: &str) -> Result<String, TypedError> {
    let parsed: serde_json::Value = serde_json::from_str(body.trim()).map_err(|error| {
        unavailable(format!(
            "Managed gateway returned invalid version JSON: {error}"
        ))
    })?;
    let version = match &parsed {
        serde_json::Value::String(value) => Some(value.trim()),
        serde_json::Value::Object(map) => map
            .get("version")
            .and_then(serde_json::Value::as_str)
            .map(str::trim),
        _ => None,
    }
    .filter(|value| !value.is_empty())
    .ok_or_else(|| unavailable("Managed gateway returned an invalid version payload"))?;
    Ok(version.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{
        GatewaySecret, MAX_GATEWAY_RESPONSE_BYTES, base64_encode, parse_gateway_version,
        parse_http_response, probe_gateway,
    };
    use crate::contracts::TypedErrorCode;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn base64_encodes_basic_credentials() {
        assert_eq!(base64_encode(b"admin:secret"), "YWRtaW46c2VjcmV0");
        assert_eq!(base64_encode(b"a"), "YQ==");
        assert_eq!(base64_encode(b"ab"), "YWI=");
    }

    #[test]
    fn parses_supported_version_payload_shapes() {
        assert_eq!(
            parse_gateway_version(r#""v2.6.0""#).expect("string version"),
            "v2.6.0"
        );
        assert_eq!(
            parse_gateway_version(r#"{"version":"v2.6.0"}"#).expect("object version"),
            "v2.6.0"
        );
    }

    #[test]
    fn parses_content_length_and_chunked_responses() {
        let content_length = parse_http_response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
            "/health",
        )
        .expect("content length response");
        assert_eq!(content_length.status, 200);
        assert_eq!(content_length.body, "hello");

        let chunked = parse_http_response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4;ext=1\r\nWiki\r\n5\r\npedia\r\n0\r\nX-Trailer: yes\r\n\r\n",
            "/api/providers",
        )
        .expect("chunked response");
        assert_eq!(chunked.body, "Wikipedia");

        let split_te = parse_http_response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, chunked\r\n\r\n2\r\nok\r\n0\r\n\r\n",
            "/api/providers",
        );
        assert_eq!(
            split_te.expect_err("unsupported encoding").code,
            TypedErrorCode::GatewayUnavailable
        );
    }

    #[test]
    fn rejects_malformed_or_oversized_responses() {
        let oversized_header = format!(
            "HTTP/1.1 200 OK\r\nX-Pad: {}\r\n\r\n",
            "a".repeat(40 * 1024)
        );
        let oversized_length = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            MAX_GATEWAY_RESPONSE_BYTES + 1
        );
        let cases: Vec<Vec<u8>> = vec![
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n".to_vec(),
            b"garbage\r\n\r\n".to_vec(),
            b"HTTP/1.1 20 OK\r\n\r\n".to_vec(),
            b"HTTP/2 200 OK\r\n\r\n".to_vec(),
            b"HTTP/1.1 200 OK\r\nBad Header\r\n\r\n".to_vec(),
            b"HTTP/1.1 200 OK\r\nX-Test: a\r\n folded\r\n\r\n".to_vec(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 3\r\n\r\naaa".to_vec(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n0\r\n\r\n"
                .to_vec(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\nabc".to_vec(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nabc\r\n".to_vec(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nabc\r\n".to_vec(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\ntrailing".to_vec(),
            oversized_header.into_bytes(),
            oversized_length.into_bytes(),
        ];
        for raw in cases {
            let error =
                parse_http_response(&raw, "/probe").expect_err("malformed response must fail");
            assert_eq!(error.code, TypedErrorCode::GatewayUnavailable);
        }
    }

    async fn spawn_http_fixture(responses: Vec<Vec<u8>>) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind fixture");
        let port = listener.local_addr().expect("fixture addr").port();
        tokio::spawn(async move {
            for response in responses {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let mut request = vec![0_u8; 4096];
                let _ = stream.read(&mut request).await;
                let _ = stream.write_all(&response).await;
                let _ = stream.shutdown().await;
            }
        });
        port
    }

    fn chunked_response(body: &[u8]) -> Vec<u8> {
        let mut response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for chunk in body.chunks(63 * 1024) {
            response.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
            response.extend_from_slice(chunk);
            response.extend_from_slice(b"\r\n");
        }
        response.extend_from_slice(b"0\r\n\r\n");
        response
    }

    #[tokio::test]
    async fn probe_handles_large_chunked_catalog_and_auth_failure() {
        let large_catalog = vec![b'x'; 2 * 1024 * 1024];
        let port = spawn_http_fixture(vec![
            b"HTTP/1.1 200 OK\r\nContent-Length: 22\r\n\r\n{\"status\":\"ok\",\"db\":1}".to_vec(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n\"v2.6.0\"".to_vec(),
            chunked_response(&large_catalog),
        ])
        .await;
        let username = GatewaySecret::new("admin");
        let password = GatewaySecret::new("password");
        let version = probe_gateway(port, &username, &password, "v2.6.0", Duration::from_secs(2))
            .await
            .expect("large chunked catalog accepted");
        assert_eq!(version, "v2.6.0");

        let auth_port = spawn_http_fixture(vec![
            b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\n\r\n{\"status\":\"ok\"}".to_vec(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n\"v2.6.0\"".to_vec(),
            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_vec(),
        ])
        .await;
        let auth_error = probe_gateway(
            auth_port,
            &username,
            &password,
            "v2.6.0",
            Duration::from_secs(2),
        )
        .await
        .expect_err("401 is auth failure");
        assert_eq!(auth_error.code, TypedErrorCode::GatewayAuthFailed);
    }

    #[tokio::test]
    async fn inference_probe_accepts_auth_challenge_and_rejects_missing_route() {
        let protected_port = spawn_http_fixture(vec![
            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_vec(),
        ])
        .await;
        super::probe_gateway_inference(protected_port, Duration::from_secs(2))
            .await
            .expect("401 virtual-key challenge means inference is reachable");

        let missing_port = spawn_http_fixture(vec![
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
        ])
        .await;
        let error = super::probe_gateway_inference(missing_port, Duration::from_secs(2))
            .await
            .expect_err("missing inference route must fail");
        assert_eq!(error.code, TypedErrorCode::GatewayUnavailable);
    }

    #[tokio::test]
    async fn probe_rejects_ambiguous_framing_and_version_mismatch() {
        let malformed_port = spawn_http_fixture(vec![
            b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\n\r\n{\"status\":\"ok\"}".to_vec(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n\"v2.6.0\"".to_vec(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 1\r\n\r\n0\r\n\r\n"
                .to_vec(),
        ])
        .await;
        let username = GatewaySecret::new("admin");
        let password = GatewaySecret::new("password");
        let malformed = probe_gateway(
            malformed_port,
            &username,
            &password,
            "v2.6.0",
            Duration::from_secs(2),
        )
        .await
        .expect_err("ambiguous framing fails");
        assert_eq!(malformed.code, TypedErrorCode::GatewayUnavailable);

        let mismatch_port = spawn_http_fixture(vec![
            b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\n\r\n{\"status\":\"ok\"}".to_vec(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n\"v2.5.0\"".to_vec(),
        ])
        .await;
        let mismatch = probe_gateway(
            mismatch_port,
            &username,
            &password,
            "v2.6.0",
            Duration::from_secs(2),
        )
        .await
        .expect_err("version mismatch fails");
        assert_eq!(mismatch.code, TypedErrorCode::GatewayVersionMismatch);
    }
}
