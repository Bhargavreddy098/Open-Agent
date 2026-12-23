//! File-type, tool-category, and execution-state iconography inspired by
//! Material Icon Theme, Phosphor, and Lucide Animated.

use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla};
use openagent_protocol::{AgentExecutionState, ToolCallCategory, ToolStatus};

/// Semantic color tone associated with a file icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileIconTone {
    /// Default muted neutral.
    Neutral,
    /// Rust / C / C++ / systems languages.
    Systems,
    /// TypeScript / JavaScript / web code.
    Script,
    /// JSON / TOML / YAML / config files.
    Config,
    /// Markdown / docs / text files.
    Docs,
    /// Shell / scripts / automation.
    Shell,
    /// Tests / specs / verification.
    Test,
    /// Git / VCS metadata.
    Git,
}

impl FileIconTone {
    /// Resolves the semantic color for this tone against the active theme.
    pub fn color(self, cx: &App) -> Hsla {
        let colors = &cx.theme().colors;
        match self {
            Self::Neutral | Self::Config => colors.muted_foreground,
            Self::Systems | Self::Git => colors.warning,
            Self::Script => colors.info,
            Self::Docs => colors.accent_foreground,
            Self::Shell | Self::Test => colors.success,
        }
    }
}

/// Resolves a crisp icon and subtle semantic tone for a workspace file path.
// `filename` is derived from `path.to_lowercase()`, so the `.key`/`.pem`
// suffix checks below are intentionally case-insensitive already.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
pub fn file_icon_for(path: &str) -> (IconName, FileIconTone) {
    let lower = path.to_lowercase();
    let filename = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);

    if filename.contains(".test.")
        || filename.contains(".spec.")
        || filename.ends_with("_test.rs")
        || filename.ends_with("_test.go")
    {
        return (IconName::FileCheck, FileIconTone::Test);
    }
    if filename.starts_with(".git") || filename == "codeowners" {
        return (IconName::GitBranch, FileIconTone::Git);
    }
    if filename == "cargo.toml"
        || filename == "cargo.lock"
        || filename == "package.json"
        || filename == "tsconfig.json"
        || filename == "bun.lock"
        || filename == "bun.lockb"
        || filename == "clippy.toml"
        || filename == ".rustfmt.toml"
    {
        return (IconName::FileCog, FileIconTone::Config);
    }
    if filename.starts_with(".env") || filename.ends_with(".key") || filename.ends_with(".pem") {
        return (IconName::FileLock, FileIconTone::Git);
    }
    if filename == "agents.md" || filename == "claude.md" || filename == "skill.md" {
        return (IconName::BookOpen, FileIconTone::Docs);
    }
    if let Some((_, ext)) = filename.rsplit_once('.') {
        return match ext {
            "rs" | "c" | "cc" | "cpp" | "h" | "hpp" | "go" | "zig" | "swift" => {
                (IconName::FileCode, FileIconTone::Systems)
            }
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "rb" | "java" | "kt" | "cs" => {
                (IconName::CodeXml, FileIconTone::Script)
            }
            "json" | "toml" | "yaml" | "yml" | "ini" | "xml" | "sql" => {
                (IconName::FileBraces, FileIconTone::Config)
            }
            "md" | "mdx" | "txt" | "rst" => (IconName::FileText, FileIconTone::Docs),
            "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd" => {
                (IconName::SquareTerminal, FileIconTone::Shell)
            }
            "html" | "css" | "scss" | "svg" => (IconName::Globe, FileIconTone::Script),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" => {
                (IconName::FileImage, FileIconTone::Neutral)
            }
            "diff" | "patch" => (IconName::FileDiff, FileIconTone::Git),
            _ => (IconName::File, FileIconTone::Neutral),
        };
    }
    (IconName::File, FileIconTone::Neutral)
}

/// Returns the primary icon representing a semantic [`ToolCallCategory`].
pub const fn tool_category_icon(category: ToolCallCategory) -> IconName {
    match category {
        ToolCallCategory::FileRead => IconName::FileSearch,
        ToolCallCategory::FileEdit => IconName::FilePenLine,
        ToolCallCategory::FileSearch => IconName::Search,
        ToolCallCategory::Terminal => IconName::SquareTerminal,
        ToolCallCategory::Git => IconName::GitBranch,
        ToolCallCategory::Mcp => IconName::Plug,
        ToolCallCategory::Skill => IconName::Sparkles,
        ToolCallCategory::Subagent => IconName::Bot,
        ToolCallCategory::Verification => IconName::ShieldCheck,
        ToolCallCategory::Planning => IconName::ListChecks,
        ToolCallCategory::Other | _ => IconName::Wrench,
    }
}

/// Returns the icon matching a tool call's lifecycle status.
pub const fn tool_status_icon(status: ToolStatus) -> IconName {
    match status {
        ToolStatus::PendingApproval => IconName::ShieldAlert,
        ToolStatus::Running => IconName::LoaderCircle,
        ToolStatus::Denied => IconName::Lock,
        ToolStatus::Error => IconName::CircleX,
        ToolStatus::Cancelled => IconName::CircleMinus,
        // Completed (and any future variant) resolves to the check icon.
        _ => IconName::CircleCheck,
    }
}

/// Returns the semantic color matching a tool call's lifecycle status.
pub fn tool_status_color(status: ToolStatus, cx: &App) -> Hsla {
    let colors = &cx.theme().colors;
    match status {
        ToolStatus::PendingApproval => colors.warning,
        ToolStatus::Running => colors.info,
        ToolStatus::Completed => colors.success,
        ToolStatus::Denied | ToolStatus::Error => colors.danger,
        // Cancelled (and any future variant) resolves to muted.
        _ => colors.muted_foreground,
    }
}

/// Returns the icon representing the active [`AgentExecutionState`].
pub const fn agent_state_icon(state: AgentExecutionState) -> IconName {
    match state {
        AgentExecutionState::Idle => IconName::CircleDot,
        AgentExecutionState::Preparing => IconName::LoaderCircle,
        AgentExecutionState::Thinking => IconName::BrainCircuit,
        AgentExecutionState::ToolPendingApproval => IconName::ShieldAlert,
        AgentExecutionState::ToolExecuting => IconName::Zap,
        AgentExecutionState::Verifying => IconName::ShieldCheck,
        AgentExecutionState::Compacting => IconName::Layers,
        AgentExecutionState::Recovering => IconName::RefreshCw,
        AgentExecutionState::Completed => IconName::CircleCheck,
        AgentExecutionState::Cancelled => IconName::CircleMinus,
        AgentExecutionState::Error => IconName::CircleX,
        // Streaming (and any future variant) resolves to the activity pulse.
        _ => IconName::Activity,
    }
}

/// Returns the semantic color representing the active [`AgentExecutionState`].
pub fn agent_state_color(state: AgentExecutionState, cx: &App) -> Hsla {
    let colors = &cx.theme().colors;
    match state {
        AgentExecutionState::Preparing
        | AgentExecutionState::Thinking
        | AgentExecutionState::Streaming
        | AgentExecutionState::ToolExecuting
        | AgentExecutionState::Compacting => colors.info,
        AgentExecutionState::ToolPendingApproval | AgentExecutionState::Recovering => {
            colors.warning
        }
        AgentExecutionState::Verifying | AgentExecutionState::Completed => colors.success,
        AgentExecutionState::Error => colors.danger,
        // Idle, Cancelled (and any future variant) resolve to muted.
        _ => colors.muted_foreground,
    }
}
