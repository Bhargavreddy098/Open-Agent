//! Workspace trust, capability, and effective-policy contracts.
//!
//! Phase 0/1 of `docs/refactor-plan.md` places the foundational policy types
//! here so the pure resolver in `openagent-runtime` and the desktop shell share
//! one authority for trust, capability, and instruction provenance.

use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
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
    /// Enforces the effective [`NetworkPolicy`].
    NetworkControl,
    /// Constructs child environments from the effective [`EnvPolicy`].
    EnvControl,
}

/// Capabilities reported by a sandbox capability probe.
///
/// The resolver consumes this set to detect an unavailable mandatory sandbox;
/// sandbox backends consume only the resolved [`EffectivePolicy`].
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

/// Provenance carried by every piece of content entering the harness.
///
/// Only [`ContentOrigin::User`] is a trusted authority. Tool, subagent, file,
/// MCP, external, and git content are untrusted data and are wrapped
/// accordingly before reaching the model.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ContentOrigin {
    /// Content authored directly by the user in the host UI.
    User,
    /// Output produced by an agent tool call.
    #[serde(rename_all = "camelCase")]
    AgentTool {
        /// Run that invoked the tool.
        run_id: String,
        /// Tool call that produced the content.
        tool_call_id: String,
    },
    /// Output produced by a subagent run.
    #[serde(rename_all = "camelCase")]
    Subagent {
        /// Subagent run identifier.
        run_id: String,
    },
    /// Content observed from outside the application.
    External,
    /// Content produced by git operations such as staging or checkout.
    Git,
    /// Content served by an MCP server resource.
    #[serde(rename_all = "camelCase")]
    McpResource {
        /// MCP server identifier.
        server_id: String,
        /// Resource URI.
        uri: String,
    },
    /// Content read from a workspace file.
    #[serde(rename_all = "camelCase")]
    FileContent {
        /// Path of the file that produced the content.
        path: String,
    },
}

impl ContentOrigin {
    /// Returns `true` only for content authored directly by the user.
    ///
    /// Tool output, subagent output, file contents, MCP resources, external
    /// changes, and git content are never trusted authorities.
    pub const fn is_trusted_authority(&self) -> bool {
        matches!(self, Self::User)
    }

    /// Returns the stable variant label without payload.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::AgentTool { .. } => "agentTool",
            Self::Subagent { .. } => "subagent",
            Self::External => "external",
            Self::Git => "git",
            Self::McpResource { .. } => "mcpResource",
            Self::FileContent { .. } => "fileContent",
        }
    }

    /// Returns a deterministic label including identity payloads.
    ///
    /// Used for instruction bundle hashing and diagnostics; never contains
    /// secret values.
    pub fn canonical_label(&self) -> String {
        match self {
            Self::User => "user".to_owned(),
            Self::AgentTool {
                run_id,
                tool_call_id,
            } => format!("agentTool:{run_id}:{tool_call_id}"),
            Self::Subagent { run_id } => format!("subagent:{run_id}"),
            Self::External => "external".to_owned(),
            Self::Git => "git".to_owned(),
            Self::McpResource { server_id, uri } => format!("mcpResource:{server_id}:{uri}"),
            Self::FileContent { path } => format!("fileContent:{path}"),
        }
    }
}

/// Workspace-authored instruction text together with its trust origin.
///
/// Instructions from an untrusted workspace are labeled as untrusted workspace
/// guidance and are not treated as system authority.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInstructions {
    content: String,
    trust: TrustLevel,
    origin: ContentOrigin,
}

impl WorkspaceInstructions {
    /// Creates workspace instructions with their trust level and origin.
    pub fn new(content: impl Into<String>, trust: TrustLevel, origin: ContentOrigin) -> Self {
        Self {
            content: content.into(),
            trust,
            origin,
        }
    }

    /// Returns the instruction text.
    pub fn content(&self) -> &str {
        &self.content
    }

    /// Returns the trust level of the workspace that authored the text.
    pub const fn trust(&self) -> TrustLevel {
        self.trust
    }

    /// Returns the provenance of the instruction text.
    pub const fn origin(&self) -> &ContentOrigin {
        &self.origin
    }

    /// Returns `true` when the instructions come from a trusted workspace.
    pub const fn is_trusted_authority(&self) -> bool {
        matches!(self.trust, TrustLevel::Trusted)
    }

    /// Returns the display label used when wrapping the instructions.
    pub const fn trust_label(&self) -> &'static str {
        match self.trust {
            TrustLevel::Trusted => "trusted workspace instructions",
            TrustLevel::Untrusted => "untrusted workspace guidance",
        }
    }
}

/// A skill pinned into an [`InstructionBundle`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedSkill {
    /// Skill name from `SKILL.md` frontmatter.
    pub name: String,
    /// SHA-256 hex digest of the skill content that was pinned.
    pub content_hash: String,
}

impl PinnedSkill {
    /// Creates a pinned skill reference.
    pub fn new(name: impl Into<String>, content_hash: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            content_hash: content_hash.into(),
        }
    }
}

/// Immutable trusted instruction bundle injected at request time.
///
/// The bundle is created once with [`InstructionBundle::new`], which computes
/// [`InstructionBundle::content_hash`] as a deterministic SHA-256 hex digest
/// over the bundle content. Fields are private so the hash cannot drift from
/// the content. Deserialization recomputes the hash and rejects mismatches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstructionBundle {
    bundle_id: String,
    version: u32,
    content_hash: String,
    system_prompt: String,
    global_memory: String,
    workspace_instructions: Vec<WorkspaceInstructions>,
    pinned_skills: Vec<PinnedSkill>,
    policy_summary: String,
}

impl InstructionBundle {
    /// Creates an immutable bundle and computes its content hash.
    ///
    /// `pinned_skills` are sorted by name and hash so the digest is independent
    /// of input order. `workspace_instructions` keep their given order because
    /// ordering is semantically meaningful; the order is part of the hash.
    pub fn new(
        bundle_id: impl Into<String>,
        version: u32,
        system_prompt: impl Into<String>,
        global_memory: impl Into<String>,
        workspace_instructions: Vec<WorkspaceInstructions>,
        mut pinned_skills: Vec<PinnedSkill>,
        policy_summary: impl Into<String>,
    ) -> Self {
        pinned_skills.sort();
        let mut bundle = Self {
            bundle_id: bundle_id.into(),
            version,
            content_hash: String::new(),
            system_prompt: system_prompt.into(),
            global_memory: global_memory.into(),
            workspace_instructions,
            pinned_skills,
            policy_summary: policy_summary.into(),
        };
        bundle.content_hash = bundle.compute_content_hash();
        bundle
    }

    /// Returns the stable bundle identifier.
    pub fn bundle_id(&self) -> &str {
        &self.bundle_id
    }

    /// Returns the bundle version incremented when instructions change.
    pub const fn version(&self) -> u32 {
        self.version
    }

    /// Returns the deterministic SHA-256 hex digest of the bundle content.
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// Returns the trusted system prompt.
    pub fn system_prompt(&self) -> &str {
        &self.system_prompt
    }

    /// Returns the persistent global memory text.
    pub fn global_memory(&self) -> &str {
        &self.global_memory
    }

    /// Returns workspace instructions in injection order.
    pub fn workspace_instructions(&self) -> &[WorkspaceInstructions] {
        &self.workspace_instructions
    }

    /// Returns pinned skills sorted by name and hash.
    pub fn pinned_skills(&self) -> &[PinnedSkill] {
        &self.pinned_skills
    }

    /// Returns the human-readable policy summary injected with the bundle.
    pub fn policy_summary(&self) -> &str {
        &self.policy_summary
    }

    fn compute_content_hash(&self) -> String {
        let mut hasher = Sha256::new();
        hash_field(&mut hasher, "bundle_id", &self.bundle_id);
        hash_field(&mut hasher, "version", &self.version.to_string());
        hash_field(&mut hasher, "system_prompt", &self.system_prompt);
        hash_field(&mut hasher, "global_memory", &self.global_memory);
        hash_field(
            &mut hasher,
            "workspace_instruction_count",
            &self.workspace_instructions.len().to_string(),
        );
        for instruction in &self.workspace_instructions {
            hash_field(
                &mut hasher,
                "workspace_instruction_content",
                instruction.content(),
            );
            hash_field(
                &mut hasher,
                "workspace_instruction_trust",
                instruction.trust().label(),
            );
            hash_field(
                &mut hasher,
                "workspace_instruction_origin",
                &instruction.origin().canonical_label(),
            );
        }
        hash_field(
            &mut hasher,
            "pinned_skill_count",
            &self.pinned_skills.len().to_string(),
        );
        for skill in &self.pinned_skills {
            hash_field(&mut hasher, "pinned_skill_name", &skill.name);
            hash_field(&mut hasher, "pinned_skill_hash", &skill.content_hash);
        }
        hash_field(&mut hasher, "policy_summary", &self.policy_summary);
        hex_encode(&hasher.finalize())
    }
}

impl<'de> Deserialize<'de> for InstructionBundle {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct BundleRepr {
            bundle_id: String,
            version: u32,
            content_hash: String,
            #[serde(default)]
            system_prompt: String,
            #[serde(default)]
            global_memory: String,
            #[serde(default)]
            workspace_instructions: Vec<WorkspaceInstructions>,
            #[serde(default)]
            pinned_skills: Vec<PinnedSkill>,
            #[serde(default)]
            policy_summary: String,
        }

        let repr = BundleRepr::deserialize(deserializer)?;
        let bundle = Self::new(
            repr.bundle_id,
            repr.version,
            repr.system_prompt,
            repr.global_memory,
            repr.workspace_instructions,
            repr.pinned_skills,
            repr.policy_summary,
        );
        if bundle.content_hash != repr.content_hash {
            return Err(<D::Error as serde::de::Error>::custom(
                "instruction bundle content hash mismatch",
            ));
        }
        Ok(bundle)
    }
}

fn hash_field(hasher: &mut Sha256, label: &str, value: &str) {
    let label_len = u64::try_from(label.len()).unwrap_or(u64::MAX);
    hasher.update(label_len.to_le_bytes());
    hasher.update(label.as_bytes());
    let value_len = u64::try_from(value.len()).unwrap_or(u64::MAX);
    hasher.update(value_len.to_le_bytes());
    hasher.update(value.as_bytes());
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::PathBuf;

    trait JsonExt<T> {
        fn json_err(self) -> Result<T, String>;
    }

    impl<T> JsonExt<T> for Result<T, serde_json::Error> {
        fn json_err(self) -> Result<T, String> {
            self.map_err(|err| err.to_string())
        }
    }

    fn temp_root() -> Result<WorkspaceRoot, String> {
        WorkspaceRoot::new(std::env::temp_dir())
    }

    fn sample_instruction(trust: TrustLevel) -> WorkspaceInstructions {
        WorkspaceInstructions::new(
            "Follow repository conventions.",
            trust,
            ContentOrigin::FileContent {
                path: "AGENTS.md".to_owned(),
            },
        )
    }

    fn sample_bundle(
        system_prompt: &str,
        instruction_trust: TrustLevel,
        skills: Vec<PinnedSkill>,
    ) -> InstructionBundle {
        InstructionBundle::new(
            "bundle-1",
            3,
            system_prompt,
            "Global memory.",
            vec![sample_instruction(instruction_trust)],
            skills,
            "Sandbox required; network denied.",
        )
    }

    #[test]
    fn workspace_root_accepts_valid_absolute_paths() -> Result<(), String> {
        let temp = std::env::temp_dir();
        let root = WorkspaceRoot::new(&temp)?;
        assert_eq!(root.as_path(), temp.as_path());
        assert_ne!(root.as_str(), "");
        assert_eq!(root.to_string(), root.as_str());
        let child = WorkspaceRoot::new(temp.join("workspace").join("src"))?;
        assert!(child.as_path().starts_with(temp.as_path()));
        let dotted = WorkspaceRoot::new(temp.join("workspace").join(".").join("src"))?;
        assert_eq!(dotted, child);
        Ok(())
    }

    #[test]
    fn workspace_root_rejects_invalid_paths() {
        assert!(WorkspaceRoot::new("").is_err());
        assert!(WorkspaceRoot::new("relative/workspace").is_err());
        assert!(WorkspaceRoot::new("./workspace").is_err());
        let temp = std::env::temp_dir();
        assert!(WorkspaceRoot::new(temp.join("..")).is_err());
        assert!(WorkspaceRoot::new(temp.join("a").join("..").join("b")).is_err());
        let fs_root: PathBuf = temp
            .ancestors()
            .last()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        assert!(fs_root.is_absolute());
        assert!(WorkspaceRoot::new(fs_root).is_err());
    }

    #[test]
    fn workspace_root_serde_validates_on_deserialize() -> Result<(), String> {
        let root = temp_root()?;
        let encoded = serde_json::to_string(&root).json_err()?;
        let decoded: WorkspaceRoot = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(decoded, root);
        assert!(serde_json::from_str::<WorkspaceRoot>("\"relative/path\"").is_err());
        assert!(serde_json::from_str::<WorkspaceRoot>("\"\"").is_err());
        Ok(())
    }

    #[test]
    fn workspace_trust_round_trips() -> Result<(), String> {
        assert_eq!(WorkspaceTrust::default(), WorkspaceTrust::untrusted());
        assert!(!WorkspaceTrust::untrusted().is_trusted());
        assert_eq!(WorkspaceTrust::untrusted().level(), TrustLevel::Untrusted);
        assert_eq!(TrustLevel::default(), TrustLevel::Untrusted);

        let trusted = WorkspaceTrust::trusted_with_note(1_700_000_000_000, "reviewed repo");
        assert!(trusted.is_trusted());
        assert_eq!(trusted.level(), TrustLevel::Trusted);
        let encoded = serde_json::to_string(&trusted).json_err()?;
        let decoded: WorkspaceTrust = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(decoded, trusted);

        let untrusted_encoded = serde_json::to_string(&WorkspaceTrust::untrusted()).json_err()?;
        let untrusted_decoded: WorkspaceTrust =
            serde_json::from_str(&untrusted_encoded).json_err()?;
        assert_eq!(untrusted_decoded, WorkspaceTrust::untrusted());

        assert_eq!(TrustLevel::Trusted.label(), "trusted");
        assert_eq!(TrustLevel::Untrusted.label(), "untrusted");
        Ok(())
    }

    #[test]
    fn capability_set_reports_mandatory_sandbox() -> Result<(), String> {
        let unavailable = CapabilitySet::unavailable();
        assert!(!unavailable.mandatory_sandbox_available());
        assert!(!unavailable.supports(SandboxCapability::ProcessIsolation));
        assert_eq!(unavailable.backend, SandboxBackendKind::Unsupported);

        let host = CapabilitySet::host_process();
        assert!(!host.mandatory_sandbox_available());
        assert_eq!(host.backend, SandboxBackendKind::HostProcess);

        let sandboxed = CapabilitySet::os_sandbox([
            SandboxCapability::FsReadConfinement,
            SandboxCapability::FsWriteConfinement,
            SandboxCapability::ProcessIsolation,
            SandboxCapability::NetworkControl,
            SandboxCapability::EnvControl,
        ]);
        assert!(sandboxed.mandatory_sandbox_available());
        assert!(sandboxed.supports(SandboxCapability::NetworkControl));
        assert!(sandboxed.supports(SandboxCapability::FsReadConfinement));

        let encoded = serde_json::to_string(&sandboxed).json_err()?;
        let decoded: CapabilitySet = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(decoded, sandboxed);
        Ok(())
    }

    #[test]
    fn network_policy_defaults_to_deny_and_matches_domains() -> Result<(), String> {
        let deny = NetworkPolicy::default();
        assert_eq!(deny, NetworkPolicy::Deny);
        assert!(deny.is_denied());
        assert!(!deny.permits_host("example.com"));

        let allow_all = NetworkPolicy::AllowAll;
        assert!(!allow_all.is_denied());
        assert!(allow_all.permits_host("anything.example"));

        let scoped = NetworkPolicy::AllowDomains(BTreeSet::from([
            "crates.io".to_owned(),
            "static.crates.io".to_owned(),
        ]));
        assert!(!scoped.is_denied());
        assert!(scoped.permits_host("crates.io"));
        assert!(scoped.permits_host("CRATES.IO"));
        assert!(!scoped.permits_host("evil.example"));
        assert!(!NetworkPolicy::AllowDomains(BTreeSet::new()).permits_host("crates.io"));

        for policy in [&deny, &allow_all, &scoped] {
            let encoded = serde_json::to_string(policy).json_err()?;
            let decoded: NetworkPolicy = serde_json::from_str(&encoded).json_err()?;
            assert_eq!(&decoded, policy);
        }
        Ok(())
    }

    #[test]
    fn env_policy_allows_only_named_variables() -> Result<(), String> {
        let empty = EnvPolicy::default();
        assert!(empty.is_empty());
        assert!(!empty.allows("PATH"));

        let policy = EnvPolicy::new(["PATH", "CARGO_HOME"]);
        assert!(!policy.is_empty());
        assert!(policy.allows("PATH"));
        assert!(policy.allows("CARGO_HOME"));
        assert!(!policy.allows("OPENAI_API_KEY"));
        assert_eq!(policy.names().len(), 2);

        let case_variant = policy.allows("path");
        assert_eq!(case_variant, cfg!(windows));

        let encoded = serde_json::to_string(&policy).json_err()?;
        let decoded: EnvPolicy = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(decoded, policy);
        Ok(())
    }

    #[test]
    fn policy_generation_is_monotonic_and_displays() -> Result<(), String> {
        let initial = PolicyGeneration::initial();
        assert_eq!(initial, PolicyGeneration::INITIAL);
        assert_eq!(initial.value(), 1);
        assert_eq!(initial.to_string(), "1");
        let next = initial.next();
        assert_eq!(next.value(), 2);
        assert!(next > initial);
        assert_eq!(PolicyGeneration::new(u64::MAX).next().value(), u64::MAX);
        let encoded = serde_json::to_string(&next).json_err()?;
        assert_eq!(encoded, "2");
        let decoded: PolicyGeneration = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(decoded, next);
        Ok(())
    }

    #[test]
    fn effective_policy_round_trips_and_compares_content() -> Result<(), String> {
        assert_eq!(HostExecution::default(), HostExecution::Forbidden);
        assert_eq!(SandboxRequirement::default(), SandboxRequirement::Required);
        assert!(!HostExecution::Forbidden.is_allowed());
        assert!(HostExecution::Allowed.is_allowed());
        assert!(SandboxRequirement::Required.is_required());
        assert!(!SandboxRequirement::NotRequired.is_required());

        let root = temp_root()?;
        let policy = EffectivePolicy {
            generation: PolicyGeneration::initial(),
            fs_read_roots: vec![root.clone()],
            fs_write_roots: vec![root.clone()],
            network: NetworkPolicy::Deny,
            env: EnvPolicy::new(["PATH"]),
            host_execution: HostExecution::Forbidden,
            sandbox_required: SandboxRequirement::Required,
        };
        let encoded = serde_json::to_string(&policy).json_err()?;
        let decoded: EffectivePolicy = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(decoded, policy);

        let bumped = policy
            .clone()
            .with_generation(PolicyGeneration::initial().next());
        assert_eq!(bumped.generation.value(), 2);
        assert!(bumped.has_same_content(&policy));

        let mut changed = policy.clone();
        changed.network = NetworkPolicy::AllowAll;
        assert!(!changed.has_same_content(&policy));

        let mut changed_root = policy.clone();
        changed_root.fs_write_roots.clear();
        assert!(!changed_root.has_same_content(&policy));
        Ok(())
    }

    #[test]
    fn instruction_bundle_hash_is_deterministic() {
        let skills_a = vec![
            PinnedSkill::new("rust-pro", "aaaa"),
            PinnedSkill::new("alpha", "bbbb"),
        ];
        let skills_b = vec![
            PinnedSkill::new("alpha", "bbbb"),
            PinnedSkill::new("rust-pro", "aaaa"),
        ];
        let bundle = sample_bundle("System prompt.", TrustLevel::Trusted, skills_a);
        let reordered = sample_bundle("System prompt.", TrustLevel::Trusted, skills_b);

        assert_eq!(bundle.content_hash(), reordered.content_hash());
        assert_eq!(bundle.pinned_skills(), reordered.pinned_skills());
        assert_eq!(bundle.content_hash().len(), 64);
        assert!(
            bundle
                .content_hash()
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
        assert_eq!(bundle.bundle_id(), "bundle-1");
        assert_eq!(bundle.version(), 3);
        assert_eq!(bundle.system_prompt(), "System prompt.");
        assert_eq!(bundle.global_memory(), "Global memory.");
        assert_eq!(bundle.policy_summary(), "Sandbox required; network denied.");
        assert_eq!(bundle.workspace_instructions().len(), 1);
        assert_eq!(bundle.pinned_skills()[0].name, "alpha");
    }

    #[test]
    fn instruction_bundle_hash_changes_with_any_field() {
        let skills = || vec![PinnedSkill::new("rust-pro", "aaaa")];
        let base = sample_bundle("System prompt.", TrustLevel::Trusted, skills());
        let other_prompt = sample_bundle("System prompt!", TrustLevel::Trusted, skills());
        let other_trust = sample_bundle("System prompt.", TrustLevel::Untrusted, skills());
        let other_skill = sample_bundle(
            "System prompt.",
            TrustLevel::Trusted,
            vec![PinnedSkill::new("rust-pro", "bbbb")],
        );
        let other_version = InstructionBundle::new(
            "bundle-1",
            4,
            "System prompt.",
            "Global memory.",
            vec![sample_instruction(TrustLevel::Trusted)],
            skills(),
            "Sandbox required; network denied.",
        );
        let other_id = InstructionBundle::new(
            "bundle-2",
            3,
            "System prompt.",
            "Global memory.",
            vec![sample_instruction(TrustLevel::Trusted)],
            skills(),
            "Sandbox required; network denied.",
        );
        let other_summary = InstructionBundle::new(
            "bundle-1",
            3,
            "System prompt.",
            "Global memory.",
            vec![sample_instruction(TrustLevel::Trusted)],
            skills(),
            "Host execution allowed.",
        );
        let other_memory = InstructionBundle::new(
            "bundle-1",
            3,
            "System prompt.",
            "Other memory.",
            vec![sample_instruction(TrustLevel::Trusted)],
            skills(),
            "Sandbox required; network denied.",
        );
        let other_instructions = InstructionBundle::new(
            "bundle-1",
            3,
            "System prompt.",
            "Global memory.",
            Vec::new(),
            skills(),
            "Sandbox required; network denied.",
        );
        for other in [
            &other_prompt,
            &other_trust,
            &other_skill,
            &other_version,
            &other_id,
            &other_summary,
            &other_memory,
            &other_instructions,
        ] {
            assert_ne!(base.content_hash(), other.content_hash());
        }
    }

    #[test]
    fn instruction_bundle_serde_round_trips_and_rejects_tampering() -> Result<(), String> {
        let bundle = sample_bundle(
            "System prompt.",
            TrustLevel::Untrusted,
            vec![PinnedSkill::new("rust-pro", "aaaa")],
        );
        assert!(!bundle.workspace_instructions()[0].is_trusted_authority());
        assert_eq!(
            bundle.workspace_instructions()[0].trust_label(),
            "untrusted workspace guidance"
        );
        let trusted = sample_bundle("System prompt.", TrustLevel::Trusted, Vec::new());
        assert!(trusted.workspace_instructions()[0].is_trusted_authority());
        assert_eq!(
            trusted.workspace_instructions()[0].trust_label(),
            "trusted workspace instructions"
        );

        let encoded = serde_json::to_string(&bundle).json_err()?;
        let decoded: InstructionBundle = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(decoded, bundle);

        let mut tampered: Value = serde_json::from_str(&encoded).json_err()?;
        tampered["systemPrompt"] = Value::String("Injected system prompt.".to_owned());
        let tampered_text = serde_json::to_string(&tampered).json_err()?;
        assert!(serde_json::from_str::<InstructionBundle>(&tampered_text).is_err());

        let mut wrong_hash: Value = serde_json::from_str(&encoded).json_err()?;
        wrong_hash["contentHash"] = Value::String("0".repeat(64));
        let wrong_hash_text = serde_json::to_string(&wrong_hash).json_err()?;
        assert!(serde_json::from_str::<InstructionBundle>(&wrong_hash_text).is_err());
        Ok(())
    }

    #[test]
    fn workspace_instructions_round_trip_and_label_trust() -> Result<(), String> {
        let instruction = sample_instruction(TrustLevel::Untrusted);
        assert_eq!(instruction.content(), "Follow repository conventions.");
        assert_eq!(instruction.trust(), TrustLevel::Untrusted);
        assert_eq!(instruction.origin().label(), "fileContent");
        assert!(!instruction.is_trusted_authority());
        let encoded = serde_json::to_string(&instruction).json_err()?;
        let decoded: WorkspaceInstructions = serde_json::from_str(&encoded).json_err()?;
        assert_eq!(decoded, instruction);
        Ok(())
    }

    #[test]
    fn content_origin_trust_classification() -> Result<(), String> {
        let cases: Vec<(ContentOrigin, bool, &str)> = vec![
            (ContentOrigin::User, true, "user"),
            (
                ContentOrigin::AgentTool {
                    run_id: "run-1".to_owned(),
                    tool_call_id: "call-1".to_owned(),
                },
                false,
                "agentTool",
            ),
            (
                ContentOrigin::Subagent {
                    run_id: "run-2".to_owned(),
                },
                false,
                "subagent",
            ),
            (ContentOrigin::External, false, "external"),
            (ContentOrigin::Git, false, "git"),
            (
                ContentOrigin::McpResource {
                    server_id: "github".to_owned(),
                    uri: "repo://issue/1".to_owned(),
                },
                false,
                "mcpResource",
            ),
            (
                ContentOrigin::FileContent {
                    path: "src/main.rs".to_owned(),
                },
                false,
                "fileContent",
            ),
        ];
        for (origin, trusted, label) in &cases {
            assert_eq!(origin.is_trusted_authority(), *trusted);
            assert_eq!(origin.label(), *label);
            assert!(origin.canonical_label().starts_with(*label));
            let encoded = serde_json::to_string(origin).json_err()?;
            let decoded: ContentOrigin = serde_json::from_str(&encoded).json_err()?;
            assert_eq!(&decoded, origin);
        }
        assert_ne!(
            ContentOrigin::AgentTool {
                run_id: "run-1".to_owned(),
                tool_call_id: "call-1".to_owned(),
            }
            .canonical_label(),
            ContentOrigin::AgentTool {
                run_id: "run-1".to_owned(),
                tool_call_id: "call-2".to_owned(),
            }
            .canonical_label()
        );
        Ok(())
    }
}
