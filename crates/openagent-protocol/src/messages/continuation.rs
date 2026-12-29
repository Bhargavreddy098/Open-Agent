//! Per-run provider continuation state preserved verbatim across turns.

use super::opaque::ApiKind;
use crate::ids::ProviderId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// Per-run provider continuation state preserved verbatim across turns.
///
/// Stores response identifiers, an optional continuation token, encrypted
/// reasoning contexts, and arbitrary provider state values. Values are never
/// decoded, reconstructed, or forwarded to a different provider/API without
/// matching [`ContinuationState::ensure_compatible`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuationState {
    /// Run identifier this continuation state belongs to.
    pub run_id: String,
    /// Provider that issued the continuation state.
    pub provider_id: ProviderId,
    /// Wire API family that issued the continuation state.
    pub api_kind: ApiKind,
    /// Optional owning connection identifier for replay provenance (`P1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
    /// Provider-issued response identifiers in arrival order.
    #[serde(default)]
    pub response_ids: Vec<String>,
    /// Optional provider continuation token preserved verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_token: Option<String>,
    /// Encrypted reasoning contexts preserved as raw `JSON` values.
    #[serde(default)]
    pub encrypted_reasoning: Vec<Value>,
    /// Arbitrary provider state values preserved verbatim.
    #[serde(default)]
    pub provider_state: BTreeMap<String, Value>,
    /// Unknown top-level fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl ContinuationState {
    /// Creates an empty continuation state for a run and provider/API pair.
    pub fn new(
        run_id: impl Into<String>,
        provider_id: impl Into<ProviderId>,
        api_kind: ApiKind,
    ) -> Self {
        Self {
            run_id: run_id.into(),
            provider_id: provider_id.into(),
            api_kind,
            connection_id: None,
            response_ids: Vec::new(),
            continuation_token: None,
            encrypted_reasoning: Vec::new(),
            provider_state: BTreeMap::new(),
            extra: BTreeMap::new(),
        }
    }

    /// Returns `true` when this state belongs to the given provider and API kind.
    pub fn is_for(&self, provider_id: &ProviderId, api_kind: ApiKind) -> bool {
        self.provider_id.as_str() == provider_id.as_str() && self.api_kind == api_kind
    }

    /// Validates required continuation state fields.
    pub fn validate(&self) -> Result<(), ContinuationStateError> {
        if self.run_id.trim().is_empty() {
            return Err(ContinuationStateError::EmptyRunId);
        }
        if self.provider_id.is_empty() {
            return Err(ContinuationStateError::EmptyProviderId);
        }
        if self
            .connection_id
            .as_deref()
            .is_some_and(|conn| conn.trim().is_empty())
        {
            return Err(ContinuationStateError::EmptyConnectionId);
        }
        if let Some((index, _)) = self
            .response_ids
            .iter()
            .enumerate()
            .find(|(_, id)| id.trim().is_empty())
        {
            return Err(ContinuationStateError::EmptyResponseId { index });
        }
        if self
            .continuation_token
            .as_deref()
            .is_some_and(|token| token.trim().is_empty())
        {
            return Err(ContinuationStateError::EmptyContinuationToken);
        }
        Ok(())
    }

    /// Validates this state and refuses use with a different provider, API kind,
    /// or non-matching `connection_id` (`P1`: requires `(Some(a), Some(b)) && a == b`).
    pub fn ensure_compatible(
        &self,
        target_provider_id: &ProviderId,
        target_api_kind: ApiKind,
        target_connection_id: Option<&str>,
    ) -> Result<(), ContinuationStateError> {
        self.validate()?;
        if !self.is_for(target_provider_id, target_api_kind) {
            return Err(ContinuationStateError::ProviderMismatch {
                stored_provider_id: self.provider_id.clone(),
                stored_api_kind: self.api_kind,
                target_provider_id: target_provider_id.clone(),
                target_api_kind,
            });
        }
        match (self.connection_id.as_deref(), target_connection_id) {
            (Some(a), Some(b)) if !a.trim().is_empty() && a == b => Ok(()),
            _ => Err(ContinuationStateError::ConnectionMismatch {
                stored_connection_id: self.connection_id.clone(),
                target_connection_id: target_connection_id.map(str::to_owned),
            }),
        }
    }
}

/// Validation failure for [`ContinuationState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContinuationStateError {
    /// The run identifier is empty.
    EmptyRunId,
    /// The provider identifier is empty.
    EmptyProviderId,
    /// The optional connection identifier is present but empty.
    EmptyConnectionId,
    /// A response identifier at `index` is empty.
    EmptyResponseId {
        /// Index of the empty response identifier.
        index: usize,
    },
    /// A continuation token is present but empty.
    EmptyContinuationToken,
    /// The state belongs to a different provider or API kind than the target.
    ProviderMismatch {
        /// Provider stored on the continuation state.
        stored_provider_id: ProviderId,
        /// API kind stored on the continuation state.
        stored_api_kind: ApiKind,
        /// Provider attempting to consume the state.
        target_provider_id: ProviderId,
        /// API kind attempting to consume the state.
        target_api_kind: ApiKind,
    },
    /// The state lacks matching `connection_id` provenance (`P1`).
    ConnectionMismatch {
        /// Connection identifier stored on the continuation state.
        stored_connection_id: Option<String>,
        /// Connection identifier supplied by the target.
        target_connection_id: Option<String>,
    },
}

impl fmt::Display for ContinuationStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyRunId => f.write_str("continuation state run_id is empty"),
            Self::EmptyProviderId => f.write_str("continuation state provider_id is empty"),
            Self::EmptyConnectionId => f.write_str("continuation state connection_id is empty"),
            Self::EmptyResponseId { index } => {
                write!(f, "continuation state response_ids[{index}] is empty")
            }
            Self::EmptyContinuationToken => {
                f.write_str("continuation state continuation_token is empty")
            }
            Self::ProviderMismatch {
                stored_provider_id,
                stored_api_kind,
                target_provider_id,
                target_api_kind,
            } => write!(
                f,
                "continuation state belongs to provider `{stored_provider_id}` ({stored_api_kind}), not `{target_provider_id}` ({target_api_kind})"
            ),
            Self::ConnectionMismatch {
                stored_connection_id,
                target_connection_id,
            } => write!(
                f,
                "continuation state connection `{}` does not match target connection `{}`",
                stored_connection_id.as_deref().unwrap_or("<none>"),
                target_connection_id.as_deref().unwrap_or("<none>")
            ),
        }
    }
}

impl std::error::Error for ContinuationStateError {}
