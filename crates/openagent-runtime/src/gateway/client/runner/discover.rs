//! Discovery and health-probe async task runners backing [`super::super::GatewayClient`].

use super::super::ProbeOutcome;
use super::super::admission::QueueTicket;
use super::super::error::GatewayError;
use super::super::http::{
    ResponseStatusClass, classify_response_status, read_bounded_body, read_truncated_error_body,
    send_with_deadlines, try_apply_auth_async,
};
use super::super::request::{Credential, DiscoveryRequest};
use super::emit::read_error_or_cancel;
use super::{ResolvedDeadlines, TaskContext, acquire_admission};
use crate::gateway::discovery::{MAX_DISCOVERY_BODY_BYTES, MAX_HEALTH_BODY_BYTES};
use crate::gateway::handle::ProbeStatus;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{AuthHeaderMode, ModelConfig};
use serde_json::Value;
use std::collections::BTreeSet;
use tracing::Instrument as _;

const MAX_READINESS_BODY_BYTES: usize = 64 * 1024;
#[allow(clippy::cast_possible_truncation)]
const MAX_LIVENESS_BODY_BYTES: usize = MAX_HEALTH_BODY_BYTES as usize;

pub(in crate::gateway::client) async fn run_probe(
    ctx: TaskContext,
    queue_ticket: QueueTicket,
    url: String,
) -> Result<ProbeOutcome, GatewayError> {
    let deadlines = ResolvedDeadlines::from_limits(&ctx.limits);
    let _permit = acquire_admission(&ctx, queue_ticket, None).await?;
    let overall = deadlines.start_overall();
    // `probe` deliberately never attaches credentials (D7 liveness invariant).
    let no_cred = Credential::None;
    let mut resp = send_with_deadlines(
        ctx.http.get(&url),
        deadlines.first_byte,
        overall,
        &ctx.req_cancel,
        &ctx.rt_cancel,
        &no_cred,
    )
    .await?;

    let status = resp.status();
    match classify_response_status(status) {
        ResponseStatusClass::Ok => {
            let _ = read_bounded_body(
                &mut resp,
                MAX_LIVENESS_BODY_BYTES,
                deadlines.idle,
                overall,
                &ctx.req_cancel,
                &ctx.rt_cancel,
                &no_cred,
            )
            .await?;
            Ok(ProbeOutcome::Healthy {
                status: status.as_u16(),
            })
        }
        ResponseStatusClass::Redirect(code) => Err(GatewayError::Redirect(code)),
        ResponseStatusClass::Error(code) if matches!(code.as_u16(), 404 | 405) => {
            Ok(ProbeOutcome::Unsupported {
                status: code.as_u16(),
            })
        }
        ResponseStatusClass::Error(code) => {
            let retry_after_raw = super::super::error::extract_retry_after_raw(resp.headers());
            let excerpt = read_truncated_error_body(
                &mut resp,
                MAX_LIVENESS_BODY_BYTES,
                deadlines.idle,
                overall,
                &ctx.req_cancel,
                &ctx.rt_cancel,
                &no_cred,
            )
            .await?;
            Err(GatewayError::status_with_credential_and_retry_after(
                code,
                &excerpt,
                None,
                retry_after_raw,
            ))
        }
    }
}

pub(in crate::gateway::client) async fn run_readiness_probe(
    ctx: TaskContext,
    queue_ticket: QueueTicket,
    url: String,
    base_url: String,
    auth_mode: AuthHeaderMode,
    credential: Credential,
) -> Result<ProbeStatus, GatewayError> {
    let deadlines = ResolvedDeadlines::from_limits(&ctx.limits);
    let _permit = acquire_admission(&ctx, queue_ticket, None).await?;
    let overall = deadlines.start_overall();
    let builder = try_apply_auth_async(ctx.http.get(&url), &credential, auth_mode, &base_url)?;
    let mut resp = send_with_deadlines(
        builder,
        deadlines.first_byte,
        overall,
        &ctx.req_cancel,
        &ctx.rt_cancel,
        &credential,
    )
    .await?;

    let status = resp.status();
    match classify_response_status(status) {
        ResponseStatusClass::Ok => {
            let bytes = read_bounded_body(
                &mut resp,
                MAX_READINESS_BODY_BYTES,
                deadlines.idle,
                overall,
                &ctx.req_cancel,
                &ctx.rt_cancel,
                &credential,
            )
            .await?;
            if bytes.len() > ctx.limits.decoder.max_temp_json_bytes {
                return Err(GatewayError::from_decode_error(
                    crate::gateway::limits::DecodeError::LimitExceeded {
                        limit: "max_temp_json_bytes",
                        max: ctx.limits.decoder.max_temp_json_bytes,
                    },
                    credential.expose_secret(),
                ));
            }
            let payload: Value = serde_json::from_slice(&bytes).map_err(|err| {
                GatewayError::protocol_with_credential(
                    &format!("invalid readiness JSON payload: {err}"),
                    credential.expose_secret(),
                )
            })?;
            let available = payload
                .pointer("/gateway/available")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let message = payload
                .pointer("/gateway/message")
                .and_then(Value::as_str)
                .map(|msg| crate::gateway::client::http::scrub_with_credential(msg, &credential));
            Ok(ProbeStatus {
                available,
                status_code: Some(status.as_u16()),
                message,
            })
        }
        ResponseStatusClass::Redirect(code) => Err(GatewayError::Redirect(code)),
        ResponseStatusClass::Error(code) if matches!(code.as_u16(), 401 | 403) => {
            Err(read_error_or_cancel(
                &ctx,
                &mut resp,
                code,
                &deadlines,
                overall,
                &credential,
                None,
            )
            .await)
        }
        ResponseStatusClass::Error(code) => Ok(ProbeStatus {
            available: false,
            status_code: Some(code.as_u16()),
            message: Some(format!("HTTP {code}")),
        }),
    }
}

pub(in crate::gateway::client) async fn run_discover(
    ctx: TaskContext,
    queue_ticket: QueueTicket,
    req: DiscoveryRequest,
    url: String,
    extra_headers: Vec<(String, String)>,
) -> Result<Vec<ModelConfig>, GatewayError> {
    let provider_label = sanitize_origin_label(&req.base_url);
    let provider_name = if req.provider_name.trim().is_empty() {
        provider_label.clone()
    } else {
        req.provider_name.clone()
    };
    let span = tracing::info_span!(
        "provider_discovery",
        provider_id = %req.provider_id.as_str(),
        provider = %provider_name,
        api_kind = %req.api_kind.as_str(),
        endpoint = %url
    );
    async move {
        let deadlines = ResolvedDeadlines::from_limits(&ctx.limits);
        let _permit = acquire_admission(&ctx, queue_ticket, None).await?;
        let overall = deadlines.start_overall();

        let default_cap = MAX_DISCOVERY_BODY_BYTES.min(ctx.limits.max_complete_body_bytes);
        let cap = req.max_body_bytes.unwrap_or(default_cap).min(default_cap);
        let mut all_models = Vec::new();
        let mut page_token: Option<String> = None;
        let mut seen_tokens: BTreeSet<String> = BTreeSet::new();
        let mut exhausted_pages = true;

        for _page in 0..crate::gateway::discovery::MAX_DISCOVERY_PAGES {
            let page_url = match (req.api_kind, page_token.as_deref()) {
                (ApiKind::GeminiGenerateContent, Some(tok)) if !tok.is_empty() => {
                    let mut parsed = reqwest::Url::parse(&url).map_err(|_| {
                        GatewayError::protocol_with_credential(
                            "invalid discovery URL",
                            req.credential.expose_secret(),
                        )
                    })?;
                    parsed.query_pairs_mut().append_pair("pageToken", tok);
                    parsed.to_string()
                }
                _ => url.clone(),
            };

            let mut builder = try_apply_auth_async(
                ctx.http.get(&page_url),
                &req.credential,
                req.auth_mode,
                &req.base_url,
            )?;
            for (name, value) in &extra_headers {
                builder = builder.header(name.as_str(), value.as_str());
            }

            let mut resp = send_with_deadlines(
                builder,
                deadlines.first_byte,
                overall,
                &ctx.req_cancel,
                &ctx.rt_cancel,
                &req.credential,
            )
            .await?;

            match classify_response_status(resp.status()) {
                ResponseStatusClass::Ok => {}
                ResponseStatusClass::Redirect(code) => return Err(GatewayError::Redirect(code)),
                ResponseStatusClass::Error(code) => {
                    return Err(read_error_or_cancel(
                        &ctx,
                        &mut resp,
                        code,
                        &deadlines,
                        overall,
                        &req.credential,
                        None,
                    )
                    .await);
                }
            }

            let bytes = read_bounded_body(
                &mut resp,
                cap,
                deadlines.idle,
                overall,
                &ctx.req_cancel,
                &ctx.rt_cancel,
                &req.credential,
            )
            .await?;

            if bytes.len() > ctx.limits.decoder.max_temp_json_bytes {
                return Err(GatewayError::from_decode_error(
                    crate::gateway::limits::DecodeError::LimitExceeded {
                        limit: "max_temp_json_bytes",
                        max: ctx.limits.decoder.max_temp_json_bytes,
                    },
                    req.credential.expose_secret(),
                ));
            }
            let payload: serde_json::Value = serde_json::from_slice(&bytes).map_err(|err| {
                GatewayError::protocol_with_credential(
                    &format!("invalid models JSON payload: {err}"),
                    req.credential.expose_secret(),
                )
            })?;

            let page_models = crate::gateway::discovery::parse_models_payload(
                &provider_name,
                &req.provider_id,
                req.api_kind,
                &provider_label,
                &payload,
            );
            if all_models.len().saturating_add(page_models.len())
                > crate::gateway::discovery::MAX_DISCOVERY_MODELS
            {
                tracing::warn!(
                    provider_id = %req.provider_id.as_str(),
                    provider = %provider_name,
                    max_models = crate::gateway::discovery::MAX_DISCOVERY_MODELS,
                    "Discovery stopped after reaching aggregate model limit"
                );
                all_models.extend(
                    page_models
                        .into_iter()
                        .take(crate::gateway::discovery::MAX_DISCOVERY_MODELS - all_models.len()),
                );
                exhausted_pages = false;
                break;
            }
            all_models.extend(page_models);
            if req.api_kind != ApiKind::GeminiGenerateContent {
                exhausted_pages = false;
                break;
            }
            let next = payload
                .get("nextPageToken")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty());
            match next {
                Some(tok) if tok.len() > crate::gateway::discovery::MAX_PAGE_TOKEN_BYTES => {
                    tracing::warn!(
                        provider_id = %req.provider_id.as_str(),
                        provider = %provider_name,
                        token_len = tok.len(),
                        "Gemini discovery nextPageToken exceeded limit; stopping pagination"
                    );
                    exhausted_pages = false;
                    break;
                }
                Some(tok) if !seen_tokens.insert(tok.to_owned()) => {
                    tracing::warn!(
                        provider_id = %req.provider_id.as_str(),
                        provider = %provider_name,
                        "Gemini discovery returned cyclic nextPageToken; stopping pagination"
                    );
                    exhausted_pages = false;
                    break;
                }
                Some(tok) => {
                    page_token = Some(tok.to_owned());
                }
                None => {
                    exhausted_pages = false;
                    break;
                }
            }
        }
        if exhausted_pages {
            tracing::warn!(
                provider_id = %req.provider_id.as_str(),
                provider = %provider_name,
                max_pages = crate::gateway::discovery::MAX_DISCOVERY_PAGES,
                "Gemini discovery stopped after reaching page limit"
            );
        }
        all_models.sort_by(|a, b| {
            b.is_favorite
                .cmp(&a.is_favorite)
                .then_with(|| a.id.cmp(&b.id))
        });
        all_models.dedup_by(|a, b| a.id == b.id);
        Ok(all_models)
    }
    .instrument(span)
    .await
}

/// Strips userinfo, query parameters, and fragments from a URL before using it
/// as a fallback provider label in discovered [`ModelConfig`] rows.
pub(crate) fn sanitize_origin_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let cleaned = if let Ok(mut parsed) = reqwest::Url::parse(trimmed) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        parsed.set_query(None);
        parsed.set_fragment(None);
        let origin = parsed.origin().ascii_serialization();
        let path = parsed.path().trim_end_matches('/');
        if path.is_empty() {
            origin
        } else {
            format!("{origin}{path}")
        }
    } else {
        let without_qf = trimmed
            .split_once(['?', '#'])
            .map_or(trimmed, |(prefix, _)| prefix);
        if let Some((scheme, rest)) = without_qf.split_once("://") {
            let authority_end = rest.find('/').unwrap_or(rest.len());
            let (authority, path) = rest.split_at(authority_end);
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            format!("{scheme}://{host}{}", path.trim_end_matches('/'))
        } else {
            without_qf.trim_end_matches('/').to_owned()
        }
    };
    crate::secrets::scrub_text_with_registry(&cleaned, &[])
}
