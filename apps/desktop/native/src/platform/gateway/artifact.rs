//! Pinned managed-gateway artifact manifest and tamper verification.
//!
//! The manifest is the single source of truth for the container image digest,
//! platform, source provenance, and expected container layout. Release packages
//! carry a copy whose SHA-256 is recorded in the package manifest.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::contracts::{TypedError, TypedErrorCode};

const SCHEMA_VERSION: u32 = 1;
const PACKAGE_ARTIFACT_ENTRY: &str = "gateway/artifact.json";

/// Pinned container artifact description shipped with the desktop app.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayArtifactManifest {
    pub schema_version: u32,
    pub mode: String,
    pub version: String,
    pub image: GatewayArtifactImage,
    pub source: GatewayArtifactSource,
    pub compatibility: GatewayArtifactCompatibility,
    pub data: GatewayArtifactData,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayArtifactImage {
    pub repository: String,
    pub tag: String,
    pub digest: String,
    pub reference: String,
    pub platform: GatewayArtifactPlatform,
    pub user: String,
    pub exposed_port: u16,
    pub data_volume: String,
    pub entrypoint: Vec<String>,
    pub command: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayArtifactPlatform {
    pub os: String,
    pub architecture: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayArtifactSource {
    pub repository: String,
    pub tag: String,
    pub commit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayArtifactCompatibility {
    pub min_docker_version: String,
    pub platforms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayArtifactData {
    pub directory: String,
}

/// Paths used to verify a packaged or development artifact manifest.
#[derive(Debug, Clone)]
pub struct ArtifactLocations {
    pub manifest_path: PathBuf,
    pub package_manifest_path: Option<PathBuf>,
}

impl fmt::Display for GatewayArtifactManifest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}, {}, {})",
            self.image.reference,
            self.version,
            self.source.commit,
            self.compatibility.platforms.join(",")
        )
    }
}

impl GatewayArtifactManifest {
    /// Loads the manifest and verifies its package-manifest hash when packaged.
    pub fn load_verified(
        locations: &ArtifactLocations,
        target_platform: &str,
    ) -> Result<Self, TypedError> {
        let bytes = std::fs::read(&locations.manifest_path).map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayArtifactMissing,
                format!(
                    "Managed gateway artifact manifest is missing ({}): {error}",
                    locations.manifest_path.display()
                ),
            )
        })?;

        if let Some(package_manifest_path) = &locations.package_manifest_path {
            verify_package_manifest(package_manifest_path, &bytes)?;
        }

        let manifest: Self = serde_json::from_slice(&bytes).map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayArtifactInvalid,
                format!("Managed gateway artifact manifest is invalid: {error}"),
            )
        })?;
        manifest.validate(target_platform)?;
        Ok(manifest)
    }

    pub fn validate(&self, target_platform: &str) -> Result<(), TypedError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(invalid("unsupported schemaVersion"));
        }
        if self.mode != "container" {
            return Err(invalid("mode must be 'container'"));
        }
        if self.version.trim().is_empty()
            || !self.version.starts_with('v')
            || self.version.eq_ignore_ascii_case("latest")
        {
            return Err(invalid("version must be a pinned semantic version"));
        }
        if self.image.repository.trim().is_empty()
            || self.image.repository.contains('@')
            || self.image.repository.contains(char::is_whitespace)
        {
            return Err(invalid("image repository is invalid"));
        }
        if self.image.tag.trim().is_empty() || self.image.tag == "latest" {
            return Err(invalid("image tag must be pinned and not latest"));
        }
        if self.image.tag != self.version {
            return Err(invalid("image tag must match the pinned version"));
        }
        if !is_sha256_digest(&self.image.digest) {
            return Err(invalid("image digest must be sha256 with 64 lowercase hex"));
        }
        let expected_reference = format!("{}@{}", self.image.repository, self.image.digest);
        if self.image.reference != expected_reference {
            return Err(invalid("image reference must equal repository@digest"));
        }
        if self.image.platform.os != "linux" {
            return Err(invalid("image platform must be linux"));
        }
        if self.image.platform.architecture != "amd64" {
            return Err(invalid("image platform architecture must be amd64"));
        }
        if self.image.user.trim().is_empty() {
            return Err(invalid("image user must be set"));
        }
        if self.image.exposed_port == 0 {
            return Err(invalid("image exposedPort must be non-zero"));
        }
        if !self.image.data_volume.starts_with('/') || self.image.data_volume.contains("..") {
            return Err(invalid("image dataVolume must be an absolute safe path"));
        }
        if self.image.entrypoint.is_empty()
            || self
                .image
                .entrypoint
                .iter()
                .any(|part| part.trim().is_empty())
        {
            return Err(invalid("image entrypoint must be non-empty"));
        }
        if self.image.command.is_empty()
            || self.image.command.iter().any(|part| part.trim().is_empty())
        {
            return Err(invalid("image command must be non-empty"));
        }
        if self.source.repository != "https://github.com/maximhq/bifrost" {
            return Err(invalid(
                "source repository is not the pinned Bifrost upstream",
            ));
        }
        if self.source.tag.trim().is_empty() {
            return Err(invalid("source tag must be set"));
        }
        if !is_git_commit(&self.source.commit) {
            return Err(invalid(
                "source commit must be a 40 character lowercase hex SHA",
            ));
        }
        if parse_semver(&self.compatibility.min_docker_version).is_none() {
            return Err(invalid("compatibility minDockerVersion is invalid"));
        }
        if !self
            .compatibility
            .platforms
            .iter()
            .any(|platform| platform == target_platform)
        {
            return Err(TypedError::new(
                TypedErrorCode::GatewayArtifactIncompatible,
                format!(
                    "Managed gateway artifact does not support this platform ({target_platform}); supported: {}",
                    self.compatibility.platforms.join(", ")
                ),
            ));
        }
        let relative = Path::new(&self.data.directory);
        if relative.is_absolute()
            || relative.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::ParentDir | std::path::Component::RootDir
                )
            })
            || relative.as_os_str().is_empty()
        {
            return Err(invalid("data directory must be a relative safe path"));
        }
        Ok(())
    }
}

fn verify_package_manifest(path: &Path, artifact_bytes: &[u8]) -> Result<(), TypedError> {
    let package_bytes = std::fs::read(path).map_err(|error| {
        TypedError::new(
            TypedErrorCode::GatewayArtifactMissing,
            format!(
                "Release package manifest is missing ({}): {error}",
                path.display()
            ),
        )
    })?;
    let package_manifest: serde_json::Value =
        serde_json::from_slice(&package_bytes).map_err(|error| {
            TypedError::new(
                TypedErrorCode::GatewayArtifactTampered,
                format!("Release package manifest is invalid: {error}"),
            )
        })?;
    let files = package_manifest
        .get("files")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::GatewayArtifactTampered,
                "Release package manifest does not list files",
            )
        })?;
    let entries: Vec<&serde_json::Value> = files
        .iter()
        .filter(|entry| {
            entry.get("path").and_then(serde_json::Value::as_str) == Some(PACKAGE_ARTIFACT_ENTRY)
        })
        .collect();
    if entries.len() != 1 {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactTampered,
            format!(
                "Release package manifest must contain exactly one {PACKAGE_ARTIFACT_ENTRY} entry"
            ),
        ));
    }
    let entry = entries[0];
    let expected_hash = entry
        .get("sha256")
        .and_then(serde_json::Value::as_str)
        .filter(|value| is_hex_sha256(value))
        .ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::GatewayArtifactTampered,
                "Release package manifest has an invalid artifact hash",
            )
        })?;
    let expected_bytes = entry
        .get("bytes")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            TypedError::new(
                TypedErrorCode::GatewayArtifactTampered,
                "Release package manifest has an invalid artifact byte count",
            )
        })?;
    let actual_hash = sha256_hex(artifact_bytes);
    if actual_hash != expected_hash || artifact_bytes.len() as u64 != expected_bytes {
        return Err(TypedError::new(
            TypedErrorCode::GatewayArtifactTampered,
            "Managed gateway artifact does not match the release package manifest hash",
        ));
    }
    Ok(())
}

/// Resolves the artifact manifest location for development and packaged builds.
pub fn resolve_artifact_locations(
    exe: &Path,
    read_env: &dyn Fn(&str) -> Option<String>,
) -> Result<ArtifactLocations, TypedError> {
    if let Some(explicit) = read_env("OPENAGENT_GATEWAY_ARTIFACT")
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(explicit);
        if !path.is_file() {
            return Err(TypedError::new(
                TypedErrorCode::GatewayArtifactMissing,
                format!(
                    "OPENAGENT_GATEWAY_ARTIFACT does not point to a file: {}",
                    path.display()
                ),
            ));
        }
        return Ok(ArtifactLocations {
            manifest_path: path,
            package_manifest_path: None,
        });
    }

    let exe_dir = exe.parent().unwrap_or_else(|| Path::new("."));
    let packaged_manifest = exe_dir.join(PACKAGE_ARTIFACT_ENTRY);
    if packaged_manifest.is_file() {
        return Ok(ArtifactLocations {
            manifest_path: packaged_manifest,
            package_manifest_path: Some(exe_dir.join("manifest.json")),
        });
    }

    for ancestor in exe_dir.ancestors() {
        let candidate = ancestor
            .join("apps")
            .join("desktop")
            .join("native")
            .join("gateway-artifact.json");
        if candidate.is_file() {
            return Ok(ArtifactLocations {
                manifest_path: candidate,
                package_manifest_path: None,
            });
        }
    }

    Err(TypedError::new(
        TypedErrorCode::GatewayArtifactMissing,
        format!(
            "Managed gateway artifact manifest not found next to {} or in the source tree; set OPENAGENT_GATEWAY_ARTIFACT or reinstall the release package",
            exe.display()
        ),
    ))
}

/// Host platform identifier used by the artifact compatibility list.
pub fn target_platform() -> &'static str {
    if cfg!(target_os = "windows") && cfg!(target_arch = "x86_64") {
        "windows-x64"
    } else if cfg!(target_os = "windows") && cfg!(target_arch = "aarch64") {
        "windows-arm64"
    } else if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") {
        "macos-arm64"
    } else if cfg!(target_os = "macos") {
        "macos-x64"
    } else if cfg!(target_os = "linux") && cfg!(target_arch = "aarch64") {
        "linux-arm64"
    } else if cfg!(target_os = "linux") {
        "linux-x64"
    } else {
        "unsupported"
    }
}

/// Computes the lowercase hex SHA-256 digest of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = sha256(bytes);
    let mut encoded = String::with_capacity(64);
    for byte in digest {
        encoded.push_str(&format!("{byte:02x}"));
    }
    encoded
}

pub fn is_sha256_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(is_hex_sha256)
}

fn is_hex_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_git_commit(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn invalid(message: &str) -> TypedError {
    TypedError::new(
        TypedErrorCode::GatewayArtifactInvalid,
        format!("Managed gateway artifact manifest is invalid: {message}"),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Semver {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

pub fn parse_semver(value: &str) -> Option<Semver> {
    let trimmed = value.trim().trim_start_matches('v');
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split('-').next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Semver {
        major,
        minor,
        patch,
    })
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const INITIAL: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut state = INITIAL;
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        let mut schedule = [0_u32; 64];
        for (index, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            schedule[index] = u32::from_be_bytes(*chunk);
        }
        for index in 16..64 {
            let s0 = schedule[index - 15].rotate_right(7)
                ^ schedule[index - 15].rotate_right(18)
                ^ (schedule[index - 15] >> 3);
            let s1 = schedule[index - 2].rotate_right(17)
                ^ schedule[index - 2].rotate_right(19)
                ^ (schedule[index - 2] >> 10);
            schedule[index] = schedule[index - 16]
                .wrapping_add(s0)
                .wrapping_add(schedule[index - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(K[index])
                .wrapping_add(schedule[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut digest = [0_u8; 32];
    for (index, word) in state.iter().enumerate() {
        let bytes = word.to_be_bytes();
        digest[index * 4..index * 4 + 4].copy_from_slice(&bytes);
    }
    digest
}

#[cfg(test)]
mod tests {
    use super::{Semver, is_sha256_digest, parse_semver, sha256_hex};

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(is_sha256_digest(
            "sha256:5968d007ba4f74ee01bc4ceb071decb9927a0b7bb43dbb9072208f75e2d522e3"
        ));
        assert!(!is_sha256_digest(
            "sha256:5968D007BA4F74EE01BC4CEB071DECB9927A0B7BB43DBB9072208F75E2D522E3"
        ));
    }

    #[test]
    fn parses_semver() {
        assert_eq!(
            parse_semver("27.5.1"),
            Some(Semver {
                major: 27,
                minor: 5,
                patch: 1
            })
        );
        assert_eq!(parse_semver("not-a-version"), None);
    }
}

#[cfg(test)]
mod manifest_tests {
    use super::{
        ArtifactLocations, GatewayArtifactManifest, resolve_artifact_locations, sha256_hex,
    };
    use crate::contracts::TypedErrorCode;
    use std::path::PathBuf;

    fn manifest_source_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("gateway-artifact.json")
    }

    fn manifest_bytes() -> Vec<u8> {
        std::fs::read(manifest_source_path()).expect("read manifest")
    }

    fn write_artifact(directory: &std::path::Path, bytes: &[u8]) -> PathBuf {
        let gateway_dir = directory.join("gateway");
        std::fs::create_dir_all(&gateway_dir).expect("gateway dir");
        let path = gateway_dir.join("artifact.json");
        std::fs::write(&path, bytes).expect("write artifact");
        path
    }

    #[test]
    fn validates_repository_manifest_and_platform_compatibility() {
        let locations = ArtifactLocations {
            manifest_path: manifest_source_path(),
            package_manifest_path: None,
        };
        let manifest = GatewayArtifactManifest::load_verified(&locations, "windows-x64")
            .expect("valid manifest");
        assert_eq!(manifest.version, "v2.6.0");
        assert!(manifest.image.digest.starts_with("sha256:"));
        let incompatible = GatewayArtifactManifest::load_verified(&locations, "linux-x64")
            .expect_err("platform must be supported");
        assert_eq!(
            incompatible.code,
            TypedErrorCode::GatewayArtifactIncompatible
        );
    }

    #[test]
    fn verifies_package_manifest_hash_and_detects_tampering() {
        let temp = tempfile::tempdir().expect("tempdir");
        let bytes = manifest_bytes();
        let artifact_path = write_artifact(temp.path(), &bytes);
        let package_manifest_path = temp.path().join("manifest.json");
        let package_manifest = serde_json::json!({
            "files": [{
                "path": "gateway/artifact.json",
                "bytes": bytes.len(),
                "sha256": sha256_hex(&bytes)
            }]
        });
        std::fs::write(
            &package_manifest_path,
            serde_json::to_vec(&package_manifest).unwrap(),
        )
        .expect("write package manifest");
        let locations = ArtifactLocations {
            manifest_path: artifact_path.clone(),
            package_manifest_path: Some(package_manifest_path.clone()),
        };
        GatewayArtifactManifest::load_verified(&locations, "windows-x64")
            .expect("matching package manifest");

        let mut tampered = bytes.clone();
        tampered.push(b' ');
        std::fs::write(&artifact_path, &tampered).expect("tamper artifact");
        let error = GatewayArtifactManifest::load_verified(&locations, "windows-x64")
            .expect_err("tampered artifact fails");
        assert_eq!(error.code, TypedErrorCode::GatewayArtifactTampered);

        std::fs::write(&package_manifest_path, br#"{"files":[]}"#).expect("empty manifest");
        let error = GatewayArtifactManifest::load_verified(&locations, "windows-x64")
            .expect_err("missing artifact entry fails");
        assert_eq!(error.code, TypedErrorCode::GatewayArtifactTampered);

        std::fs::remove_file(&package_manifest_path).expect("remove package manifest");
        let error = GatewayArtifactManifest::load_verified(&locations, "windows-x64")
            .expect_err("missing package manifest fails");
        assert_eq!(error.code, TypedErrorCode::GatewayArtifactMissing);
    }

    #[test]
    fn rejects_invalid_manifest_fields_and_resolves_dev_and_packaged_paths() {
        let temp = tempfile::tempdir().expect("tempdir");
        let bytes = manifest_bytes();
        let artifact_path = write_artifact(temp.path(), &bytes);
        let locations = ArtifactLocations {
            manifest_path: artifact_path,
            package_manifest_path: None,
        };
        let mut parsed: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        parsed["image"]["digest"] = serde_json::Value::String(format!("sha256:{}", "0".repeat(64)));
        std::fs::write(
            &locations.manifest_path,
            serde_json::to_vec(&parsed).unwrap(),
        )
        .expect("write invalid");
        let error = GatewayArtifactManifest::load_verified(&locations, "windows-x64")
            .expect_err("mismatched reference fails");
        assert_eq!(error.code, TypedErrorCode::GatewayArtifactInvalid);

        let dev_root = tempfile::tempdir().expect("dev root");
        let dev_manifest = dev_root
            .path()
            .join("apps")
            .join("desktop")
            .join("native")
            .join("gateway-artifact.json");
        std::fs::create_dir_all(dev_manifest.parent().unwrap()).expect("dev dirs");
        std::fs::write(&dev_manifest, &bytes).expect("dev manifest");
        let exe = dev_root
            .path()
            .join("apps")
            .join("desktop")
            .join("native")
            .join("target")
            .join("debug")
            .join("openagent-native.exe");
        let resolved = resolve_artifact_locations(&exe, &|_| None).expect("resolve dev");
        assert_eq!(resolved.manifest_path, dev_manifest);

        let release_root = tempfile::tempdir().expect("release root");
        let release_exe = release_root.path().join("openagent-native.exe");
        let release_manifest = write_artifact(release_root.path(), &bytes);
        std::fs::write(
            release_root.path().join("manifest.json"),
            br#"{"files":[]}"#,
        )
        .expect("package manifest");
        let resolved =
            resolve_artifact_locations(&release_exe, &|_| None).expect("resolve release");
        assert_eq!(resolved.manifest_path, release_manifest);
        assert!(resolved.package_manifest_path.is_some());

        let missing = resolve_artifact_locations(&release_exe, &|name| {
            (name == "OPENAGENT_GATEWAY_ARTIFACT").then_some("   ".to_owned())
        });
        assert!(missing.is_ok());
        let missing = resolve_artifact_locations(&release_exe, &|name| {
            (name == "OPENAGENT_GATEWAY_ARTIFACT").then_some("C:/missing/artifact.json".to_owned())
        })
        .expect_err("missing explicit artifact fails");
        assert_eq!(missing.code, TypedErrorCode::GatewayArtifactMissing);
    }
}
