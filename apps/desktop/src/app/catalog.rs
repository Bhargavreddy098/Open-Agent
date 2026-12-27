//! Terminal lease guard and provider/model catalog resolution helpers.

use openagent_protocol::{ModelConfig, ProviderConnection, ProviderId, Session};
use openagent_runtime::db::{LeaseOwner, SqliteStore};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

pub(super) struct TerminalLeaseGuard {
    pub(super) store: Arc<Mutex<SqliteStore>>,
    pub(super) lease_id: String,
    pub(super) owner: LeaseOwner,
}

impl Drop for TerminalLeaseGuard {
    fn drop(&mut self) {
        if let Ok(mut db) = self.store.lock()
            && let Err(err) = db.release_lease(&self.lease_id, &self.owner)
        {
            eprintln!(
                "[lease] Failed to release terminal lease {}: {err}",
                self.lease_id
            );
        }
    }
}

/// Returns `true` when `model` belongs to `provider`.
///
/// `ModelConfig` currently carries only `provider: String` (documented as the
/// owning provider display name) and no `provider_id` field;
/// `fetch_provider_models` stores `provider.name` there. Matching
/// `provider.id` as well handles any entries keyed by ID.
pub(super) fn model_belongs_to_provider(
    model: &ModelConfig,
    provider: &ProviderConnection,
) -> bool {
    model.provider == provider.id.as_str() || model.provider == provider.name
}

/// Merges newly fetched models for `provider` into `existing`, keeping entries
/// from every other provider intact.
pub(super) fn merge_provider_models(
    existing: &mut Vec<ModelConfig>,
    provider: &ProviderConnection,
    other_shares_name: bool,
    fetched: Vec<ModelConfig>,
) -> usize {
    let count = fetched.len();
    if other_shares_name {
        let fetched_ids: BTreeSet<&str> = fetched.iter().map(|m| m.id.as_str()).collect();
        existing.retain(|m| {
            m.provider != provider.id.as_str()
                && !(m.provider == provider.name && fetched_ids.contains(m.id.as_str()))
        });
    } else {
        existing.retain(|m| !model_belongs_to_provider(m, provider));
    }
    existing.extend(fetched);
    count
}

pub(super) struct ProviderPruneSummary {
    pub(super) removed_models: usize,
    pub(super) affected_sessions: usize,
    pub(super) default_orphaned: bool,
}

/// Removes models owned by `deleted` from `models` (preserving name-matched
/// entries when another surviving provider shares `deleted.name`) and reports
/// how many models, sessions, and whether `default_model` were impacted.
pub(super) fn prune_models_for_deleted_provider(
    models: &mut Vec<ModelConfig>,
    deleted: &ProviderConnection,
    other_shares_name: bool,
    sessions: &[Session],
    default_model: &str,
) -> ProviderPruneSummary {
    let mut removed_model_ids = BTreeSet::new();
    let before = models.len();
    models.retain(|m| {
        let matches_deleted = if other_shares_name {
            m.provider == deleted.id.as_str()
        } else {
            model_belongs_to_provider(m, deleted)
        };
        if matches_deleted {
            removed_model_ids.insert(m.id.clone());
            false
        } else {
            true
        }
    });
    let removed_models = before.saturating_sub(models.len());
    let surviving_ids: BTreeSet<&str> = models.iter().map(|m| m.id.as_str()).collect();
    let orphaned_ids: BTreeSet<String> = removed_model_ids
        .into_iter()
        .filter(|id| !surviving_ids.contains(id.as_str()))
        .collect();
    let default_orphaned = !default_model.is_empty() && orphaned_ids.contains(default_model);
    let affected_sessions = sessions
        .iter()
        .filter(|s| {
            if s.model.is_empty() {
                default_orphaned
            } else {
                orphaned_ids.contains(&s.model)
            }
        })
        .count();
    ProviderPruneSummary {
        removed_models,
        affected_sessions,
        default_orphaned,
    }
}

/// Resolves the active session model, falling back to `default_model` or the
/// first catalog model when the session's model is no longer in `models`.
pub(super) fn resolve_model_with_fallback(
    models: &[ModelConfig],
    session_model: &str,
    default_model: &str,
) -> String {
    let in_catalog = |id: &str| models.is_empty() || models.iter().any(|m| m.id == id);
    if !session_model.is_empty() && in_catalog(session_model) {
        return session_model.to_owned();
    }
    if !default_model.is_empty() && in_catalog(default_model) {
        return default_model.to_owned();
    }
    if let Some(first) = models.first() {
        return first.id.clone();
    }
    if session_model.is_empty() {
        default_model.to_owned()
    } else {
        session_model.to_owned()
    }
}

pub(super) struct ResolvedProvider {
    pub(super) provider: ProviderConnection,
    pub(super) fallback_notice: Option<String>,
}

/// Selects the enabled provider owning `model_id`, preferring an explicit
/// `preferred_provider_id` (session binding), then `model.provider_id`, then
/// legacy `model.provider` (id or display name), falling back to the first
/// enabled provider (or first provider) with a warning notice when missing.
pub(super) fn resolve_provider_for_model(
    providers: &[ProviderConnection],
    models: &[ModelConfig],
    model_id: &str,
    preferred_provider_id: Option<&ProviderId>,
) -> Option<ResolvedProvider> {
    let fallback = providers
        .iter()
        .find(|p| p.enabled)
        .or_else(|| providers.first())?;
    let matching_models: Vec<&ModelConfig> = models.iter().filter(|m| m.id == model_id).collect();
    if let Some(pref_id) = preferred_provider_id
        && let Some(provider) = providers.iter().find(|p| p.enabled && &p.id == pref_id)
        && (matching_models.is_empty()
            || matching_models
                .iter()
                .any(|m| &m.provider_id == pref_id || m.provider == pref_id.as_str()))
    {
        return Some(ResolvedProvider {
            provider: provider.clone(),
            fallback_notice: None,
        });
    }
    for model in &matching_models {
        if !model.provider_id.is_empty()
            && let Some(provider) = providers
                .iter()
                .find(|p| p.enabled && p.id == model.provider_id)
        {
            return Some(ResolvedProvider {
                provider: provider.clone(),
                fallback_notice: None,
            });
        }
    }
    for model in &matching_models {
        if let Some(provider) = providers
            .iter()
            .find(|p| p.enabled && p.id.as_str() == model.provider)
            .or_else(|| {
                providers
                    .iter()
                    .find(|p| p.enabled && p.name == model.provider)
            })
        {
            return Some(ResolvedProvider {
                provider: provider.clone(),
                fallback_notice: None,
            });
        }
    }
    if let Some(model) = matching_models.first() {
        let notice = if model.provider.trim().is_empty() {
            format!(
                "Model '{model_id}' has no owning provider recorded; using '{}'.",
                fallback.name
            )
        } else {
            format!(
                "Provider '{}' for model '{model_id}' is missing; falling back to '{}'.",
                model.provider, fallback.name
            )
        };
        return Some(ResolvedProvider {
            provider: fallback.clone(),
            fallback_notice: Some(notice),
        });
    }
    Some(ResolvedProvider {
        provider: fallback.clone(),
        fallback_notice: None,
    })
}
