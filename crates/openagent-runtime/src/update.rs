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

/// Errors produced while parsing, verifying, staging, activating, or recovering updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    /// Input was not valid JSON.
    InvalidJson(String),
    /// Top-level JSON shape or field types were invalid.
    InvalidSchema(String),
    /// Manifest schema version is not supported by this build.
    UnsupportedSchemaVersion(u32),
    /// A manifest field failed static validation.
    InvalidManifest(String),
    /// A release version string was not strict `MAJOR.MINOR.PATCH`.
    InvalidVersion(String),
    /// A signature or hex field could not be decoded.
    InvalidSignatureEncoding(String),
    /// Hex decoding failed.
    InvalidHex(String),
    /// The manifest carried no signatures.
    UnsignedManifest,
    /// No signature referenced a pinned key id.
    NoTrustedSignature,
    /// Pinned key signatures were present but none verified.
    SignatureVerificationFailed {
        /// Key ids whose signatures were checked and rejected.
        key_ids: Vec<String>,
    },
    /// The manifest channel differs from the expected channel.
    WrongChannel {
        /// Channel the caller accepts.
        expected: String,
        /// Channel claimed by the manifest.
        actual: String,
    },
    /// Target version is not newer than the installed version.
    Downgrade {
        /// Currently installed version.
        current: ReleaseVersion,
        /// Version offered by the manifest.
        target: ReleaseVersion,
    },
    /// Target version is below the manifest's `minimum_version`.
    BelowMinimumVersion {
        /// Version offered by the manifest.
        version: ReleaseVersion,
        /// Minimum version declared by the manifest.
        minimum_version: ReleaseVersion,
    },
    /// Rollback protection was required by policy but absent from the manifest.
    RollbackNonceMissing,
    /// Manifest rollback nonce differs from the expected nonce.
    RollbackNonceMismatch {
        /// Expected nonce.
        expected: String,
        /// Manifest nonce.
        actual: String,
    },
    /// Artifact SHA-256 differs from the manifest hash.
    ArtifactHashMismatch {
        /// Expected lowercase hex hash.
        expected: String,
        /// Actual lowercase hex hash.
        actual: String,
    },
    /// A previous update journal still exists and must be recovered first.
    UpdateInProgress,
    /// Activation was requested without an update journal.
    NoUpdateJournal,
    /// Journal state does not allow the requested operation.
    UnexpectedJournalState(UpdateJournalState),
    /// An installed version directory already exists for the target version.
    InstalledVersionExists(ReleaseVersion),
    /// The active version changed after staging; activation refuses to overwrite it.
    ActiveVersionChanged,
    /// The update journal could not be parsed or validated.
    InvalidJournal(String),
    /// The active version record could not be parsed or validated.
    InvalidActiveRecord(String),
    /// Cryptographic provider failure.
    Crypto(String),
    /// Filesystem operation failed.
    Io(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson(detail) => write!(f, "invalid update manifest JSON: {detail}"),
            Self::InvalidSchema(detail) => write!(f, "invalid update manifest schema: {detail}"),
            Self::UnsupportedSchemaVersion(version) => {
                write!(f, "unsupported update manifest schema version {version}")
            }
            Self::InvalidManifest(detail) => write!(f, "invalid update manifest: {detail}"),
            Self::InvalidVersion(detail) => write!(f, "invalid release version: {detail}"),
            Self::InvalidSignatureEncoding(detail) => {
                write!(f, "invalid manifest signature encoding: {detail}")
            }
            Self::InvalidHex(detail) => write!(f, "invalid hex: {detail}"),
            Self::UnsignedManifest => write!(f, "update manifest is unsigned"),
            Self::NoTrustedSignature => {
                write!(f, "update manifest has no signature from a pinned key")
            }
            Self::SignatureVerificationFailed { key_ids } => write!(
                f,
                "update manifest signature verification failed for pinned keys: {}",
                key_ids.join(", ")
            ),
            Self::WrongChannel { expected, actual } => {
                write!(
                    f,
                    "update manifest channel `{actual}` does not match `{expected}`"
                )
            }
            Self::Downgrade { current, target } => {
                write!(
                    f,
                    "update target {target} is not newer than installed {current}"
                )
            }
            Self::BelowMinimumVersion {
                version,
                minimum_version,
            } => write!(
                f,
                "update version {version} is below minimum_version {minimum_version}"
            ),
            Self::RollbackNonceMissing => {
                write!(
                    f,
                    "update manifest is missing required rollback_protection nonce"
                )
            }
            Self::RollbackNonceMismatch { expected, actual } => write!(
                f,
                "update manifest rollback nonce `{actual}` does not match expected `{expected}`"
            ),
            Self::ArtifactHashMismatch { expected, actual } => write!(
                f,
                "update artifact SHA-256 mismatch: expected {expected}, got {actual}"
            ),
            Self::UpdateInProgress => {
                write!(
                    f,
                    "an update journal already exists; run recover_update first"
                )
            }
            Self::NoUpdateJournal => write!(f, "no staged update journal exists"),
            Self::UnexpectedJournalState(state) => {
                write!(f, "update journal is in unexpected state {state:?}")
            }
            Self::InstalledVersionExists(version) => {
                write!(
                    f,
                    "installed version directory already exists for {version}"
                )
            }
            Self::ActiveVersionChanged => {
                write!(
                    f,
                    "active version changed after update staging; refusing to activate"
                )
            }
            Self::InvalidJournal(detail) => write!(f, "invalid update journal: {detail}"),
            Self::InvalidActiveRecord(detail) => {
                write!(f, "invalid active version record: {detail}")
            }
            Self::Crypto(detail) => write!(f, "update cryptography failure: {detail}"),
            Self::Io(detail) => write!(f, "update filesystem error: {detail}"),
        }
    }
}

impl std::error::Error for UpdateError {}

impl From<std::io::Error> for UpdateError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

/// Strict semantic-style release version `MAJOR.MINOR.PATCH`.
///
/// Each component is a non-negative decimal integer without leading zeros (except
/// `0`), there are exactly three components, and no prefixes, prerelease tags, or
/// build metadata are accepted. Ordering is lexicographic by `(major, minor, patch)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReleaseVersion {
    /// Major component.
    pub major: u64,
    /// Minor component.
    pub minor: u64,
    /// Patch component.
    pub patch: u64,
}

impl ReleaseVersion {
    /// Creates a release version from numeric components.
    pub fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Parses a strict `MAJOR.MINOR.PATCH` version string.
    pub fn parse(raw: &str) -> Result<Self, UpdateError> {
        let mut parts = raw.split('.');
        let major = parse_version_component(parts.next(), raw)?;
        let minor = parse_version_component(parts.next(), raw)?;
        let patch = parse_version_component(parts.next(), raw)?;
        if parts.next().is_some() {
            return Err(UpdateError::InvalidVersion(format!(
                "version `{raw}` must have exactly three components"
            )));
        }
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

fn parse_version_component(part: Option<&str>, raw: &str) -> Result<u64, UpdateError> {
    let part = part.ok_or_else(|| {
        UpdateError::InvalidVersion(format!("version `{raw}` must have three components"))
    })?;
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(UpdateError::InvalidVersion(format!(
            "version `{raw}` components must be decimal digits"
        )));
    }
    if part.len() > 1 && part.starts_with('0') {
        return Err(UpdateError::InvalidVersion(format!(
            "version `{raw}` components must not have leading zeros"
        )));
    }
    part.parse::<u64>().map_err(|_| {
        UpdateError::InvalidVersion(format!("version `{raw}` component is out of range"))
    })
}

impl fmt::Display for ReleaseVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Serialize for ReleaseVersion {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for ReleaseVersion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(<D::Error as DeError>::custom)
    }
}

impl std::str::FromStr for ReleaseVersion {
    type Err = UpdateError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw)
    }
}

/// Optional rollback-protection metadata carried in the signed manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollbackProtection {
    /// Caller-chosen nonce matched against the expected nonce during verification.
    pub nonce: String,
}

impl RollbackProtection {
    fn validate(&self) -> Result<(), UpdateError> {
        if self.nonce.is_empty() || self.nonce.len() > MAX_NONCE_LEN {
            return Err(UpdateError::InvalidManifest(format!(
                "rollback_protection nonce must be 1..={MAX_NONCE_LEN} characters"
            )));
        }
        if !self.nonce.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(UpdateError::InvalidManifest(
                "rollback_protection nonce must be printable ASCII without whitespace".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Signed update manifest payload (everything except the `signatures` array).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateManifest {
    /// Manifest schema version; must equal [`UPDATE_MANIFEST_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Target release version.
    pub version: ReleaseVersion,
    /// Release channel such as `stable` or `beta`.
    pub channel: String,
    /// HTTPS URL of the release artifact.
    pub artifact_url: String,
    /// Safe file name used for the staged and installed artifact.
    pub artifact_file_name: String,
    /// Lowercase hex SHA-256 digest of the artifact bytes.
    pub artifact_sha256: String,
    /// Minimum target version allowed by this manifest.
    pub minimum_version: ReleaseVersion,
    /// Optional rollback-protection nonce.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_protection: Option<RollbackProtection>,
    /// Timestamp string when the manifest was signed (`signed_at`).
    pub signed_at: String,
}

impl UpdateManifest {
    /// Validates schema version and static field syntax.
    pub fn validate(&self) -> Result<(), UpdateError> {
        if self.schema_version != UPDATE_MANIFEST_SCHEMA_VERSION {
            return Err(UpdateError::UnsupportedSchemaVersion(self.schema_version));
        }
        validate_channel(&self.channel)?;
        validate_artifact_url(&self.artifact_url)?;
        validate_artifact_file_name(&self.artifact_file_name)?;
        validate_sha256_hex(&self.artifact_sha256)?;
        validate_signed_at(&self.signed_at)?;
        if let Some(protection) = &self.rollback_protection {
            protection.validate()?;
        }
        Ok(())
    }

    /// Returns the exact canonical bytes covered by manifest signatures.
    ///
    /// The bytes are compact JSON of the manifest object with keys sorted
    /// lexicographically and no trailing newline. See the module documentation.
    pub fn signed_payload(&self) -> Result<Vec<u8>, UpdateError> {
        let value = serde_json::to_value(self)
            .map_err(|err| UpdateError::InvalidJson(format!("serialize manifest: {err}")))?;
        canonical_json_bytes(&value)
    }

    /// Decodes and returns the expected artifact SHA-256 bytes.
    pub fn artifact_sha256_bytes(&self) -> Result<[u8; 32], UpdateError> {
        validate_sha256_hex(&self.artifact_sha256)?;
        let bytes = hex_decode(&self.artifact_sha256)
            .map_err(|err| UpdateError::InvalidManifest(format!("artifact_sha256: {err}")))?;
        if bytes.len() != 32 {
            return Err(UpdateError::InvalidManifest(
                "artifact_sha256 must decode to 32 bytes".to_owned(),
            ));
        }
        let mut out = [0u8; 32];
        out.copy_from_slice(&bytes);
        Ok(out)
    }
}

/// One Ed25519 signature entry in a signed manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestSignature {
    /// Identifier of the pinned public key that produced this signature.
    pub key_id: String,
    /// Lowercase or uppercase hex encoding of the 64-byte Ed25519 signature.
    pub signature: String,
}

impl ManifestSignature {
    /// Builds a signature entry from raw 64-byte Ed25519 signature bytes.
    pub fn from_signature_bytes(key_id: &str, signature: &[u8]) -> Result<Self, UpdateError> {
        validate_key_id(key_id)?;
        if signature.len() != 64 {
            return Err(UpdateError::InvalidSignatureEncoding(format!(
                "key `{key_id}`: expected 64 signature bytes, got {}",
                signature.len()
            )));
        }
        Ok(Self {
            key_id: key_id.to_owned(),
            signature: hex_encode(signature),
        })
    }

    /// Decodes the hex signature into exactly 64 bytes.
    pub fn signature_bytes(&self) -> Result<[u8; 64], UpdateError> {
        let bytes = hex_decode(&self.signature).map_err(|err| {
            UpdateError::InvalidSignatureEncoding(format!("key `{}`: {err}", self.key_id))
        })?;
        if bytes.len() != 64 {
            return Err(UpdateError::InvalidSignatureEncoding(format!(
                "key `{}`: expected 64 signature bytes, got {}",
                self.key_id,
                bytes.len()
            )));
        }
        let mut out = [0u8; 64];
        out.copy_from_slice(&bytes);
        Ok(out)
    }

    fn validate(&self) -> Result<(), UpdateError> {
        validate_key_id(&self.key_id)?;
        self.signature_bytes().map(|_| ())
    }
}

/// A parsed signed manifest: signed payload plus one or more signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedUpdateManifest {
    /// Signed manifest payload.
    pub manifest: UpdateManifest,
    /// Signatures over [`Self::signed_payload`], supporting key rotation.
    pub signatures: Vec<ManifestSignature>,
}

impl SignedUpdateManifest {
    /// Parses and statically validates a signed manifest document.
    ///
    /// Enforces the explicit `schema_version`, rejects unknown fields, validates
    /// every manifest field and signature encoding, rejects duplicate signature
    /// key ids, and rejects unsigned documents.
    pub fn parse(bytes: &[u8]) -> Result<Self, UpdateError> {
        let mut value: Value = serde_json::from_slice(bytes)
            .map_err(|err| UpdateError::InvalidJson(err.to_string()))?;
        let signatures_value = {
            let object = value.as_object_mut().ok_or_else(|| {
                UpdateError::InvalidSchema("manifest must be a JSON object".to_owned())
            })?;
            let raw_schema = object
                .get("schema_version")
                .ok_or_else(|| UpdateError::InvalidSchema("missing schema_version".to_owned()))?;
            let schema_u64 = raw_schema.as_u64().ok_or_else(|| {
                UpdateError::InvalidSchema(
                    "schema_version must be a non-negative integer".to_owned(),
                )
            })?;
            let schema = u32::try_from(schema_u64).map_err(|_| {
                UpdateError::InvalidSchema("schema_version is out of range".to_owned())
            })?;
            if schema != UPDATE_MANIFEST_SCHEMA_VERSION {
                return Err(UpdateError::UnsupportedSchemaVersion(schema));
            }
            object
                .remove("signatures")
                .ok_or_else(|| UpdateError::InvalidSchema("missing signatures".to_owned()))?
        };
        let signatures: Vec<ManifestSignature> = serde_json::from_value(signatures_value)
            .map_err(|err| UpdateError::InvalidSchema(format!("invalid signatures: {err}")))?;
        let manifest: UpdateManifest = serde_json::from_value(value)
            .map_err(|err| UpdateError::InvalidSchema(format!("invalid manifest: {err}")))?;
        manifest.validate()?;
        validate_signatures(&signatures)?;
        if signatures.is_empty() {
            return Err(UpdateError::UnsignedManifest);
        }
        Ok(Self {
            manifest,
            signatures,
        })
    }

    /// Serializes the signed manifest to pretty-printed JSON bytes.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, UpdateError> {
        let mut value = serde_json::to_value(&self.manifest)
            .map_err(|err| UpdateError::InvalidJson(format!("serialize manifest: {err}")))?;
        let object = value.as_object_mut().ok_or_else(|| {
            UpdateError::InvalidSchema("manifest must be a JSON object".to_owned())
        })?;
        let signatures = serde_json::to_value(&self.signatures)
            .map_err(|err| UpdateError::InvalidJson(format!("serialize signatures: {err}")))?;
        object.insert("signatures".to_owned(), signatures);
        serde_json::to_vec_pretty(&value)
            .map_err(|err| UpdateError::InvalidJson(format!("serialize manifest: {err}")))
    }

    /// Returns the exact canonical bytes covered by signatures.
    pub fn signed_payload(&self) -> Result<Vec<u8>, UpdateError> {
        self.manifest.signed_payload()
    }
}

/// Verification policy supplied by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdatePolicy<'a> {
    /// Currently installed version; target must be strictly newer.
    pub current_version: &'a ReleaseVersion,
    /// Channel the caller is willing to install.
    pub channel: &'a str,
    /// Optional expected rollback-protection nonce.
    pub rollback_nonce: Option<&'a str>,
}

impl<'a> UpdatePolicy<'a> {
    /// Creates a policy for `current_version` and `channel` without a rollback nonce.
    pub fn new(current_version: &'a ReleaseVersion, channel: &'a str) -> Self {
        Self {
            current_version,
            channel,
            rollback_nonce: None,
        }
    }

    /// Requires the manifest's `rollback_protection.nonce` to equal `nonce`.
    #[must_use]
    pub fn with_rollback_nonce(mut self, nonce: &'a str) -> Self {
        self.rollback_nonce = Some(nonce);
        self
    }
}

/// Result of successful manifest verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedUpdate {
    manifest: UpdateManifest,
    verified_key_id: String,
}

impl VerifiedUpdate {
    /// Returns the verified manifest.
    pub fn manifest(&self) -> &UpdateManifest {
        &self.manifest
    }

    /// Returns the id of the pinned key whose signature verified.
    pub fn verified_key_id(&self) -> &str {
        &self.verified_key_id
    }

    /// Consumes this value and returns the verified manifest.
    pub fn into_manifest(self) -> UpdateManifest {
        self.manifest
    }
}

/// Canonical JSON serialization with sorted object keys and no insignificant whitespace.
pub fn canonical_json_bytes(value: &Value) -> Result<Vec<u8>, UpdateError> {
    let mut out = Vec::new();
    write_canonical_json(value, &mut out)?;
    Ok(out)
}

fn write_canonical_json(value: &Value, out: &mut Vec<u8>) -> Result<(), UpdateError> {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(flag) => out.extend_from_slice(if *flag { b"true" } else { b"false" }),
        Value::Number(number) => out.extend_from_slice(number.to_string().as_bytes()),
        Value::String(text) => {
            let encoded = serde_json::to_string(text)
                .map_err(|err| UpdateError::InvalidJson(format!("encode string: {err}")))?;
            out.extend_from_slice(encoded.as_bytes());
        }
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_canonical_json(item, out)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable();
            out.push(b'{');
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                let encoded_key = serde_json::to_string(key.as_str())
                    .map_err(|err| UpdateError::InvalidJson(format!("encode key: {err}")))?;
                out.extend_from_slice(encoded_key.as_bytes());
                out.push(b':');
                let item = map.get(key.as_str()).ok_or_else(|| {
                    UpdateError::InvalidJson(
                        "missing object key during canonicalization".to_owned(),
                    )
                })?;
                write_canonical_json(item, out)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

/// Encodes bytes as lowercase hex.
pub fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// Decodes a hex string (either case) into bytes.
pub fn hex_decode(raw: &str) -> Result<Vec<u8>, UpdateError> {
    let bytes = raw.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err(UpdateError::InvalidHex(format!(
            "odd hex length {}",
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let Some(high) = hex_nibble(pair[0]) else {
            return Err(UpdateError::InvalidHex("non-hex character".to_owned()));
        };
        let Some(low) = hex_nibble(pair[1]) else {
            return Err(UpdateError::InvalidHex("non-hex character".to_owned()));
        };
        out.push((high << 4) | low);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Returns the lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_encode(&digest[..])
}

fn validate_channel(channel: &str) -> Result<(), UpdateError> {
    if channel.is_empty() || channel.len() > MAX_CHANNEL_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "channel must be 1..={MAX_CHANNEL_LEN} characters"
        )));
    }
    if !channel
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(UpdateError::InvalidManifest(
            "channel must contain only ASCII letters, digits, '-', '_', or '.'".to_owned(),
        ));
    }
    Ok(())
}

fn validate_artifact_url(url: &str) -> Result<(), UpdateError> {
    if url.is_empty() || url.len() > MAX_URL_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "artifact_url must be 1..={MAX_URL_LEN} characters"
        )));
    }
    if !url.starts_with("https://") || url.len() <= "https://".len() {
        return Err(UpdateError::InvalidManifest(
            "artifact_url must be an https:// URL".to_owned(),
        ));
    }
    if !url.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(UpdateError::InvalidManifest(
            "artifact_url must be printable ASCII without whitespace".to_owned(),
        ));
    }
    Ok(())
}

fn validate_artifact_file_name(name: &str) -> Result<(), UpdateError> {
    if name.is_empty() || name.len() > MAX_FILE_NAME_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "artifact_file_name must be 1..={MAX_FILE_NAME_LEN} characters"
        )));
    }
    if name == "." || name == ".." || name.starts_with('.') || name.ends_with('.') {
        return Err(UpdateError::InvalidManifest(
            "artifact_file_name must be a plain file name".to_owned(),
        ));
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err(UpdateError::InvalidManifest(
            "artifact_file_name must contain only ASCII letters, digits, '.', '-', or '_'"
                .to_owned(),
        ));
    }
    if !name.bytes().any(|byte| byte.is_ascii_alphanumeric()) {
        return Err(UpdateError::InvalidManifest(
            "artifact_file_name must contain an alphanumeric character".to_owned(),
        ));
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    if is_reserved_windows_name(&stem) {
        return Err(UpdateError::InvalidManifest(
            "artifact_file_name uses a reserved device name".to_owned(),
        ));
    }
    Ok(())
}

fn is_reserved_windows_name(stem: &str) -> bool {
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|suffix| {
                suffix.len() == 1 && suffix.bytes().all(|b| (b'1'..=b'9').contains(&b))
            })
}

fn validate_sha256_hex(raw: &str) -> Result<(), UpdateError> {
    if raw.len() != 64
        || !raw
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(UpdateError::InvalidManifest(
            "artifact_sha256 must be 64 lowercase hex characters".to_owned(),
        ));
    }
    Ok(())
}

fn validate_signed_at(raw: &str) -> Result<(), UpdateError> {
    if raw.is_empty() || raw.len() > MAX_SIGNED_AT_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "signed_at must be 1..={MAX_SIGNED_AT_LEN} characters"
        )));
    }
    if !raw.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(UpdateError::InvalidManifest(
            "signed_at must be printable ASCII without whitespace".to_owned(),
        ));
    }
    Ok(())
}

fn validate_key_id(key_id: &str) -> Result<(), UpdateError> {
    if key_id.is_empty() || key_id.len() > MAX_KEY_ID_LEN {
        return Err(UpdateError::InvalidManifest(format!(
            "signature key_id must be 1..={MAX_KEY_ID_LEN} characters"
        )));
    }
    if !key_id.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'@')
    }) {
        return Err(UpdateError::InvalidManifest(
            "signature key_id contains invalid characters".to_owned(),
        ));
    }
    Ok(())
}

fn validate_signatures(signatures: &[ManifestSignature]) -> Result<(), UpdateError> {
    let mut seen = BTreeSet::new();
    for signature in signatures {
        signature.validate()?;
        if !seen.insert(signature.key_id.as_str()) {
            return Err(UpdateError::InvalidManifest(format!(
                "duplicate signature for key `{}`",
                signature.key_id
            )));
        }
    }
    Ok(())
}

/// Verifies that at least one signature validates under a pinned key.
///
/// Unknown key ids are ignored so manifests may carry signatures for keys a
/// client has not pinned yet. Returns the key id of the matching signature.
pub fn verify_manifest_signatures(
    signed: &SignedUpdateManifest,
    trusted_keys: &TrustedUpdateKeys,
) -> Result<String, UpdateError> {
    signed.manifest.validate()?;
    validate_signatures(&signed.signatures)?;
    if signed.signatures.is_empty() {
        return Err(UpdateError::UnsignedManifest);
    }
    let payload = signed.signed_payload()?;
    let mut attempted = Vec::new();
    for signature in &signed.signatures {
        let Some(public_key) = trusted_keys.get(&signature.key_id) else {
            continue;
        };
        attempted.push(signature.key_id.clone());
        let signature_bytes = signature.signature_bytes()?;
        let verifier = UnparsedPublicKey::new(&ED25519, public_key.as_slice());
        if verifier.verify(&payload[..], &signature_bytes[..]).is_ok() {
            return Ok(signature.key_id.clone());
        }
    }
    if attempted.is_empty() {
        Err(UpdateError::NoTrustedSignature)
    } else {
        Err(UpdateError::SignatureVerificationFailed { key_ids: attempted })
    }
}

/// Verifies signatures, channel, version ordering, minimum version, and rollback nonce.
///
/// Signature verification happens before trusting any manifest field for policy
/// checks. Rejects unsigned or tampered manifests, wrong channels, downgrades
/// (`target <= current`), target versions below `minimum_version`, and missing or
/// mismatched rollback nonces when policy requires one.
pub fn verify_signed_manifest(
    signed: &SignedUpdateManifest,
    trusted_keys: &TrustedUpdateKeys,
    policy: &UpdatePolicy<'_>,
) -> Result<VerifiedUpdate, UpdateError> {
    let verified_key_id = verify_manifest_signatures(signed, trusted_keys)?;
    let manifest = &signed.manifest;
    if manifest.channel != policy.channel {
        return Err(UpdateError::WrongChannel {
            expected: policy.channel.to_owned(),
            actual: manifest.channel.clone(),
        });
    }
    if manifest.version <= *policy.current_version {
        return Err(UpdateError::Downgrade {
            current: *policy.current_version,
            target: manifest.version,
        });
    }
    if manifest.version < manifest.minimum_version {
        return Err(UpdateError::BelowMinimumVersion {
            version: manifest.version,
            minimum_version: manifest.minimum_version,
        });
    }
    if let Some(expected) = policy.rollback_nonce {
        match &manifest.rollback_protection {
            Some(protection) if protection.nonce == expected => {}
            Some(protection) => {
                return Err(UpdateError::RollbackNonceMismatch {
                    expected: expected.to_owned(),
                    actual: protection.nonce.clone(),
                });
            }
            None => return Err(UpdateError::RollbackNonceMissing),
        }
    }
    Ok(VerifiedUpdate {
        manifest: manifest.clone(),
        verified_key_id,
    })
}

/// Computes the SHA-256 of `artifact` and requires it to match the manifest hash.
pub fn verify_artifact_bytes(
    manifest: &UpdateManifest,
    artifact: &[u8],
) -> Result<(), UpdateError> {
    let expected = manifest.artifact_sha256_bytes()?;
    let actual = Sha256::digest(artifact);
    if actual[..] != expected[..] {
        return Err(UpdateError::ArtifactHashMismatch {
            expected: hex_encode(&expected),
            actual: hex_encode(&actual[..]),
        });
    }
    Ok(())
}

/// Computes the SHA-256 of the file at `path` and requires it to match the manifest hash.
pub fn verify_artifact_file(manifest: &UpdateManifest, path: &Path) -> Result<(), UpdateError> {
    let expected = manifest.artifact_sha256_bytes()?;
    let actual = compute_file_sha256(path)?;
    if actual != expected {
        return Err(UpdateError::ArtifactHashMismatch {
            expected: hex_encode(&expected),
            actual: hex_encode(&actual),
        });
    }
    Ok(())
}

fn compute_file_sha256(path: &Path) -> Result<[u8; 32], UpdateError> {
    let mut file = File::open(path)
        .map_err(|err| UpdateError::Io(format!("failed to open {}: {err}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; COPY_BUFFER_BYTES];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| UpdateError::Io(format!("failed to read {}: {err}", path.display())))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest[..]);
    Ok(out)
}

/// State machine recorded in `journal.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateJournalState {
    /// Journal written before artifact staging completed.
    Staging,
    /// Artifact verified and atomically placed in the versioned staging directory.
    Staged,
    /// Activation started; active pointer and installed version may be partially updated.
    Activating,
    /// Activation committed; only cleanup remains.
    Activated,
}

/// Crash-recovery record for an in-flight staged or activated update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateJournal {
    /// Journal schema version; must equal [`UPDATE_STATE_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Current transaction state.
    pub state: UpdateJournalState,
    /// Version being staged or activated.
    pub target_version: ReleaseVersion,
    /// Staged or installed artifact file name.
    pub artifact_file_name: String,
    /// Expected lowercase hex SHA-256 of the artifact.
    pub artifact_sha256: String,
    /// Active version record observed before staging, restored on activation rollback.
    #[serde(default)]
    pub previous_active: Option<ActiveVersionRecord>,
}

impl UpdateJournal {
    fn new(
        state: UpdateJournalState,
        manifest: &UpdateManifest,
        previous_active: Option<ActiveVersionRecord>,
    ) -> Self {
        Self {
            schema_version: UPDATE_STATE_SCHEMA_VERSION,
            state,
            target_version: manifest.version,
            artifact_file_name: manifest.artifact_file_name.clone(),
            artifact_sha256: manifest.artifact_sha256.clone(),
            previous_active,
        }
    }
}

fn validate_journal(journal: &UpdateJournal) -> Result<(), UpdateError> {
    if journal.schema_version != UPDATE_STATE_SCHEMA_VERSION {
        return Err(UpdateError::InvalidJournal(format!(
            "unsupported journal schema version {}",
            journal.schema_version
        )));
    }
    validate_artifact_file_name(&journal.artifact_file_name)
        .map_err(|err| UpdateError::InvalidJournal(err.to_string()))?;
    validate_sha256_hex(&journal.artifact_sha256)
        .map_err(|err| UpdateError::InvalidJournal(err.to_string()))?;
    if let Some(previous) = &journal.previous_active {
        previous
            .validate()
            .map_err(|err| UpdateError::InvalidJournal(err.to_string()))?;
    }
    Ok(())
}

/// Pointer record for the currently active installed version (`active.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveVersionRecord {
    /// Active record schema version; must equal [`UPDATE_STATE_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Active release version.
    pub version: ReleaseVersion,
    /// Installed artifact file name.
    pub artifact_file_name: String,
    /// Lowercase hex SHA-256 of the active artifact.
    pub artifact_sha256: String,
}

impl ActiveVersionRecord {
    fn validate(&self) -> Result<(), UpdateError> {
        if self.schema_version != UPDATE_STATE_SCHEMA_VERSION {
            return Err(UpdateError::InvalidActiveRecord(format!(
                "unsupported active record schema version {}",
                self.schema_version
            )));
        }
        validate_artifact_file_name(&self.artifact_file_name)
            .map_err(|err| UpdateError::InvalidActiveRecord(err.to_string()))?;
        validate_sha256_hex(&self.artifact_sha256)
            .map_err(|err| UpdateError::InvalidActiveRecord(err.to_string()))?;
        Ok(())
    }
}

/// Result of staging a verified update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedUpdate {
    /// Staged target version.
    pub version: ReleaseVersion,
    /// Staged artifact file name.
    pub artifact_file_name: String,
    /// Expected lowercase hex SHA-256.
    pub artifact_sha256: String,
    /// Final path of the verified artifact inside the versioned staging directory.
    pub staged_path: PathBuf,
}

/// Result of [`recover_update`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateRecoveryReport {
    /// No journal existed; nothing to recover.
    NoJournal,
    /// Incomplete staging was removed; active version was left untouched.
    RolledBackStaging {
        /// Version whose staged files were removed.
        target_version: ReleaseVersion,
    },
    /// Incomplete activation was rolled back to the previous active version.
    RolledBackActivation {
        /// Version whose partially installed directory and staging were removed.
        target_version: ReleaseVersion,
        /// Version restored as active, or `None` when no active version existed.
        restored_version: Option<ReleaseVersion>,
    },
    /// Committed activation cleanup was completed; active version remains in place.
    CompletedActivationCleanup {
        /// Active version observed after cleanup.
        active_version: Option<ReleaseVersion>,
    },
}

fn journal_path(root: &Path) -> PathBuf {
    root.join(JOURNAL_FILE_NAME)
}

fn active_path(root: &Path) -> PathBuf {
    root.join(ACTIVE_FILE_NAME)
}

fn staging_root(root: &Path) -> PathBuf {
    root.join(STAGING_DIR_NAME)
}

fn versions_root(root: &Path) -> PathBuf {
    root.join(VERSIONS_DIR_NAME)
}

fn staging_version_dir(root: &Path, version: &ReleaseVersion) -> PathBuf {
    staging_root(root).join(version.to_string())
}

fn version_dir(root: &Path, version: &ReleaseVersion) -> PathBuf {
    versions_root(root).join(version.to_string())
}

fn write_journal(root: &Path, journal: &UpdateJournal) -> Result<(), UpdateError> {
    let bytes = serde_json::to_vec_pretty(journal)
        .map_err(|err| UpdateError::InvalidJournal(format!("serialize journal: {err}")))?;
    atomic_write_file(&journal_path(root), &bytes).map_err(UpdateError::Io)
}

/// Reads and validates the update journal if present.
pub fn read_update_journal(root: &Path) -> Result<Option<UpdateJournal>, UpdateError> {
    let path = journal_path(root);
    match fs::read(&path) {
        Ok(bytes) => {
            let journal: UpdateJournal = serde_json::from_slice(&bytes)
                .map_err(|err| UpdateError::InvalidJournal(format!("parse journal: {err}")))?;
            validate_journal(&journal)?;
            Ok(Some(journal))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(UpdateError::Io(format!(
            "failed to read journal {}: {err}",
            path.display()
        ))),
    }
}

/// Reads and validates the active version record if present.
pub fn read_active_version(root: &Path) -> Result<Option<ActiveVersionRecord>, UpdateError> {
    let path = active_path(root);
    match fs::read(&path) {
        Ok(bytes) => {
            let record: ActiveVersionRecord = serde_json::from_slice(&bytes).map_err(|err| {
                UpdateError::InvalidActiveRecord(format!("parse active record: {err}"))
            })?;
            record.validate()?;
            Ok(Some(record))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(UpdateError::Io(format!(
            "failed to read active record {}: {err}",
            path.display()
        ))),
    }
}

fn write_active_record(root: &Path, record: &ActiveVersionRecord) -> Result<(), UpdateError> {
    record.validate()?;
    let bytes = serde_json::to_vec_pretty(record).map_err(|err| {
        UpdateError::InvalidActiveRecord(format!("serialize active record: {err}"))
    })?;
    atomic_write_file(&active_path(root), &bytes).map_err(UpdateError::Io)
}

/// Returns the path of the active artifact for a validated active version record.
pub fn active_artifact_path(
    root: &Path,
    record: &ActiveVersionRecord,
) -> Result<PathBuf, UpdateError> {
    record.validate()?;
    Ok(version_dir(root, &record.version).join(&record.artifact_file_name))
}

fn ensure_no_journal(root: &Path) -> Result<(), UpdateError> {
    if read_update_journal(root)?.is_some() {
        return Err(UpdateError::UpdateInProgress);
    }
    Ok(())
}

fn remove_dir_if_exists(path: &Path) -> Result<(), UpdateError> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(UpdateError::Io(format!(
            "failed to remove {}: {err}",
            path.display()
        ))),
    }
}

fn remove_file_if_exists(path: &Path) -> Result<(), UpdateError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(UpdateError::Io(format!(
            "failed to remove {}: {err}",
            path.display()
        ))),
    }
}

fn cleanup_staging_version(root: &Path, version: &ReleaseVersion) -> Result<(), UpdateError> {
    remove_dir_if_exists(&staging_version_dir(root, version))?;
    let _ = fs::remove_dir(staging_root(root));
    Ok(())
}

fn cleanup_after_commit(root: &Path, version: &ReleaseVersion) {
    let _ = fs::remove_dir_all(staging_version_dir(root, version));
    let _ = fs::remove_dir(staging_root(root));
    let _ = fs::remove_file(journal_path(root));
}

fn rollback_failed_staging(root: &Path, version: &ReleaseVersion) {
    let _ = fs::remove_dir_all(staging_version_dir(root, version));
    let _ = fs::remove_dir(staging_root(root));
    let _ = fs::remove_file(journal_path(root));
}

/// Verifies the artifact bytes and stages them into the versioned staging directory.
///
/// The manifest signature must already have been verified (this function accepts
/// only a [`VerifiedUpdate`]). The SHA-256 of `artifact` is checked before any
/// journal or staging file is written. On success a journal in state `Staged`
/// remains for [`activate_staged_update`] or [`recover_update`]; the active
/// version is never modified.
pub fn stage_update(
    update_root: &Path,
    verified: &VerifiedUpdate,
    artifact: &[u8],
) -> Result<StagedUpdate, UpdateError> {
    let manifest = verified.manifest();
    manifest.validate()?;
    verify_artifact_bytes(manifest, artifact)?;
    ensure_no_journal(update_root)?;
    let previous_active = read_active_version(update_root)?;
    let mut journal = UpdateJournal::new(UpdateJournalState::Staging, manifest, previous_active);
    write_journal(update_root, &journal)?;

    let staging_dir = staging_version_dir(update_root, &manifest.version);
    let staged_path = staging_dir.join(&manifest.artifact_file_name);
    if let Err(err) = atomic_write_file(&staged_path, artifact).map_err(UpdateError::Io) {
        rollback_failed_staging(update_root, &manifest.version);
        return Err(err);
    }
    journal.state = UpdateJournalState::Staged;
    if let Err(err) = write_journal(update_root, &journal) {
        rollback_failed_staging(update_root, &manifest.version);
        return Err(err);
    }
    Ok(StagedUpdate {
        version: manifest.version,
        artifact_file_name: manifest.artifact_file_name.clone(),
        artifact_sha256: manifest.artifact_sha256.clone(),
        staged_path,
    })
}

/// Streams an artifact file, verifies its SHA-256, and stages it into the versioned staging directory.
///
/// Bytes are hashed while copied to a temporary file inside the staging directory;
/// the file is synced and atomically renamed to its final staged name only after
/// the hash matches. On mismatch or I/O failure, temporary and staged files and
/// the journal are removed, and the active version is untouched.
pub fn stage_update_from_file(
    update_root: &Path,
    verified: &VerifiedUpdate,
    artifact_path: &Path,
) -> Result<StagedUpdate, UpdateError> {
    let manifest = verified.manifest();
    manifest.validate()?;
    ensure_no_journal(update_root)?;
    let previous_active = read_active_version(update_root)?;
    let mut journal = UpdateJournal::new(UpdateJournalState::Staging, manifest, previous_active);
    write_journal(update_root, &journal)?;

    let staging_dir = staging_version_dir(update_root, &manifest.version);
    let staged_path = staging_dir.join(&manifest.artifact_file_name);
    let result = stream_artifact_into_staging(
        artifact_path,
        &staging_dir,
        &staged_path,
        &manifest.artifact_file_name,
        &manifest.artifact_sha256,
    );
    let staged_path = match result {
        Ok(()) => staged_path,
        Err(err) => {
            rollback_failed_staging(update_root, &manifest.version);
            return Err(err);
        }
    };
    journal.state = UpdateJournalState::Staged;
    if let Err(err) = write_journal(update_root, &journal) {
        rollback_failed_staging(update_root, &manifest.version);
        return Err(err);
    }
    Ok(StagedUpdate {
        version: manifest.version,
        artifact_file_name: manifest.artifact_file_name.clone(),
        artifact_sha256: manifest.artifact_sha256.clone(),
        staged_path,
    })
}

fn create_staging_temp_file(dir: &Path, stem: &str) -> Result<(PathBuf, File), UpdateError> {
    fs::create_dir_all(dir)
        .map_err(|err| UpdateError::Io(format!("failed to create {}: {err}", dir.display())))?;
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = STAGING_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".{stem}.{pid}.{seq}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(UpdateError::Io(format!(
                    "failed to create temp file in {}: {err}",
                    dir.display()
                )));
            }
        }
    }
    Err(UpdateError::Io(format!(
        "failed to allocate unique staging temp file in {}",
        dir.display()
    )))
}

fn stream_artifact_into_staging(
    artifact_path: &Path,
    staging_dir: &Path,
    staged_path: &Path,
    file_name: &str,
    expected_hex: &str,
) -> Result<(), UpdateError> {
    let expected = decode_expected_hash(expected_hex)?;
    let mut source = File::open(artifact_path).map_err(|err| {
        UpdateError::Io(format!("failed to open {}: {err}", artifact_path.display()))
    })?;
    let (temp_path, mut temp) = create_staging_temp_file(staging_dir, file_name)?;
    let result = copy_and_hash(&mut source, &mut temp, &expected, artifact_path);
    if let Err(err) = result {
        drop(temp);
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }
    if let Err(err) = temp.sync_all() {
        drop(temp);
        let _ = fs::remove_file(&temp_path);
        return Err(UpdateError::Io(format!(
            "failed to sync temp file {}: {err}",
            temp_path.display()
        )));
    }
    drop(temp);
    if let Err(err) = fs::rename(&temp_path, staged_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(UpdateError::Io(format!(
            "failed to rename {} to {}: {err}",
            temp_path.display(),
            staged_path.display()
        )));
    }
    Ok(())
}

fn decode_expected_hash(expected_hex: &str) -> Result<[u8; 32], UpdateError> {
    validate_sha256_hex(expected_hex)?;
    let bytes = hex_decode(expected_hex)?;
    if bytes.len() != 32 {
        return Err(UpdateError::InvalidManifest(
            "artifact_sha256 must decode to 32 bytes".to_owned(),
        ));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn copy_and_hash(
    source: &mut File,
    temp: &mut File,
    expected: &[u8; 32],
    artifact_path: &Path,
) -> Result<(), UpdateError> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; COPY_BUFFER_BYTES];
    loop {
        let read = source.read(&mut buffer).map_err(|err| {
            UpdateError::Io(format!("failed to read {}: {err}", artifact_path.display()))
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        temp.write_all(&buffer[..read])
            .map_err(|err| UpdateError::Io(format!("failed to write staging temp: {err}")))?;
    }
    let digest = hasher.finalize();
    if digest[..] != expected[..] {
        return Err(UpdateError::ArtifactHashMismatch {
            expected: hex_encode(expected),
            actual: hex_encode(&digest[..]),
        });
    }
    Ok(())
}

/// Verifies and activates the staged update, atomically swapping `active.json`.
///
/// Requires a valid journal in state `Staged`, re-verifies the staged artifact
/// hash before promotion, refuses if the active version changed since staging,
/// and promotes the artifact with an atomic rename into `versions/<version>/`.
/// The previous version directory is retained. On failure after the journal
/// transitions to `Activating`, subsequent [`recover_update`] rolls back safely.
pub fn activate_staged_update(update_root: &Path) -> Result<ActiveVersionRecord, UpdateError> {
    let mut journal = read_update_journal(update_root)?.ok_or(UpdateError::NoUpdateJournal)?;
    if journal.state != UpdateJournalState::Staged {
        return Err(UpdateError::UnexpectedJournalState(journal.state));
    }
    let staged_path =
        staging_version_dir(update_root, &journal.target_version).join(&journal.artifact_file_name);
    let expected_hash = decode_expected_hash(&journal.artifact_sha256)?;
    let actual_hash = compute_file_sha256(&staged_path).map_err(|err| match err {
        UpdateError::Io(detail) => UpdateError::Io(format!(
            "staged artifact {} is unavailable: {detail}",
            staged_path.display()
        )),
        other => other,
    })?;
    if actual_hash != expected_hash {
        return Err(UpdateError::ArtifactHashMismatch {
            expected: hex_encode(&expected_hash),
            actual: hex_encode(&actual_hash),
        });
    }
    let current_active = read_active_version(update_root)?;
    if current_active != journal.previous_active {
        return Err(UpdateError::ActiveVersionChanged);
    }
    let installed_dir = version_dir(update_root, &journal.target_version);
    if installed_dir.exists() {
        return Err(UpdateError::InstalledVersionExists(journal.target_version));
    }
    journal.state = UpdateJournalState::Activating;
    write_journal(update_root, &journal)?;

    fs::create_dir_all(&installed_dir).map_err(|err| {
        UpdateError::Io(format!(
            "failed to create {}: {err}",
            installed_dir.display()
        ))
    })?;
    let installed_path = installed_dir.join(&journal.artifact_file_name);
    fs::rename(&staged_path, &installed_path).map_err(|err| {
        UpdateError::Io(format!(
            "failed to promote {} to {}: {err}",
            staged_path.display(),
            installed_path.display()
        ))
    })?;
    let record = ActiveVersionRecord {
        schema_version: UPDATE_STATE_SCHEMA_VERSION,
        version: journal.target_version,
        artifact_file_name: journal.artifact_file_name.clone(),
        artifact_sha256: journal.artifact_sha256.clone(),
    };
    write_active_record(update_root, &record)?;
    journal.state = UpdateJournalState::Activated;
    write_journal(update_root, &journal)?;
    cleanup_after_commit(update_root, &journal.target_version);
    Ok(record)
}

/// Recovers from an interrupted staging or activation transaction using `journal.json`.
///
/// * `Staging` / `Staged`: removes staged files and the journal; active version is untouched.
/// * `Activating`: removes the partially installed target version directory, restores
///   the recorded previous active pointer (or removes `active.json` if none existed),
///   cleans staging, and removes the journal.
/// * `Activated`: finishes cleanup while keeping the new active version.
///
/// Calling this when no journal exists returns [`UpdateRecoveryReport::NoJournal`],
/// so repeated recovery is idempotent.
pub fn recover_update(update_root: &Path) -> Result<UpdateRecoveryReport, UpdateError> {
    let Some(journal) = read_update_journal(update_root)? else {
        return Ok(UpdateRecoveryReport::NoJournal);
    };
    match journal.state {
        UpdateJournalState::Staging | UpdateJournalState::Staged => {
            cleanup_staging_version(update_root, &journal.target_version)?;
            remove_file_if_exists(&journal_path(update_root))?;
            Ok(UpdateRecoveryReport::RolledBackStaging {
                target_version: journal.target_version,
            })
        }
        UpdateJournalState::Activating => {
            let previous_version = journal
                .previous_active
                .as_ref()
                .map(|record| record.version);
            if previous_version != Some(journal.target_version) {
                remove_dir_if_exists(&version_dir(update_root, &journal.target_version))?;
            }
            if let Some(previous) = &journal.previous_active {
                write_active_record(update_root, previous)?;
            } else {
                remove_file_if_exists(&active_path(update_root))?;
            }
            cleanup_staging_version(update_root, &journal.target_version)?;
            remove_file_if_exists(&journal_path(update_root))?;
            Ok(UpdateRecoveryReport::RolledBackActivation {
                target_version: journal.target_version,
                restored_version: previous_version,
            })
        }
        UpdateJournalState::Activated => {
            cleanup_staging_version(update_root, &journal.target_version)?;
            remove_file_if_exists(&journal_path(update_root))?;
            let active_version = read_active_version(update_root)?.map(|record| record.version);
            Ok(UpdateRecoveryReport::CompletedActivationCleanup { active_version })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::Value;

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Result<Self, UpdateError> {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "openagent-update-test-{label}-{}-{seq}",
                std::process::id()
            ));
            if path.exists() {
                fs::remove_dir_all(&path)?;
            }
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    struct TestKey {
        key_id: String,
        key_pair: Ed25519KeyPair,
        public_key: Vec<u8>,
    }

    impl TestKey {
        fn generate(key_id: &str) -> Result<Self, UpdateError> {
            let rng = SystemRandom::new();
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| {
                UpdateError::Crypto("failed to generate test Ed25519 key".to_owned())
            })?;
            let key_pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| {
                UpdateError::Crypto("failed to parse generated test Ed25519 key".to_owned())
            })?;
            let public_key = key_pair.public_key().as_ref().to_vec();
            Ok(Self {
                key_id: key_id.to_owned(),
                key_pair,
                public_key,
            })
        }

        fn sign(&self, manifest: &UpdateManifest) -> Result<ManifestSignature, UpdateError> {
            let payload = manifest.signed_payload()?;
            let signature = self.key_pair.sign(&payload);
            ManifestSignature::from_signature_bytes(&self.key_id, signature.as_ref())
        }
    }

    fn keys_map(keys: &[&TestKey]) -> TrustedUpdateKeys {
        keys.iter()
            .map(|key| (key.key_id.clone(), key.public_key.clone()))
            .collect()
    }

    fn test_manifest(
        version: &str,
        minimum: &str,
        channel: &str,
        artifact: &[u8],
        file_name: &str,
    ) -> Result<UpdateManifest, UpdateError> {
        Ok(UpdateManifest {
            schema_version: UPDATE_MANIFEST_SCHEMA_VERSION,
            version: ReleaseVersion::parse(version)?,
            channel: channel.to_owned(),
            artifact_url: format!("https://example.invalid/{file_name}"),
            artifact_file_name: file_name.to_owned(),
            artifact_sha256: sha256_hex(artifact),
            minimum_version: ReleaseVersion::parse(minimum)?,
            rollback_protection: Some(RollbackProtection {
                nonce: "nonce-1".to_owned(),
            }),
            signed_at: "2026-12-23T00:00:00Z".to_owned(),
        })
    }

    fn signed_bytes(manifest: &UpdateManifest, keys: &[&TestKey]) -> Result<Vec<u8>, UpdateError> {
        let mut signatures = Vec::with_capacity(keys.len());
        for key in keys {
            signatures.push(key.sign(manifest)?);
        }
        let signed = SignedUpdateManifest {
            manifest: manifest.clone(),
            signatures,
        };
        signed.to_json_bytes()
    }

    fn parse_and_verify(
        bytes: &[u8],
        trusted: &TrustedUpdateKeys,
        policy: &UpdatePolicy<'_>,
    ) -> Result<VerifiedUpdate, UpdateError> {
        let parsed = SignedUpdateManifest::parse(bytes)?;
        verify_signed_manifest(&parsed, trusted, policy)
    }

    fn parse_json_value(bytes: &[u8]) -> Result<Value, UpdateError> {
        serde_json::from_slice(bytes).map_err(|err| UpdateError::InvalidJson(err.to_string()))
    }

    fn to_json_bytes(value: &Value) -> Result<Vec<u8>, UpdateError> {
        serde_json::to_vec(value).map_err(|err| UpdateError::InvalidJson(err.to_string()))
    }

    #[test]
    fn accepts_valid_signed_manifest() -> Result<(), UpdateError> {
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact = b"release-binary-2.0.0";
        let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
        let bytes = signed_bytes(&manifest, &[&key])?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
        let verified = parse_and_verify(&bytes, &trusted, &policy)?;
        assert_eq!(verified.manifest(), &manifest);
        assert_eq!(verified.verified_key_id(), "release-2026");
        verify_artifact_bytes(verified.manifest(), artifact)?;
        Ok(())
    }

    #[test]
    fn canonical_signed_payload_is_sorted_and_stable() -> Result<(), UpdateError> {
        let artifact = b"abc";
        let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
        let payload = manifest.signed_payload()?;
        let text = String::from_utf8(payload.clone())
            .map_err(|err| UpdateError::InvalidJson(err.to_string()))?;
        assert!(text.starts_with("{\"artifact_file_name\":\"app.exe\",\"artifact_sha256\":"));
        let value = parse_json_value(&payload)?;
        assert_eq!(canonical_json_bytes(&value)?, payload);
        let other_key = TestKey::generate("release-2026")?;
        let reparsed = SignedUpdateManifest::parse(&signed_bytes(&manifest, &[&other_key])?)?;
        assert_eq!(reparsed.signed_payload()?, payload);
        Ok(())
    }

    #[test]
    fn rejects_unsigned_and_tampered_manifest() -> Result<(), UpdateError> {
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact = b"release-binary-2.0.0";
        let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");

        let unsigned = SignedUpdateManifest {
            manifest: manifest.clone(),
            signatures: Vec::new(),
        };
        assert_eq!(
            verify_signed_manifest(&unsigned, &trusted, &policy),
            Err(UpdateError::UnsignedManifest)
        );

        let bytes = signed_bytes(&manifest, &[&key])?;
        assert!(parse_and_verify(&bytes, &trusted, &policy).is_ok());

        let mut value = parse_json_value(&bytes)?;
        let object = value.as_object_mut().ok_or_else(|| {
            UpdateError::InvalidSchema("test manifest is not an object".to_owned())
        })?;
        object.insert("version".to_owned(), Value::String("9.9.9".to_owned()));
        let tampered = to_json_bytes(&value)?;
        assert!(matches!(
            parse_and_verify(&tampered, &trusted, &policy),
            Err(UpdateError::SignatureVerificationFailed { .. })
        ));

        let mut bad_scheme = parse_json_value(&bytes)?;
        let object = bad_scheme.as_object_mut().ok_or_else(|| {
            UpdateError::InvalidSchema("test manifest is not an object".to_owned())
        })?;
        object.insert("schema_version".to_owned(), Value::from(2));
        let bad_scheme_bytes = to_json_bytes(&bad_scheme)?;
        assert_eq!(
            SignedUpdateManifest::parse(&bad_scheme_bytes),
            Err(UpdateError::UnsupportedSchemaVersion(2))
        );
        Ok(())
    }

    #[test]
    fn rejects_tampered_artifact_before_staging() -> Result<(), UpdateError> {
        let dir = TestDir::new("artifact")?;
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact = b"release-binary-2.0.0";
        let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
        let bytes = signed_bytes(&manifest, &[&key])?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
        let verified = parse_and_verify(&bytes, &trusted, &policy)?;

        assert!(matches!(
            verify_artifact_bytes(verified.manifest(), b"tampered"),
            Err(UpdateError::ArtifactHashMismatch { .. })
        ));
        assert!(matches!(
            stage_update(&dir.path, &verified, b"tampered"),
            Err(UpdateError::ArtifactHashMismatch { .. })
        ));
        assert!(read_update_journal(&dir.path)?.is_none());
        assert!(read_active_version(&dir.path)?.is_none());
        assert!(!staging_root(&dir.path).exists());

        let source = dir.path.join("download.bin");
        fs::write(&source, b"tampered")?;
        assert!(matches!(
            verify_artifact_file(verified.manifest(), &source),
            Err(UpdateError::ArtifactHashMismatch { .. })
        ));
        assert!(matches!(
            stage_update_from_file(&dir.path, &verified, &source),
            Err(UpdateError::ArtifactHashMismatch { .. })
        ));
        assert!(read_update_journal(&dir.path)?.is_none());
        assert!(!staging_root(&dir.path).exists());
        Ok(())
    }

    #[test]
    fn stages_verified_file() -> Result<(), UpdateError> {
        let dir = TestDir::new("stage-file")?;
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact = b"release file bytes";
        let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
        let bytes = signed_bytes(&manifest, &[&key])?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
        let verified = parse_and_verify(&bytes, &trusted, &policy)?;
        let source = dir.path.join("download.bin");
        fs::write(&source, artifact)?;
        let staged = stage_update_from_file(&dir.path, &verified, &source)?;
        assert_eq!(fs::read(&staged.staged_path)?, artifact.to_vec());
        assert!(read_active_version(&dir.path)?.is_none());
        let journal = read_update_journal(&dir.path)?.ok_or_else(|| {
            UpdateError::InvalidJournal("expected journal after staging".to_owned())
        })?;
        assert_eq!(journal.state, UpdateJournalState::Staged);
        Ok(())
    }

    #[test]
    fn rejects_downgrade() -> Result<(), UpdateError> {
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact = b"release-binary";
        let current = ReleaseVersion::parse("2.0.0")?;
        let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
        for target in ["2.0.0", "1.9.9"] {
            let manifest = test_manifest(target, "1.0.0", "stable", artifact, "app.exe")?;
            let bytes = signed_bytes(&manifest, &[&key])?;
            let result = parse_and_verify(&bytes, &trusted, &policy);
            assert_eq!(
                result,
                Err(UpdateError::Downgrade {
                    current,
                    target: ReleaseVersion::parse(target)?,
                })
            );
        }
        Ok(())
    }

    #[test]
    fn rejects_version_below_minimum_version() -> Result<(), UpdateError> {
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact = b"release-binary";
        let manifest = test_manifest("1.5.0", "2.0.0", "stable", artifact, "app.exe")?;
        let bytes = signed_bytes(&manifest, &[&key])?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
        assert_eq!(
            parse_and_verify(&bytes, &trusted, &policy),
            Err(UpdateError::BelowMinimumVersion {
                version: ReleaseVersion::parse("1.5.0")?,
                minimum_version: ReleaseVersion::parse("2.0.0")?,
            })
        );
        Ok(())
    }

    #[test]
    fn rejects_wrong_channel() -> Result<(), UpdateError> {
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact = b"release-binary";
        let manifest = test_manifest("2.0.0", "1.0.0", "beta", artifact, "app.exe")?;
        let bytes = signed_bytes(&manifest, &[&key])?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
        assert_eq!(
            parse_and_verify(&bytes, &trusted, &policy),
            Err(UpdateError::WrongChannel {
                expected: "stable".to_owned(),
                actual: "beta".to_owned(),
            })
        );
        Ok(())
    }

    #[test]
    fn rejects_missing_or_mismatched_rollback_nonce() -> Result<(), UpdateError> {
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact = b"release-binary";
        let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
        let bytes = signed_bytes(&manifest, &[&key])?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let wrong_nonce = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-2");
        assert_eq!(
            parse_and_verify(&bytes, &trusted, &wrong_nonce),
            Err(UpdateError::RollbackNonceMismatch {
                expected: "nonce-2".to_owned(),
                actual: "nonce-1".to_owned(),
            })
        );

        let mut without_nonce = manifest;
        without_nonce.rollback_protection = None;
        let bytes = signed_bytes(&without_nonce, &[&key])?;
        let required = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
        assert_eq!(
            parse_and_verify(&bytes, &trusted, &required),
            Err(UpdateError::RollbackNonceMissing)
        );
        assert!(parse_and_verify(&bytes, &trusted, &UpdatePolicy::new(&current, "stable")).is_ok());
        Ok(())
    }

    #[test]
    fn accepts_overlapping_rotation_signatures_and_rejects_retired_key() -> Result<(), UpdateError>
    {
        let old_key = TestKey::generate("release-2025")?;
        let new_key = TestKey::generate("release-2026")?;
        let artifact = b"release-binary-2.0.0";
        let manifest = test_manifest("2.0.0", "1.0.0", "stable", artifact, "app.exe")?;
        let overlapping = signed_bytes(&manifest, &[&new_key, &old_key])?;
        let old_only = signed_bytes(&manifest, &[&old_key])?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let policy = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");

        let old_keys = keys_map(&[&old_key]);
        let new_keys = keys_map(&[&new_key]);
        let both_keys = keys_map(&[&old_key, &new_key]);

        let via_old = parse_and_verify(&overlapping, &old_keys, &policy)?;
        assert_eq!(via_old.verified_key_id(), "release-2025");
        let via_new = parse_and_verify(&overlapping, &new_keys, &policy)?;
        assert_eq!(via_new.verified_key_id(), "release-2026");
        let via_both = parse_and_verify(&overlapping, &both_keys, &policy)?;
        assert_eq!(via_both.verified_key_id(), "release-2026");

        assert!(parse_and_verify(&old_only, &old_keys, &policy).is_ok());
        assert_eq!(
            parse_and_verify(&old_only, &new_keys, &policy).map(|_| ()),
            Err(UpdateError::NoTrustedSignature)
        );
        assert!(parse_and_verify(&overlapping, &new_keys, &policy).is_ok());
        Ok(())
    }

    #[test]
    fn interrupted_staging_leaves_active_version_unchanged() -> Result<(), UpdateError> {
        let dir = TestDir::new("interrupted-staging")?;
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact_v1 = b"version-one-binary";
        let manifest_v1 = test_manifest("1.0.0", "1.0.0", "stable", artifact_v1, "app.exe")?;
        let bytes_v1 = signed_bytes(&manifest_v1, &[&key])?;
        let zero = ReleaseVersion::parse("0.9.0")?;
        let policy_v1 = UpdatePolicy::new(&zero, "stable").with_rollback_nonce("nonce-1");
        let verified_v1 = parse_and_verify(&bytes_v1, &trusted, &policy_v1)?;
        stage_update(&dir.path, &verified_v1, artifact_v1)?;
        let active_v1 = activate_staged_update(&dir.path)?;
        assert_eq!(active_v1.version, ReleaseVersion::parse("1.0.0")?);
        assert_eq!(
            fs::read(active_artifact_path(&dir.path, &active_v1)?)?,
            artifact_v1.to_vec()
        );
        assert!(read_update_journal(&dir.path)?.is_none());

        let artifact_v2 = b"version-two-binary";
        let manifest_v2 = test_manifest("2.0.0", "1.0.0", "stable", artifact_v2, "app.exe")?;
        let bytes_v2 = signed_bytes(&manifest_v2, &[&key])?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let policy_v2 = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
        let verified_v2 = parse_and_verify(&bytes_v2, &trusted, &policy_v2)?;
        let staged_v2 = stage_update(&dir.path, &verified_v2, artifact_v2)?;
        assert_eq!(read_active_version(&dir.path)?, Some(active_v1.clone()));
        let journal = read_update_journal(&dir.path)?
            .ok_or_else(|| UpdateError::InvalidJournal("expected staged journal".to_owned()))?;
        assert_eq!(journal.state, UpdateJournalState::Staged);

        let report = recover_update(&dir.path)?;
        assert_eq!(
            report,
            UpdateRecoveryReport::RolledBackStaging {
                target_version: ReleaseVersion::parse("2.0.0")?,
            }
        );
        assert_eq!(read_active_version(&dir.path)?, Some(active_v1.clone()));
        assert!(!staged_v2.staged_path.exists());
        assert!(read_update_journal(&dir.path)?.is_none());
        assert_eq!(
            fs::read(active_artifact_path(&dir.path, &active_v1)?)?,
            artifact_v1.to_vec()
        );
        Ok(())
    }

    #[test]
    fn interrupted_activation_rolls_back_and_recovery_is_idempotent() -> Result<(), UpdateError> {
        let dir = TestDir::new("interrupted-activation")?;
        let key = TestKey::generate("release-2026")?;
        let trusted = keys_map(&[&key]);
        let artifact_v1 = b"version-one-binary";
        let manifest_v1 = test_manifest("1.0.0", "1.0.0", "stable", artifact_v1, "app.exe")?;
        let bytes_v1 = signed_bytes(&manifest_v1, &[&key])?;
        let zero = ReleaseVersion::parse("0.9.0")?;
        let policy_v1 = UpdatePolicy::new(&zero, "stable").with_rollback_nonce("nonce-1");
        let verified_v1 = parse_and_verify(&bytes_v1, &trusted, &policy_v1)?;
        stage_update(&dir.path, &verified_v1, artifact_v1)?;
        let active_v1 = activate_staged_update(&dir.path)?;

        let artifact_v2 = b"version-two-binary";
        let manifest_v2 = test_manifest("2.0.0", "1.0.0", "stable", artifact_v2, "app.exe")?;
        let bytes_v2 = signed_bytes(&manifest_v2, &[&key])?;
        let current = ReleaseVersion::parse("1.0.0")?;
        let policy_v2 = UpdatePolicy::new(&current, "stable").with_rollback_nonce("nonce-1");
        let verified_v2 = parse_and_verify(&bytes_v2, &trusted, &policy_v2)?;
        stage_update(&dir.path, &verified_v2, artifact_v2)?;

        let mut journal = read_update_journal(&dir.path)?
            .ok_or_else(|| UpdateError::InvalidJournal("expected staged journal".to_owned()))?;
        journal.state = UpdateJournalState::Activating;
        write_journal(&dir.path, &journal)?;
        let target = ReleaseVersion::parse("2.0.0")?;
        let partial_dir = version_dir(&dir.path, &target);
        fs::create_dir_all(&partial_dir)?;
        fs::write(partial_dir.join("app.exe"), b"partial")?;
        let crashed_active = ActiveVersionRecord {
            schema_version: UPDATE_STATE_SCHEMA_VERSION,
            version: target,
            artifact_file_name: "app.exe".to_owned(),
            artifact_sha256: sha256_hex(b"partial"),
        };
        write_active_record(&dir.path, &crashed_active)?;

        assert_eq!(
            recover_update(&dir.path)?,
            UpdateRecoveryReport::RolledBackActivation {
                target_version: ReleaseVersion::parse("2.0.0")?,
                restored_version: Some(ReleaseVersion::parse("1.0.0")?),
            }
        );
        assert_eq!(read_active_version(&dir.path)?, Some(active_v1.clone()));
        assert!(!partial_dir.exists());
        assert!(!staging_version_dir(&dir.path, &ReleaseVersion::parse("2.0.0")?).exists());
        assert!(read_update_journal(&dir.path)?.is_none());
        assert_eq!(
            fs::read(active_artifact_path(&dir.path, &active_v1)?)?,
            artifact_v1.to_vec()
        );

        assert_eq!(recover_update(&dir.path)?, UpdateRecoveryReport::NoJournal);
        assert_eq!(recover_update(&dir.path)?, UpdateRecoveryReport::NoJournal);
        assert_eq!(read_active_version(&dir.path)?, Some(active_v1));
        Ok(())
    }

    #[test]
    fn recovery_completes_activated_cleanup_idempotently() -> Result<(), UpdateError> {
        let dir = TestDir::new("activated-cleanup")?;
        let artifact_v2 = b"version-two-binary";
        let target = ReleaseVersion::parse("2.0.0")?;
        let record = ActiveVersionRecord {
            schema_version: UPDATE_STATE_SCHEMA_VERSION,
            version: target,
            artifact_file_name: "app.exe".to_owned(),
            artifact_sha256: sha256_hex(artifact_v2),
        };
        write_active_record(&dir.path, &record)?;
        let staging_dir = staging_version_dir(&dir.path, &target);
        fs::create_dir_all(&staging_dir)?;
        fs::write(staging_dir.join("app.exe"), artifact_v2)?;
        let journal = UpdateJournal {
            schema_version: UPDATE_STATE_SCHEMA_VERSION,
            state: UpdateJournalState::Activated,
            target_version: target,
            artifact_file_name: "app.exe".to_owned(),
            artifact_sha256: sha256_hex(artifact_v2),
            previous_active: None,
        };
        write_journal(&dir.path, &journal)?;

        assert_eq!(
            recover_update(&dir.path)?,
            UpdateRecoveryReport::CompletedActivationCleanup {
                active_version: Some(target),
            }
        );
        assert!(!staging_dir.exists());
        assert!(read_update_journal(&dir.path)?.is_none());
        assert_eq!(read_active_version(&dir.path)?, Some(record));
        assert_eq!(recover_update(&dir.path)?, UpdateRecoveryReport::NoJournal);
        Ok(())
    }
}
