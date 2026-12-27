//! Workspace roots, trust records, and sandbox capability probes.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::path::{Component, Path, PathBuf};

/// A validated, absolute workspace root directory.
///
/// Validation rules enforced by [`WorkspaceRoot::new`]:
///
/// - the path must be valid UTF-8;
/// - the path must be absolute for the host platform;
/// - the path must not contain `..` components, so traversal segments are
///   rejected instead of resolved;
/// - the path must contain at least one normal component below the filesystem
///   root, so a bare `C:\` or `/` is rejected as a workspace root.
///
/// Intermediate `.` components are normalized away, and the stored spelling is
/// rebuilt from path components so serialization and hashing are stable.
/// Path containment checks against protected roots are performed component-wise
/// and case-insensitively by the pure policy resolver, so case variants cannot
/// bypass a protected root.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct WorkspaceRoot(String);

impl WorkspaceRoot {
    /// Validates `path` and builds a workspace root from it.
    pub fn new(path: impl AsRef<Path>) -> Result<Self, String> {
        let raw = path.as_ref();
        if !raw.is_absolute() {
            return Err(format!(
                "workspace root must be absolute: {}",
                raw.display()
            ));
        }
        let mut normalized = PathBuf::new();
        let mut has_normal = false;
        for component in raw.components() {
            match component {
                Component::ParentDir => {
                    return Err(format!(
                        "workspace root must not contain `..` components: {}",
                        raw.display()
                    ));
                }
                Component::CurDir => {}
                Component::Normal(_) => {
                    has_normal = true;
                    normalized.push(component.as_os_str());
                }
                Component::Prefix(_) | Component::RootDir => {
                    normalized.push(component.as_os_str());
                }
            }
        }
        if !has_normal {
            return Err(format!(
                "workspace root must name a directory below the filesystem root: {}",
                raw.display()
            ));
        }
        let Some(text) = normalized.to_str() else {
            return Err("workspace root must be valid UTF-8".to_owned());
        };
        Ok(Self(text.to_owned()))
    }

    /// Returns the root as a [`Path`] slice.
    pub fn as_path(&self) -> &Path {
        Path::new(&self.0)
    }

    /// Returns the root as its validated UTF-8 spelling.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorkspaceRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for WorkspaceRoot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::new(raw).map_err(<D::Error as serde::de::Error>::custom)
    }
}

/// Workspace trust level, the ceiling consumed by policy resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrustLevel {
    /// Workspace is not trusted. Host execution is forbidden, work must run in
    /// a sandbox, and workspace hooks, plugins, and skills stay inactive.
    #[default]
    Untrusted,
    /// The user explicitly trusted the workspace.
    Trusted,
}

impl TrustLevel {
    /// Returns the stable lowercase label used in hashes and diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Untrusted => "untrusted",
            Self::Trusted => "trusted",
        }
    }
}

/// Workspace trust record stored by the trust store.
///
/// This is the single authority for the workspace trust ceiling. It knows
/// nothing about sandboxes; the pure resolver maps it to an effective policy.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "level", rename_all = "camelCase")]
pub enum WorkspaceTrust {
    /// Workspace has not been granted trust.
    #[default]
    Untrusted,
    /// The user explicitly granted trust, recorded with grant metadata.
    #[serde(rename_all = "camelCase")]
    Trusted {
        /// Epoch milliseconds at which trust was granted.
        #[serde(default)]
        granted_at_ms: u64,
        /// Optional user note explaining the grant.
        #[serde(default)]
        note: Option<String>,
    },
}

impl WorkspaceTrust {
    /// Returns an untrusted record.
    pub const fn untrusted() -> Self {
        Self::Untrusted
    }

    /// Returns a trusted record granted at `granted_at_ms`.
    pub const fn trusted(granted_at_ms: u64) -> Self {
        Self::Trusted {
            granted_at_ms,
            note: None,
        }
    }

    /// Returns a trusted record with an explanatory note.
    pub fn trusted_with_note(granted_at_ms: u64, note: impl Into<String>) -> Self {
        Self::Trusted {
            granted_at_ms,
            note: Some(note.into()),
        }
    }

    /// Returns the trust level ceiling of this record.
    pub const fn level(&self) -> TrustLevel {
        match self {
            Self::Untrusted => TrustLevel::Untrusted,
            Self::Trusted { .. } => TrustLevel::Trusted,
        }
    }

    /// Returns `true` when the workspace has been trusted.
    pub const fn is_trusted(&self) -> bool {
        matches!(self.level(), TrustLevel::Trusted)
    }
}

/// Concrete OS sandbox backend class reported by a capability probe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxBackendKind {
    /// No sandbox backend is admitted on this platform or build. Fail closed.
    #[default]
    Unsupported,
    /// No OS sandbox; only host-process execution with path containment.
    HostProcess,
    /// An admitted OS sandbox backend is available.
    OsSandbox,
}

/// A single isolation capability a sandbox backend can provide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxCapability {
    /// Confines filesystem reads to the effective read roots.
    FsReadConfinement,
    /// Confines filesystem writes to the effective write roots.
    FsWriteConfinement,
    /// Isolates the process tree and prevents escaping children.
    ProcessIsolation,
    /// Enforces the effective [`NetworkPolicy`](super::NetworkPolicy).
    NetworkControl,
    /// Constructs child environments from the effective [`EnvPolicy`](super::EnvPolicy).
    EnvControl,
}

/// Capabilities reported by a sandbox capability probe.
///
/// The resolver consumes this set to detect an unavailable mandatory sandbox;
/// sandbox backends consume only the resolved [`EffectivePolicy`](super::EffectivePolicy).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitySet {
    /// Backend class that produced this capability set.
    #[serde(default)]
    pub backend: SandboxBackendKind,
    /// Individual isolation capabilities the backend supports.
    #[serde(default)]
    pub capabilities: BTreeSet<SandboxCapability>,
}

impl CapabilitySet {
    /// Returns a fail-closed set for platforms with no admitted backend.
    pub fn unavailable() -> Self {
        Self::default()
    }

    /// Returns a set for host-process execution without an OS sandbox.
    pub fn host_process() -> Self {
        Self {
            backend: SandboxBackendKind::HostProcess,
            capabilities: BTreeSet::new(),
        }
    }

    /// Returns a set for an admitted OS sandbox with the given capabilities.
    pub fn os_sandbox(capabilities: impl IntoIterator<Item = SandboxCapability>) -> Self {
        Self {
            backend: SandboxBackendKind::OsSandbox,
            capabilities: capabilities.into_iter().collect(),
        }
    }

    /// Returns `true` when an admitted OS sandbox backend is available.
    ///
    /// Host-process execution is never a mandatory sandbox.
    pub const fn mandatory_sandbox_available(&self) -> bool {
        matches!(self.backend, SandboxBackendKind::OsSandbox)
    }

    /// Returns `true` when the backend reports `capability`.
    pub fn supports(&self, capability: SandboxCapability) -> bool {
        self.capabilities.contains(&capability)
    }
}
