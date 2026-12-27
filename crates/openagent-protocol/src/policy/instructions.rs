//! Content provenance, workspace instructions, and hashed instruction bundles.

use super::trust::TrustLevel;
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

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
