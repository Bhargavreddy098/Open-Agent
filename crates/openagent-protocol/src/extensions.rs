//! Plugin, credential, permission, and skill lifecycle contracts shared across crates.

use crate::models::{HookConfig, McpTransportKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Origin of an installed plugin package.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[non_exhaustive]
pub enum PluginSource {
    /// Installed from a local directory on disk.
    Local {
        /// Absolute filesystem path to the source directory.
        path: String,
    },
    /// Installed by cloning a Git repository.
    Git {
        /// Git repository URL.
        url: String,
        /// Optional branch, tag, or commit reference.
        #[serde(default)]
        git_ref: Option<String>,
    },
    /// Installed from the curated `OpenAgent` plugin catalog.
    Catalog {
        /// Identifier of the catalog entry.
        catalog_id: String,
    },
    /// Installed from the official `OpenAI` plugins marketplace repository.
    OpenAiMarketplace {
        /// Source repository URL (e.g. `https://github.com/openai/plugins.git`).
        repo_url: String,
        /// Plugin folder name inside `plugins/<name>/`.
        plugin_name: String,
    },
}

/// Default approval policy for tools belonging to an MCP server or plugin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ToolApprovalDefault {
    /// Prompt the user unless overridden by an allow rule or bypass mode.
    #[default]
    Ask,
    /// Auto-allow unless denied by Plan mode or an explicit deny rule.
    Allow,
    /// Always deny tool calls from this server/plugin.
    Deny,
}

impl ToolApprovalDefault {
    /// Returns a concise UI label for this policy.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Allow => "Allow",
            Self::Deny => "Deny",
        }
    }
}

/// Permission scope attached to a plugin or MCP integration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPermissionPolicy {
    /// Default approval behavior for MCP tools exposed by this plugin.
    #[serde(default)]
    pub default_mcp_policy: ToolApprovalDefault,
    /// Tool name patterns explicitly allowed without prompting.
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Tool name patterns explicitly denied.
    #[serde(default)]
    pub denied_tools: Vec<String>,
    /// Whether this plugin is allowed to make outbound network calls.
    #[serde(default = "default_true")]
    pub allow_network: bool,
    /// Whether shell lifecycle hooks bundled with this plugin may execute.
    #[serde(default)]
    pub allow_shell_hooks: bool,
}

const fn default_true() -> bool {
    true
}

impl Default for PluginPermissionPolicy {
    fn default() -> Self {
        Self {
            default_mcp_policy: ToolApprovalDefault::Ask,
            allowed_tools: Vec::new(),
            denied_tools: Vec::new(),
            allow_network: true,
            allow_shell_hooks: false,
        }
    }
}

/// Declares an environment/header credential required or optionally used by a plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialSpec {
    /// Environment variable name (e.g. `GITHUB_PERSONAL_ACCESS_TOKEN`).
    pub env_var: String,
    /// Human-readable label shown in the configuration form.
    #[serde(default)]
    pub label: String,
    /// Short setup hint (never a secret value).
    #[serde(default)]
    pub description: String,
    /// Whether the integration requires this credential to connect.
    #[serde(default)]
    pub required: bool,
    /// Whether the value must be masked and stored in the encrypted secret vault.
    #[serde(default = "default_true")]
    pub secret: bool,
}

/// Injection mode controlling how a discovered skill participates in agent turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum SkillMode {
    /// Advertised in the compact catalog and loaded dynamically via `load_skill`.
    #[default]
    Auto,
    /// Full instructions pinned directly into the session's system context.
    Pinned,
    /// Hidden from both catalog and dynamic loading.
    Disabled,
}

impl SkillMode {
    /// Returns a concise UI label for this skill mode.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Pinned => "Pinned",
            Self::Disabled => "Disabled",
        }
    }
}

/// Declarative MCP server specification embedded in a plugin manifest or catalog entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginMcpSpec {
    /// Server identifier scoped to the owning plugin.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Transport protocol (`stdio` or `http`).
    #[serde(default)]
    pub transport: McpTransportKind,
    /// Executable command for stdio servers.
    #[serde(default)]
    pub command: String,
    /// Command arguments for stdio servers.
    #[serde(default)]
    pub args: Vec<String>,
    /// Non-secret static environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Non-secret static HTTP headers (values may reference `${ENV_VAR}`).
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Endpoint URL for Streamable HTTP servers.
    #[serde(default)]
    pub url: String,
    /// Handshake and tool-call timeout in milliseconds.
    #[serde(default = "default_mcp_timeout_ms")]
    pub timeout_ms: u64,
    /// Credential environment variable names resolved from `SecretStore`.
    #[serde(default)]
    pub secret_env_refs: Vec<String>,
    /// Default approval policy for tools exposed by this server.
    #[serde(default)]
    pub default_policy: ToolApprovalDefault,
}

const fn default_mcp_timeout_ms() -> u64 {
    15_000
}

/// Parsed plugin manifest from `.openagent-plugin/plugin.json` or `.claude-plugin/plugin.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    /// Stable lowercase plugin identifier.
    #[serde(default)]
    pub id: String,
    /// Display name.
    #[serde(default)]
    pub name: String,
    /// Semantic version string.
    #[serde(default)]
    pub version: String,
    /// Short summary of what the plugin provides.
    #[serde(default)]
    pub description: String,
    /// Optional author or organization.
    #[serde(default)]
    pub author: String,
    /// Optional source repository URL.
    #[serde(default)]
    pub repository: String,
    /// Optional SPDX license identifier.
    #[serde(default)]
    pub license: String,
    /// Category label (e.g. `GitHub`, `Databases`, `Browser`).
    #[serde(default)]
    pub category: String,
    /// Search keywords.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Bundled MCP server definitions.
    #[serde(default)]
    pub mcp_servers: Vec<PluginMcpSpec>,
    /// Relative path to bundled `skills/` directory (defaults to `"skills"`).
    #[serde(default)]
    pub skills_dir: Option<String>,
    /// Optional lifecycle hooks declared by the plugin.
    #[serde(default)]
    pub hooks: Vec<HookConfig>,
    /// Required or optional credentials for this plugin.
    #[serde(default)]
    pub credentials: Vec<CredentialSpec>,
    /// Default permission policy recommended by the plugin.
    #[serde(default)]
    pub permissions: PluginPermissionPolicy,
}

/// Persisted record representing an installed plugin in `store.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPlugin {
    /// Stable plugin identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Installed version string.
    #[serde(default)]
    pub version: String,
    /// Short description.
    #[serde(default)]
    pub description: String,
    /// Category label.
    #[serde(default)]
    pub category: String,
    /// Optional author.
    #[serde(default)]
    pub author: String,
    /// Optional license.
    #[serde(default)]
    pub license: String,
    /// Optional repository URL.
    #[serde(default)]
    pub repository: String,
    /// Installation origin.
    pub source: PluginSource,
    /// Managed directory path under `<data_dir>/plugins/<id>`.
    pub install_path: String,
    /// Whether this plugin and its owned resources are active.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Epoch milliseconds when initially installed.
    #[serde(default)]
    pub installed_at: u64,
    /// Epoch milliseconds of the last update.
    #[serde(default)]
    pub updated_at: u64,
    /// IDs of MCP servers owned by this plugin in `store.json`.
    #[serde(default)]
    pub mcp_server_ids: Vec<String>,
    /// Skill folder IDs contributed by this plugin.
    #[serde(default)]
    pub skill_ids: Vec<String>,
    /// Hook IDs contributed by this plugin.
    #[serde(default)]
    pub hook_ids: Vec<String>,
    /// Credential declarations needed to configure this plugin.
    #[serde(default)]
    pub credentials: Vec<CredentialSpec>,
}

/// Entry in the curated offline plugin catalog (`plugins/catalog.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCatalogEntry {
    /// Stable unique catalog identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Integration category label.
    pub category: String,
    /// Short description of real capabilities.
    pub description: String,
    /// Catalog package version.
    #[serde(default)]
    pub version: String,
    /// Publisher or maintainer.
    #[serde(default)]
    pub author: String,
    /// Upstream repository URL.
    #[serde(default)]
    pub repository: String,
    /// License identifier.
    #[serde(default)]
    pub license: String,
    /// Search tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Required host executables (e.g. `npx`, `uvx`, `docker`).
    #[serde(default)]
    pub prerequisites: Vec<String>,
    /// MCP server specifications installed by this catalog entry.
    #[serde(default)]
    pub mcp_servers: Vec<PluginMcpSpec>,
    /// Required or optional credentials.
    #[serde(default)]
    pub credentials: Vec<CredentialSpec>,
    /// Default permission policy applied at install time.
    #[serde(default)]
    pub permissions: PluginPermissionPolicy,
    /// Link to official documentation.
    #[serde(default)]
    pub docs_url: String,
}

/// Entry parsed from `OpenAI`'s `.agents/plugins/marketplace.json` catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAiMarketplaceEntry {
    /// Plugin directory/identifier under `plugins/<name>/`.
    pub name: String,
    /// Human-readable display name (from `.codex-plugin/plugin.json` when synced).
    #[serde(default)]
    pub display_name: String,
    /// Short summary description (when manifest metadata is available).
    #[serde(default)]
    pub description: String,
    /// Marketplace category (e.g. `Productivity`, `Developer Tools`).
    #[serde(default)]
    pub category: String,
    /// Relative source path inside the marketplace repo (e.g. `./plugins/linear`).
    #[serde(default)]
    pub source_path: String,
    /// Installation policy reported by marketplace (`AVAILABLE`, etc.).
    #[serde(default)]
    pub installation_policy: String,
    /// Authentication policy reported by marketplace (`ON_INSTALL`, etc.).
    #[serde(default)]
    pub authentication_policy: String,
}

/// Result of verifying host binaries and required credentials for a plugin or catalog entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrerequisiteStatus {
    /// `true` when every required binary and required credential is present.
    pub ready: bool,
    /// Host executables missing from `PATH`.
    #[serde(default)]
    pub missing_binaries: Vec<String>,
    /// Required credential environment variables not configured in vault or env.
    #[serde(default)]
    pub missing_credentials: Vec<String>,
    /// Informational notes (e.g. optional credentials or setup hints).
    #[serde(default)]
    pub notes: Vec<String>,
}
