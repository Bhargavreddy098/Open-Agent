//! Standalone local runtime for openagent: DPAPI secret storage, atomic local
//! persistence, workspace-contained coding tools, permission policies, and
//! `OpenRouter` / OpenAI-compatible SSE streaming agent loop.

mod config;
mod mcp;
mod permission;
mod process;
mod project;
mod session;
mod storage;
mod tool;

pub mod gateway;

use config::{agent, openai_plugins, plugin_catalog, plugins, secrets, skills};
use project::git;
use session::{context, freehand};
use storage::store;
use tool::tools;

pub use config::{telemetry, update};
pub use db::{ArtifactExists, MAX_SQLITE_WRITER_QUEUE, SqliteWriter, SqliteWriterHandle};
pub use permission::{policy, trust};
pub use process::{process_service, shell_exec, terminal};
pub use project::{review, workspace_fs};
pub use session::freehand::artifacts;
pub use session::freehand::bridge::{
    AGGREGATE_UI_BRIDGE_BYTES, AggregateBridgeBudget, BridgeItem, ControlEvent, DeltaKind,
    DrainedBridgeBatch, MAX_BRIDGE_BYTES, MAX_CONTROL_ITEMS, MAX_DELTA_COALESCE_BYTES,
    MAX_DISPLAY_NOTICE_BYTES, MAX_DISPLAY_TOOL_UPDATE_BYTES, PushOutcome, RunEnvelope,
    RunEventBridge, TerminalEvent,
};
pub use session::freehand::recovery::budgets::{
    BudgetExceeded, BudgetReservation, BudgetSnapshot, DispatchPhase, RunBudgetError,
    RunBudgetLedger, RunRecoveryBudget,
};
pub use session::{harness, instructions};
pub use storage::{attempt, billing, db, lease, recovery};

pub use agent::{
    AgentEvent, HarnessNotice, HarnessNoticeKind, execute_hooks_with_timeout,
    fetch_provider_models, is_loopback_endpoint, normalize_api_base, parse_openai_sse_data,
    run_session_start_hooks, validate_gateway_endpoint,
};
pub use context::{
    compact_messages, compact_transcript, compute_context_metrics,
    compute_freehand_context_metrics, estimate_request_overhead_tokens, estimate_tokens,
};
pub use freehand::{
    BashExecResult, BashExecutor, FREEHAND_SYSTEM_PROMPT, FreehandExtensions, FreehandTurnConfig,
    HostShellExecutor, MAX_CONCURRENT_SUBAGENTS, ToolExecutionKey, format_harness_footer,
    format_harness_footer_with_limit, freehand_tool_definitions, repair_dangling_tool_calls,
    resolve_bash_timeout, resolve_host_bash, run_freehand_turn, validate_transcript,
};
pub use gateway::handle::{
    CancelHandle, CancelObserver, DiscoverModelsRequest, ExecutionMode, GatewayPublicError,
    GatewayRuntimeConfig, GatewayRuntimeHandle, GatewayRuntimeLimits, LivenessRequest,
    PolicyEpochHandle, ProbeStatus, ReadinessRequest,
};
pub use git::{
    add_worktree, commit_changes, head_short_sha, list_worktrees, read_git_diff,
    read_git_inspector_snapshot, read_git_status_full, recent_commits, remove_worktree, stage_all,
    stage_file, unstage_file,
};
pub use mcp::{
    McpConnectionPool, call_mcp_tool, probe_mcp_server, probe_mcp_server_with_secrets,
    shutdown_default_mcp_pool,
};
pub use openai_plugins::{
    OPENAI_PLUGINS_REPO_URL, install_openai_plugin, load_openai_marketplace_entries,
    openai_marketplace_repo_dir, parse_openai_marketplace_json, sync_openai_marketplace_repo,
};
pub use plugin_catalog::{
    binary_on_path, check_plugin_prerequisites, check_plugin_prerequisites_cached,
    load_bundled_catalog, parse_catalog_json,
};
pub use plugins::{
    enabled_plugin_skill_roots, install_plugin_from_catalog, install_plugin_from_git,
    install_plugin_from_local, load_plugin_manifest, plugins_root, remove_plugin,
    set_plugin_enabled, update_plugin, validate_plugin_id,
};
pub use secrets::{
    SecretStore, dev_env_file_path, load_dev_env_file, mask_secret, parse_dotenv_entries,
    redact_secrets, redact_with_values, scoped_secret_key,
};
pub use skills::{
    MAX_LOADED_SKILL_CHARS, MAX_PER_SKILL_CHARS, MAX_SKILLS_CATALOG_CHARS,
    MAX_TOTAL_PINNED_SKILLS_CHARS, ParsedSkillFrontmatter, build_active_skills_prompt,
    build_skills_catalog_prompt, discover_all_skills, discover_skills, list_skill_resources,
    parse_frontmatter, parse_skill_frontmatter, read_skill_instructions, read_skill_resource,
};
pub use store::{
    LocalStore, PersistedData, atomic_write_file, default_data_dir, new_id, now_ms,
    validate_session_id,
};
pub use tools::{
    ResolvedMcpTool, ToolExecutionOutput, ToolPolicy, ToolRiskInfo,
    build_extension_tool_definitions, builtin_tools, classify_mcp_tool_risk,
    classify_tool_category, classify_tool_risk, evaluate_mcp_permission, evaluate_permission,
    execute_tool, is_likely_mutating_bash_command, is_read_only_tool, is_verification_command,
    resolve_contained_path, tool_definitions_json, tool_definitions_with_mcp,
};

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::PermissionMode;
    use serde_json::json;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    #[test]
    fn masks_and_redacts_api_keys() {
        let key = "sk-or-v1-1234567890abcdef";
        let masked = mask_secret(key);
        assert!(masked.starts_with("sk-or-"));
        assert!(masked.ends_with("cdef"));
        assert!(!masked.contains("1234567890"));

        let err = format!("HTTP 401 with key {key} failed");
        let redacted = redact_secrets(&err);
        assert!(!redacted.contains("1234567890"));
        assert!(redacted.contains("[REDACTED]"));
    }

    #[test]
    fn normalizes_openrouter_and_openai_urls() {
        assert_eq!(
            normalize_api_base("https://openrouter.ai"),
            "https://openrouter.ai/api/v1"
        );
        assert_eq!(
            normalize_api_base("https://openrouter.ai/api/v1/"),
            "https://openrouter.ai/api/v1"
        );
        assert_eq!(
            normalize_api_base("http://127.0.0.1:8080"),
            "http://127.0.0.1:8080/v1"
        );
    }

    #[test]
    fn parses_openai_sse_chunks_and_done() {
        assert!(parse_openai_sse_data("data: [DONE]").is_none());
        assert!(parse_openai_sse_data(": keep-alive").is_none());
        let val = parse_openai_sse_data(r#"data: {"choices":[{"delta":{"content":"hi"}}]}"#);
        assert_eq!(
            val.and_then(|v| v["choices"][0]["delta"]["content"]
                .as_str()
                .map(str::to_owned)),
            Some("hi".to_owned())
        );
    }

    #[test]
    fn blocks_path_traversal_outside_workspace() {
        let root = Path::new("D:/example/workspace");
        assert!(resolve_contained_path(root, "../secret.txt").is_err());
        assert!(resolve_contained_path(root, "src/../../escape.txt").is_err());
        assert_eq!(
            resolve_contained_path(root, "src/main.rs").ok(),
            Some(root.join("src/main.rs"))
        );
    }

    #[test]
    fn enforces_permission_modes() {
        let args: BTreeMap<String, serde_json::Value> =
            BTreeMap::from([("command".to_owned(), json!("cargo test"))]);
        let chained_args: BTreeMap<String, serde_json::Value> =
            BTreeMap::from([("command".to_owned(), json!("cargo test && rm -rf /"))]);
        let empty = BTreeSet::new();
        assert_eq!(
            evaluate_permission(
                PermissionMode::Ask,
                false,
                "update_plan",
                &args,
                &empty,
                &[]
            ),
            ToolPolicy::Allow
        );
        assert_eq!(
            evaluate_permission(
                PermissionMode::Ask,
                false,
                "spawn_subagent",
                &args,
                &empty,
                &[]
            ),
            ToolPolicy::Allow
        );
        assert_eq!(
            evaluate_permission(PermissionMode::Ask, false, "bash", &args, &empty, &[]),
            ToolPolicy::Ask
        );
        assert_eq!(
            evaluate_permission(PermissionMode::Plan, false, "bash", &args, &empty, &[]),
            ToolPolicy::Deny
        );
        assert_eq!(
            evaluate_permission(
                PermissionMode::AcceptEdits,
                false,
                "bash",
                &args,
                &empty,
                &[]
            ),
            ToolPolicy::Ask
        );
        assert_eq!(
            evaluate_permission(PermissionMode::Auto, false, "bash", &args, &empty, &[]),
            ToolPolicy::Allow
        );
        assert_eq!(
            evaluate_permission(
                PermissionMode::Auto,
                false,
                "bash",
                &chained_args,
                &empty,
                &[]
            ),
            ToolPolicy::Ask
        );
        let rules = vec!["bash:cargo*".to_owned()];
        assert_eq!(
            evaluate_permission(PermissionMode::Ask, false, "bash", &args, &empty, &rules),
            ToolPolicy::Allow
        );
        let legacy_rules = vec!["run_command:cargo*".to_owned()];
        assert_eq!(
            evaluate_permission(
                PermissionMode::Ask,
                false,
                "bash",
                &args,
                &empty,
                &legacy_rules
            ),
            ToolPolicy::Allow
        );
    }

    #[test]
    fn builtin_tools_matches_advertised_definitions() {
        let defs = tool_definitions_json();
        let def_names: BTreeSet<String> = defs
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                item.get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
            .collect();
        let listed = builtin_tools();
        let listed_names: BTreeSet<String> = listed.iter().map(|t| t.name.clone()).collect();
        assert_eq!(listed.len(), 4);
        assert_eq!(listed.len(), def_names.len());
        assert_eq!(listed_names, def_names);
        assert_eq!(
            listed_names,
            BTreeSet::from([
                "bash".to_owned(),
                "update_plan".to_owned(),
                "spawn_subagent".to_owned(),
                "read_artifact".to_owned(),
            ])
        );
        for tool in listed {
            assert_eq!(tool.read_only, is_read_only_tool(&tool.name));
        }
    }

    #[test]
    fn classifies_tool_categories_and_verification_commands() {
        use openagent_protocol::ToolCallCategory;
        let test_args = BTreeMap::from([("command".to_owned(), json!("cargo test --workspace"))]);
        assert!(is_verification_command("cargo test --workspace"));
        assert!(!is_verification_command("ls -la"));
        assert_eq!(
            classify_tool_category("bash", &test_args),
            ToolCallCategory::Verification
        );
        assert_eq!(
            classify_tool_category(
                "bash",
                &BTreeMap::from([("command".to_owned(), json!("ls -la"))])
            ),
            ToolCallCategory::Terminal
        );
        assert_eq!(
            classify_tool_category("update_plan", &BTreeMap::new()),
            ToolCallCategory::Planning
        );
        assert_eq!(
            classify_tool_category("mcp__github__search", &BTreeMap::new()),
            ToolCallCategory::Mcp
        );
        assert_eq!(
            classify_tool_category("spawn_subagent", &BTreeMap::new()),
            ToolCallCategory::Subagent
        );
        assert_eq!(
            classify_tool_risk("bash", &test_args).suggested_rule,
            "bash:cargo test --workspace"
        );
    }

    #[test]
    fn parses_skill_frontmatter() {
        let raw =
            "---\nname: \"rust-pro\"\ndescription: >\n  Fast safe Rust\n  patterns.\n---\n# Body\n";
        let (name, desc) = parse_frontmatter(raw);
        assert_eq!(name.as_deref(), Some("rust-pro"));
        assert_eq!(desc, "Fast safe Rust patterns.");
    }
}
