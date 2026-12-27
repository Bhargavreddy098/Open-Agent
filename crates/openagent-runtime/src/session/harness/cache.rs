use super::DEFAULT_CONTEXT_CACHE_CAPACITY;
use super::compiler::{compile_request_with_revision, effective_revision};
use super::origin::{origin_tag_hash, tool_schema_hash};
use super::types::{CompiledRequest, HarnessError, MessageOrigin, ToolSchema};
use openagent_protocol::policy::InstructionBundle;
use serde_json::Value;
use std::collections::VecDeque;

/// Bounded in-memory cache of compiled requests.
///
/// Entries are keyed by the transcript revision (from the transcript envelope
/// or a caller-supplied override), the instruction bundle id/version/content
/// hash, the tool-schema digest, and the origin-tag digest. Hits refresh the
/// entry's recency; inserts evict the least-recently-used entry once the
/// configured capacity is reached.
#[derive(Debug)]
pub struct ContextCache {
    entries: VecDeque<(CacheKey, CompiledRequest)>,
    capacity: usize,
    hits: u64,
    misses: u64,
}

impl ContextCache {
    /// Creates an empty cache with [`DEFAULT_CONTEXT_CACHE_CAPACITY`] entries.
    pub fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            capacity: DEFAULT_CONTEXT_CACHE_CAPACITY,
            hits: 0,
            misses: 0,
        }
    }

    /// Creates an empty cache with a custom entry cap.
    ///
    /// # Errors
    ///
    /// Returns [`HarnessError::InvalidCacheCapacity`] when `capacity` is zero.
    pub fn with_capacity(capacity: usize) -> Result<Self, HarnessError> {
        if capacity == 0 {
            return Err(HarnessError::InvalidCacheCapacity(0));
        }
        Ok(Self {
            entries: VecDeque::new(),
            capacity,
            hits: 0,
            misses: 0,
        })
    }

    /// Returns the maximum number of cached requests.
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Returns the number of currently cached requests.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the cache holds no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of cache hits since creation.
    pub const fn hits(&self) -> u64 {
        self.hits
    }

    /// Returns the number of cache misses since creation.
    pub const fn misses(&self) -> u64 {
        self.misses
    }

    /// Removes every cached entry without resetting hit/miss counters.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Returns the cached compiled request for these inputs, compiling and
    /// storing it on a miss.
    ///
    /// The cache key uses the transcript's `revision` field.
    pub fn get_or_compile(
        &mut self,
        bundle: &InstructionBundle,
        transcript: &Value,
        tool_schemas: &[ToolSchema],
        origins: &[MessageOrigin],
    ) -> Result<&CompiledRequest, HarnessError> {
        self.get_or_compile_with_revision(bundle, transcript, tool_schemas, origins, None)
    }

    /// Returns the cached compiled request for these inputs, compiling and
    /// storing it on a miss, optionally overriding the transcript revision used
    /// in the cache key and compiled metadata.
    pub fn get_or_compile_with_revision(
        &mut self,
        bundle: &InstructionBundle,
        transcript: &Value,
        tool_schemas: &[ToolSchema],
        origins: &[MessageOrigin],
        revision_override: Option<u64>,
    ) -> Result<&CompiledRequest, HarnessError> {
        let revision = effective_revision(transcript, revision_override)?;
        let key = CacheKey::new(bundle, revision, tool_schemas, origins)?;
        if let Some(position) = self.entries.iter().position(|(cached, _)| cached == &key) {
            self.hits = self.hits.saturating_add(1);
            let entry = self.entries.remove(position).ok_or_else(|| {
                HarnessError::CompilationFailed("cache entry vanished after lookup".to_owned())
            })?;
            self.entries.push_back(entry);
            return self
                .entries
                .back()
                .map(|(_, compiled)| compiled)
                .ok_or_else(|| {
                    HarnessError::CompilationFailed("cache entry vanished after refresh".to_owned())
                });
        }

        self.misses = self.misses.saturating_add(1);
        let compiled = compile_request_with_revision(
            bundle,
            transcript,
            tool_schemas,
            origins,
            revision_override,
        )?;
        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back((key, compiled));
        self.entries
            .back()
            .map(|(_, compiled)| compiled)
            .ok_or_else(|| {
                HarnessError::CompilationFailed("cache entry vanished after insert".to_owned())
            })
    }
}

impl Default for ContextCache {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CacheKey {
    transcript_revision: u64,
    bundle_id: String,
    bundle_version: u32,
    bundle_content_hash: String,
    tool_schema_hash: String,
    origin_tag_hash: String,
}

impl CacheKey {
    fn new(
        bundle: &InstructionBundle,
        transcript_revision: u64,
        tool_schemas: &[ToolSchema],
        origins: &[MessageOrigin],
    ) -> Result<Self, HarnessError> {
        Ok(Self {
            transcript_revision,
            bundle_id: bundle.bundle_id().to_owned(),
            bundle_version: bundle.version(),
            bundle_content_hash: bundle.content_hash().to_owned(),
            tool_schema_hash: tool_schema_hash(tool_schemas)?,
            origin_tag_hash: origin_tag_hash(origins),
        })
    }
}
