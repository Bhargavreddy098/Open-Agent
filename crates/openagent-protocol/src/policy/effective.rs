//! Network, environment, generation, and resolved effective-policy contracts.

use super::trust::WorkspaceRoot;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// Outbound network policy carried by an [`EffectivePolicy`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "domains", rename_all = "camelCase")]
pub enum NetworkPolicy {
    /// All outbound network access is denied. This is the default.
    #[default]
    Deny,
    /// Only the listed host names are reachable.
    AllowDomains(BTreeSet<String>),
    /// All outbound network access is allowed.
    AllowAll,
}

impl NetworkPolicy {
    /// Returns `true` when no outbound network access is permitted.
    pub const fn is_denied(&self) -> bool {
        matches!(self, Self::Deny)
    }

    /// Returns `true` when `host` is reachable under this policy.
    ///
    /// Domain matching is ASCII case-insensitive. An empty allowlist permits
    /// no host.
    pub fn permits_host(&self, host: &str) -> bool {
        match self {
            Self::Deny => false,
            Self::AllowAll => true,
            Self::AllowDomains(domains) => domains
                .iter()
                .any(|domain| domain.eq_ignore_ascii_case(host)),
        }
    }
}

/// Environment variable policy: an allowlist of variable names that may be
/// inherited or injected into child processes.
///
/// Only names are stored; no secret values are ever held by this type. A
/// variable is passed through only when it is explicitly referenced by name
/// here, so secrets never enter a child environment implicitly.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EnvPolicy {
    allowed_names: BTreeSet<String>,
}

impl EnvPolicy {
    /// Builds an allowlist policy from variable names.
    pub fn new(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            allowed_names: names.into_iter().map(Into::into).collect(),
        }
    }

    /// Returns an empty allowlist, which permits no variables.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Returns `true` when `name` may be passed to a child process.
    ///
    /// Comparison is ASCII case-insensitive on Windows and exact elsewhere.
    pub fn allows(&self, name: &str) -> bool {
        if cfg!(windows) {
            self.allowed_names
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(name))
        } else {
            self.allowed_names.contains(name)
        }
    }

    /// Returns the allowed variable names.
    pub const fn names(&self) -> &BTreeSet<String> {
        &self.allowed_names
    }

    /// Returns `true` when no variable is allowed.
    pub fn is_empty(&self) -> bool {
        self.allowed_names.is_empty()
    }
}

/// Monotonic effective-policy generation pinned by active runs.
///
/// A trust or policy change that alters the effective policy creates a new
/// generation. Runs whose pinned generation is no longer current are cancelled
/// at the next boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PolicyGeneration(u64);

impl PolicyGeneration {
    /// The first generation assigned to a freshly resolved effective policy.
    pub const INITIAL: Self = Self(1);

    /// Wraps a raw generation value.
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the initial generation.
    pub const fn initial() -> Self {
        Self::INITIAL
    }

    /// Returns the raw generation value.
    pub const fn value(self) -> u64 {
        self.0
    }

    /// Returns the next generation, saturating at [`u64::MAX`].
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

impl fmt::Display for PolicyGeneration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Whether the effective policy permits executing work directly on the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HostExecution {
    /// Host execution is forbidden. This is the fail-closed default.
    #[default]
    Forbidden,
    /// Host execution is allowed when no mandatory sandbox is required.
    Allowed,
}

impl HostExecution {
    /// Returns `true` when host execution is allowed.
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }
}

/// Whether work under the effective policy must run inside a sandbox.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxRequirement {
    /// Work requires an admitted sandbox. This is the fail-closed default.
    #[default]
    Required,
    /// Host execution is acceptable.
    NotRequired,
}

impl SandboxRequirement {
    /// Returns `true` when a sandbox is mandatory.
    pub const fn is_required(self) -> bool {
        matches!(self, Self::Required)
    }
}

/// Fully resolved policy consumed by sandbox backends and process services.
///
/// The field names match `docs/refactor-plan.md` Phase 1. `host_execution` and
/// `sandbox_required` are typed enums rather than booleans so neither can be
/// read with an inverted default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectivePolicy {
    /// Monotonic generation of this effective policy.
    pub generation: PolicyGeneration,
    /// Directories that may be read under the policy.
    pub fs_read_roots: Vec<WorkspaceRoot>,
    /// Directories that may be written under the policy.
    pub fs_write_roots: Vec<WorkspaceRoot>,
    /// Outbound network policy.
    pub network: NetworkPolicy,
    /// Environment variable name allowlist.
    pub env: EnvPolicy,
    /// Whether host execution is permitted.
    pub host_execution: HostExecution,
    /// Whether a sandbox is required for execution.
    pub sandbox_required: SandboxRequirement,
}

impl EffectivePolicy {
    /// Returns `true` when both policies are equal ignoring `generation`.
    ///
    /// The resolver uses this to keep the generation stable when inputs change
    /// without changing the effective result.
    pub fn has_same_content(&self, other: &Self) -> bool {
        self.fs_read_roots == other.fs_read_roots
            && self.fs_write_roots == other.fs_write_roots
            && self.network == other.network
            && self.env == other.env
            && self.host_execution == other.host_execution
            && self.sandbox_required == other.sandbox_required
    }

    /// Returns a copy of this policy with a different generation.
    #[must_use]
    pub fn with_generation(mut self, generation: PolicyGeneration) -> Self {
        self.generation = generation;
        self
    }
}
