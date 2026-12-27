use super::{ReleaseVersion, UpdateJournalState, fmt};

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
