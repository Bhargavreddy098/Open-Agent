mod lifecycle;
mod manifest;

use super::*;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::Value;

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) struct TestDir {
    path: PathBuf,
}

impl TestDir {
    pub(super) fn new(label: &str) -> Result<Self, UpdateError> {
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

pub(super) struct TestKey {
    key_id: String,
    key_pair: Ed25519KeyPair,
    public_key: Vec<u8>,
}

impl TestKey {
    pub(super) fn generate(key_id: &str) -> Result<Self, UpdateError> {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
            .map_err(|_| UpdateError::Crypto("failed to generate test Ed25519 key".to_owned()))?;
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

    pub(super) fn sign(&self, manifest: &UpdateManifest) -> Result<ManifestSignature, UpdateError> {
        let payload = manifest.signed_payload()?;
        let signature = self.key_pair.sign(&payload);
        ManifestSignature::from_signature_bytes(&self.key_id, signature.as_ref())
    }
}

pub(super) fn keys_map(keys: &[&TestKey]) -> TrustedUpdateKeys {
    keys.iter()
        .map(|key| (key.key_id.clone(), key.public_key.clone()))
        .collect()
}

pub(super) fn test_manifest(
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

pub(super) fn signed_bytes(
    manifest: &UpdateManifest,
    keys: &[&TestKey],
) -> Result<Vec<u8>, UpdateError> {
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

pub(super) fn parse_and_verify(
    bytes: &[u8],
    trusted: &TrustedUpdateKeys,
    policy: &UpdatePolicy<'_>,
) -> Result<VerifiedUpdate, UpdateError> {
    let parsed = SignedUpdateManifest::parse(bytes)?;
    verify_signed_manifest(&parsed, trusted, policy)
}

pub(super) fn parse_json_value(bytes: &[u8]) -> Result<Value, UpdateError> {
    serde_json::from_slice(bytes).map_err(|err| UpdateError::InvalidJson(err.to_string()))
}

pub(super) fn to_json_bytes(value: &Value) -> Result<Vec<u8>, UpdateError> {
    serde_json::to_vec(value).map_err(|err| UpdateError::InvalidJson(err.to_string()))
}
