//! Signed update manifest verification, artifact hashing, and crash-safe staging
//! (refactor-plan Phase 9).
//!
//! ## Manifest format and signed bytes
//!
//! A signed update manifest is a single JSON object with an explicit
//! `schema_version` (currently [`UPDATE_MANIFEST_SCHEMA_VERSION`]), the fields of
//! [`UpdateManifest`], and a `signatures` array of [`ManifestSignature`] entries:
//!
//! ```json
//! {
//!   "schema_version": 1,
//!   "version": "2.0.0",
//!   "channel": "stable",
//!   "artifact_url": "https://example.com/openagent-2.0.0.exe",
//!   "artifact_file_name": "openagent-2.0.0.exe",
//!   "artifact_sha256": "<64 lowercase hex characters>",
//!   "minimum_version": "1.0.0",
//!   "rollback_protection": { "nonce": "nonce-1" },
//!   "signed_at": "2026-12-23T00:00:00Z",
//!   "signatures": [{ "key_id": "release-2026", "signature": "<128 hex characters>" }]
//! }
//! ```
//!
//! Signatures are Ed25519 signatures over the **canonical signed payload**: the
//! compact JSON serialization of the manifest object (every field except
//! `signatures`) with object keys sorted lexicographically by Rust `str` order,
//! no insignificant whitespace, and JSON string escaping as produced by
//! `serde_json`. Optional `rollback_protection` is omitted when `None`. Use
//! [`UpdateManifest::signed_payload`] (or [`canonical_json_bytes`] on the
//! equivalent JSON value) to obtain the exact bytes to sign or verify. Parsing
//! re-canonicalizes the manifest, so manifest JSON key order and whitespace do
//! not matter, while any change to a signed field invalidates every signature.
//!
//! ## Key rotation
//!
//! The caller supplies a pinned public-key map (`key_id -> 32 raw Ed25519 public
//! key bytes`). Multiple signatures may cover one manifest; verification
//! succeeds when at least one signature verifies under a pinned key. During a
//! rotation window the manifest carries signatures from the old and new keys, so
//! clients pinning either key accept it. Removing the old key from the pinned map
//! rejects manifests signed only by the old key.
//!
//! ## Staging, activation, and recovery
//!
//! Staging verifies the artifact SHA-256 before any staged artifact is
//! published, writes an [`UpdateJournal`] before touching disk, then installs the
//! artifact with a temp file, `sync_all`, and an atomic rename into
//! `staging/<version>/<artifact_file_name>`. Activation promotes the artifact to
//! `versions/<version>/<artifact_file_name>` and atomically swaps `active.json`.
//! The active version is never replaced before signature and hash verification,
//! and the previous version directory is retained. [`recover_update`] rolls back
//! incomplete staging or activation from the journal and is idempotent.

use crate::store::atomic_write_file;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::de::Error as DeError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Supported signed update manifest schema version.
pub const UPDATE_MANIFEST_SCHEMA_VERSION: u32 = 1;
/// Supported schema version for update state files (`journal.json` and `active.json`).
pub const UPDATE_STATE_SCHEMA_VERSION: u32 = 1;
/// Pinned Ed25519 public keys supplied by the caller, keyed by key id.
pub type TrustedUpdateKeys = BTreeMap<String, Vec<u8>>;

const JOURNAL_FILE_NAME: &str = "journal.json";
const ACTIVE_FILE_NAME: &str = "active.json";
const STAGING_DIR_NAME: &str = "staging";
const VERSIONS_DIR_NAME: &str = "versions";
const MAX_FILE_NAME_LEN: usize = 255;
const MAX_CHANNEL_LEN: usize = 64;
const MAX_KEY_ID_LEN: usize = 128;
const MAX_NONCE_LEN: usize = 256;
const MAX_URL_LEN: usize = 2048;
const MAX_SIGNED_AT_LEN: usize = 64;
const COPY_BUFFER_BYTES: usize = 64 * 1024;

static STAGING_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

mod error;
mod journal;
mod staging;
mod types;
mod verify;

use journal::{
    active_path, cleanup_after_commit, cleanup_staging_version, ensure_no_journal, journal_path,
    remove_dir_if_exists, remove_file_if_exists, rollback_failed_staging, staging_version_dir,
    version_dir, write_active_record, write_journal,
};
use verify::{
    compute_file_sha256, validate_artifact_file_name, validate_artifact_url, validate_channel,
    validate_key_id, validate_sha256_hex, validate_signatures, validate_signed_at,
};

pub use error::UpdateError;
pub use journal::{
    ActiveVersionRecord, StagedUpdate, UpdateJournal, UpdateJournalState, UpdateRecoveryReport,
    active_artifact_path, read_active_version, read_update_journal,
};
pub use staging::{activate_staged_update, recover_update, stage_update, stage_update_from_file};
pub use types::{
    ManifestSignature, ReleaseVersion, RollbackProtection, SignedUpdateManifest, UpdateManifest,
    UpdatePolicy, VerifiedUpdate,
};
pub use verify::{
    canonical_json_bytes, hex_decode, hex_encode, sha256_hex, verify_artifact_bytes,
    verify_artifact_file, verify_manifest_signatures, verify_signed_manifest,
};

#[cfg(test)]
mod tests;
