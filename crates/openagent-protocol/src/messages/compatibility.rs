//! Cross-provider opaque block compatibility rules and request preparation.

use super::blocks::ContentBlock;
use super::conversation::CanonicalMessage;
use super::opaque::{ApiKind, OpaqueBlock};
use crate::ids::ProviderId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Target provenance used to gate signed/encrypted [`OpaqueBlock`] replay (Safeguard #6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetProvenance<'a> {
    /// Target provider identifier.
    pub provider_id: &'a ProviderId,
    /// Target wire API family.
    pub api_kind: ApiKind,
    /// Optional target connection identifier.
    pub connection_id: Option<&'a str>,
    /// Optional target model identifier.
    pub model_id: Option<&'a str>,
}

/// An explicit rule allowing opaque blocks from one provider/API to reach another.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityRule {
    /// Provider that produced the opaque block.
    pub source_provider_id: ProviderId,
    /// API kind that produced the opaque block.
    pub source_api_kind: ApiKind,
    /// Target provider allowed to receive the block.
    pub target_provider_id: ProviderId,
    /// Target API kind allowed to receive the block.
    pub target_api_kind: ApiKind,
}

impl CompatibilityRule {
    /// Creates an explicit source-to-target opaque block compatibility rule.
    pub fn new(
        source_provider_id: impl Into<ProviderId>,
        source_api_kind: ApiKind,
        target_provider_id: impl Into<ProviderId>,
        target_api_kind: ApiKind,
    ) -> Self {
        Self {
            source_provider_id: source_provider_id.into(),
            source_api_kind,
            target_provider_id: target_provider_id.into(),
            target_api_kind,
        }
    }
}

/// Declared opaque block compatibility between provider/API pairs.
///
/// A block is always compatible with its own exact provider and API kind. Any
/// other target requires an explicit [`CompatibilityRule`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCompatibility {
    /// Explicit cross-provider or cross-API compatibility rules.
    #[serde(default)]
    pub rules: BTreeSet<CompatibilityRule>,
}

impl ProviderCompatibility {
    /// Returns an empty rule set that allows only same-provider, same-API blocks.
    pub fn none() -> Self {
        Self::default()
    }

    /// Builds a rule set from explicit compatibility rules.
    pub fn with_rules(rules: impl IntoIterator<Item = CompatibilityRule>) -> Self {
        Self {
            rules: rules.into_iter().collect(),
        }
    }

    /// Adds an explicit compatibility rule.
    pub fn declare(&mut self, rule: CompatibilityRule) {
        self.rules.insert(rule);
    }

    /// Returns `true` when the source provider/API may send opaque blocks to the target.
    pub fn is_compatible(
        &self,
        source_provider_id: &ProviderId,
        source_api_kind: ApiKind,
        target_provider_id: &ProviderId,
        target_api_kind: ApiKind,
    ) -> bool {
        if source_provider_id.as_str() == target_provider_id.as_str()
            && source_api_kind == target_api_kind
        {
            return true;
        }
        self.rules.iter().any(|rule| {
            rule.source_provider_id.as_str() == source_provider_id.as_str()
                && rule.source_api_kind == source_api_kind
                && rule.target_provider_id.as_str() == target_provider_id.as_str()
                && rule.target_api_kind == target_api_kind
        })
    }

    /// Returns `true` when `block` may be sent to the target provider/API.
    pub fn is_block_compatible(
        &self,
        block: &OpaqueBlock,
        target_provider_id: &ProviderId,
        target_api_kind: ApiKind,
    ) -> bool {
        self.is_block_compatible_with_provenance(
            block,
            &TargetProvenance {
                provider_id: target_provider_id,
                api_kind: target_api_kind,
                connection_id: None,
                model_id: None,
            },
        )
    }

    /// Returns `true` when `block` matches target provider, API kind, and optional
    /// connection/model provenance (Safeguard #6).
    ///
    /// Legacy blocks lacking `connection_id`/`model_id` remain compatible with
    /// their matching `(provider_id, api_kind)` (and via additive
    /// [`CompatibilityRule`] entries across provider/API pairs). Blocks that
    /// carry `connection_id` or `model_id` require an exact match on those
    /// fields and cannot be bypassed by a [`CompatibilityRule`].
    pub fn is_block_compatible_with_provenance(
        &self,
        block: &OpaqueBlock,
        target: &TargetProvenance<'_>,
    ) -> bool {
        if let Some(block_conn) = block.connection_id.as_deref()
            && target.connection_id != Some(block_conn)
        {
            return false;
        }
        if let Some(block_model) = block.model_id.as_deref()
            && target.model_id != Some(block_model)
        {
            return false;
        }
        self.is_compatible(
            &block.provider_id,
            block.api_kind,
            target.provider_id,
            target.api_kind,
        )
    }

    /// Prepares stored messages for the target provider/API using these rules.
    pub fn prepare_conversation(
        &self,
        stored_messages: &[CanonicalMessage],
        target_provider_id: &ProviderId,
        target_api_kind: ApiKind,
    ) -> PreparedConversation {
        prepare_conversation_for_provider(
            stored_messages,
            target_provider_id,
            target_api_kind,
            self,
        )
    }
}

/// Visible notice for an opaque block omitted from a provider request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OmittedBlock {
    /// Index of the message in the stored conversation.
    pub message_index: usize,
    /// Index of the omitted block in the stored message's `blocks`.
    pub block_index: usize,
    /// Provider that produced the omitted block.
    pub provider_id: ProviderId,
    /// API kind that produced the omitted block.
    pub api_kind: ApiKind,
    /// Provider block type that was omitted.
    pub block_type: String,
    /// Human-readable notice suitable for display or diagnostics.
    pub notice: String,
}

/// Result of preparing stored canonical messages for a target provider/API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedConversation {
    /// Messages safe to send to the target provider, in original order.
    pub messages: Vec<CanonicalMessage>,
    /// Visible notices for incompatible opaque blocks removed from the request.
    pub omitted: Vec<OmittedBlock>,
}

impl PreparedConversation {
    /// Returns `true` when at least one opaque block was omitted.
    pub fn has_omissions(&self) -> bool {
        !self.omitted.is_empty()
    }

    /// Consumes the prepared conversation and returns its messages.
    pub fn into_messages(self) -> Vec<CanonicalMessage> {
        self.messages
    }
}

/// Prepares stored canonical messages for a target provider/API.
///
/// Opaque blocks whose `provider_id` and `api_kind` match the target, or whose
/// source-to-target pair is declared in `compatibility`, are forwarded
/// verbatim. Other opaque blocks are omitted from the prepared copy and
/// reported in [`PreparedConversation::omitted`]. The stored messages are not
/// modified, so switching back to the original provider restores every
/// omitted block exactly as stored.
pub fn prepare_conversation_for_provider(
    stored_messages: &[CanonicalMessage],
    target_provider_id: &ProviderId,
    target_api_kind: ApiKind,
    compatibility: &ProviderCompatibility,
) -> PreparedConversation {
    prepare_conversation_for_provider_with_provenance(
        stored_messages,
        &TargetProvenance {
            provider_id: target_provider_id,
            api_kind: target_api_kind,
            connection_id: None,
            model_id: None,
        },
        compatibility,
    )
}

/// Prepares stored canonical messages using full provider, connection, API-kind,
/// and model provenance (Safeguard #6), pruning messages emptied by opaque omissions (F-05).
pub fn prepare_conversation_for_provider_with_provenance(
    stored_messages: &[CanonicalMessage],
    target: &TargetProvenance<'_>,
    compatibility: &ProviderCompatibility,
) -> PreparedConversation {
    let mut prepared_messages = Vec::with_capacity(stored_messages.len());
    let mut omitted = Vec::new();
    for (message_index, message) in stored_messages.iter().enumerate() {
        let mut kept_blocks = Vec::with_capacity(message.blocks.len());
        for (block_index, block) in message.blocks.iter().enumerate() {
            if let ContentBlock::Opaque(opaque) = block {
                if !compatibility.is_block_compatible_with_provenance(opaque, target) {
                    omitted.push(OmittedBlock {
                        message_index,
                        block_index,
                        provider_id: opaque.provider_id.clone(),
                        api_kind: opaque.api_kind,
                        block_type: opaque.block_type.clone(),
                        notice: omission_notice(opaque, target),
                    });
                    continue;
                }
            }
            kept_blocks.push(block.clone());
        }
        if !kept_blocks.is_empty() || message.blocks.is_empty() {
            prepared_messages.push(CanonicalMessage {
                id: message.id.clone(),
                role: message.role,
                blocks: kept_blocks,
                extra: message.extra.clone(),
            });
        }
    }
    PreparedConversation {
        messages: prepared_messages,
        omitted,
    }
}

fn omission_notice(opaque: &OpaqueBlock, target: &TargetProvenance<'_>) -> String {
    if let Some(block_conn) = opaque.connection_id.as_deref()
        && target.connection_id != Some(block_conn)
    {
        return format!(
            "omitted opaque `{}` block from connection `{block_conn}` because target connection `{}` does not match provenance",
            opaque.block_type,
            target.connection_id.unwrap_or("<none>")
        );
    }
    if let Some(block_model) = opaque.model_id.as_deref()
        && target.model_id != Some(block_model)
    {
        return format!(
            "omitted opaque `{}` block from model `{block_model}` because target model `{}` does not match provenance",
            opaque.block_type,
            target.model_id.unwrap_or("<none>")
        );
    }
    format!(
        "omitted opaque `{}` block from provider `{}` ({}) because target provider `{}` ({}) is not declared compatible",
        opaque.block_type, opaque.provider_id, opaque.api_kind, target.provider_id, target.api_kind
    )
}
