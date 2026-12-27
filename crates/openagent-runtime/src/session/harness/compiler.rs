use super::origin::label_message_origin;
use super::types::{CompiledRequest, HarnessError, MessageOrigin, ToolSchema};
use crate::instructions;
use openagent_protocol::policy::InstructionBundle;
use serde_json::Value;

/// Compiles a provider request from trusted inputs.
///
/// See the module documentation for the tampering, origin-labeling, and
/// validation rules.
pub fn compile_request(
    bundle: &InstructionBundle,
    transcript: &Value,
    tool_schemas: &[ToolSchema],
    origins: &[MessageOrigin],
) -> Result<CompiledRequest, HarnessError> {
    compile_request_with_revision(bundle, transcript, tool_schemas, origins, None)
}

/// Compiles a provider request, optionally overriding the transcript revision
/// recorded in the compiled request and used as the cache key.
///
/// The transcript must still be a valid format v2 envelope; the override only
/// replaces the revision carried into [`CompiledRequest::transcript_revision`].
pub fn compile_request_with_revision(
    bundle: &InstructionBundle,
    transcript: &Value,
    tool_schemas: &[ToolSchema],
    origins: &[MessageOrigin],
    revision_override: Option<u64>,
) -> Result<CompiledRequest, HarnessError> {
    let effective_revision = effective_revision(transcript, revision_override)?;
    let raw_messages = instructions::transcript_messages(transcript).ok_or_else(|| {
        HarnessError::InvalidTranscript(
            "transcript v2 envelope is missing messages array".to_owned(),
        )
    })?;

    let mut notices = Vec::new();
    let mut messages = Vec::with_capacity(raw_messages.len());
    for (index, message) in raw_messages.iter().enumerate() {
        let role = message.get("role").and_then(Value::as_str);
        if let Some(role @ ("system" | "developer")) = role {
            notices.push(format!(
                "[harness] Dropped untrusted {role:?} message at transcript index {index}; \
                 trusted instructions come only from instruction bundle {} v{}.",
                bundle.bundle_id(),
                bundle.version()
            ));
            continue;
        }
        let mut message = message.clone();
        label_message_origin(&mut message, index, origins);
        messages.push(message);
    }

    instructions::validate_conversation_messages(&messages)
        .map_err(HarnessError::InvalidTranscript)?;

    let sanitized =
        instructions::new_v2_transcript(bundle.bundle_id(), effective_revision, &messages);
    let compiled_messages = instructions::compile_request_messages(bundle, &sanitized)
        .map_err(HarnessError::CompilationFailed)?;

    Ok(CompiledRequest {
        messages: compiled_messages,
        tool_schemas: tool_schemas.to_vec(),
        bundle_id: bundle.bundle_id().to_owned(),
        bundle_version: bundle.version(),
        bundle_content_hash: bundle.content_hash().to_owned(),
        transcript_revision: effective_revision,
        notices,
    })
}

/// Returns `true` when `compiled` starts with the trusted system messages that
/// `bundle` produces at request time.
///
/// Use this after compaction (or any transcript edit) to prove the trusted
/// instructions were re-injected ahead of the edited conversation.
pub fn starts_with_bundle_system_messages(
    bundle: &InstructionBundle,
    compiled: &CompiledRequest,
) -> bool {
    let empty = instructions::new_v2_transcript(bundle.bundle_id(), 0, &[]);
    match instructions::compile_request_messages(bundle, &empty) {
        Ok(prefix) => compiled.messages.starts_with(prefix.as_slice()),
        Err(_) => false,
    }
}

/// Validates a transcript produced by context compaction.
///
/// The compacted value is returned only when all of the following hold:
///
/// - it is a valid format v2 envelope;
/// - its `bundleId` matches the previous transcript's `bundleId` when the
///   previous transcript declares one;
/// - its messages are conversation-only (`user`, `assistant`, `tool`): no
///   `system` or `developer` role may be present, so compaction can never move
///   trusted instructions into the transcript;
/// - its revision is strictly greater than the previous transcript's revision
///   (or than zero when the previous value has no revision).
///
/// When `supplied_revision` is `Some(revision)`, that revision is stamped into
/// the returned envelope (and must be strictly greater than the previous
/// revision). When it is `None`, the compacted envelope's own revision must
/// already have been incremented, and the compacted value is returned
/// verbatim.
pub fn guard_compacted_transcript(
    previous: &Value,
    compacted: &Value,
    supplied_revision: Option<u64>,
) -> Result<Value, HarnessError> {
    if !instructions::is_v2_transcript(compacted) {
        return Err(HarnessError::CompactionRejected(
            "compacted transcript is not a format v2 envelope".to_owned(),
        ));
    }
    instructions::validate_v2_envelope(compacted).map_err(HarnessError::CompactionRejected)?;

    let previous_revision = instructions::transcript_revision(previous).unwrap_or(0);
    let compacted_bundle = instructions::transcript_bundle_id(compacted).ok_or_else(|| {
        HarnessError::CompactionRejected(
            "compacted transcript v2 envelope is missing bundleId".to_owned(),
        )
    })?;
    if let Some(previous_bundle) = instructions::transcript_bundle_id(previous)
        && previous_bundle != compacted_bundle
    {
        return Err(HarnessError::CompactionRejected(format!(
            "compacted transcript bundleId {compacted_bundle:?} does not match previous \
             bundleId {previous_bundle:?}"
        )));
    }

    let messages = instructions::transcript_messages(compacted).ok_or_else(|| {
        HarnessError::CompactionRejected(
            "compacted transcript v2 envelope is missing messages array".to_owned(),
        )
    })?;
    instructions::validate_conversation_messages(messages).map_err(|reason| {
        HarnessError::CompactionRejected(format!(
            "compacted transcript is not conversation-only: {reason}"
        ))
    })?;

    let embedded_revision = instructions::transcript_revision(compacted).ok_or_else(|| {
        HarnessError::CompactionRejected(
            "compacted transcript v2 envelope is missing revision".to_owned(),
        )
    })?;
    let target_revision = supplied_revision.unwrap_or(embedded_revision);
    if target_revision <= previous_revision {
        return Err(HarnessError::CompactionRejected(format!(
            "compaction revision {target_revision} must be greater than previous revision \
             {previous_revision}"
        )));
    }

    if supplied_revision.is_some() {
        Ok(instructions::new_v2_transcript(
            compacted_bundle,
            target_revision,
            messages,
        ))
    } else {
        Ok(compacted.clone())
    }
}

pub(super) fn effective_revision(
    transcript: &Value,
    revision_override: Option<u64>,
) -> Result<u64, HarnessError> {
    if !instructions::is_v2_transcript(transcript) {
        return Err(HarnessError::InvalidTranscript(
            "transcript is not a format v2 envelope".to_owned(),
        ));
    }
    instructions::validate_v2_envelope(transcript).map_err(HarnessError::InvalidTranscript)?;
    let embedded = instructions::transcript_revision(transcript).ok_or_else(|| {
        HarnessError::InvalidTranscript("transcript v2 envelope is missing revision".to_owned())
    })?;
    Ok(revision_override.unwrap_or(embedded))
}
