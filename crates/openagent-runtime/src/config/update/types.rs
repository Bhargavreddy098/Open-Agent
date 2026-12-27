use super::{
    DeError, Deserialize, MAX_NONCE_LEN, Serialize, UPDATE_MANIFEST_SCHEMA_VERSION, UpdateError,
    Value, canonical_json_bytes, fmt, hex_decode, hex_encode, validate_artifact_file_name,
    validate_artifact_url, validate_channel, validate_key_id, validate_sha256_hex,
    validate_signatures, validate_signed_at,
};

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
    pub(super) fn validate(&self) -> Result<(), UpdateError> {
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

    pub(super) fn validate(&self) -> Result<(), UpdateError> {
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
    pub(super) manifest: UpdateManifest,
    pub(super) verified_key_id: String,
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
