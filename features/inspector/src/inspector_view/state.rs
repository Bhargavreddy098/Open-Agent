use gpui_kit::assets::IconName;
use gpui_kit::{App, SharedString, Window};
use openagent_protocol::{GitCommitInfo, GitWorktreeInfo};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(super) const MAX_FILES: usize = 250;

/// Lightweight summary of a parallel/background session shown under Subagents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentEntry {
    id: SharedString,
    title: SharedString,
    running: bool,
}

impl SubagentEntry {
    /// Creates a new subagent entry.
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>, running: bool) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            running,
        }
    }

    /// Returns the subagent identifier.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// Returns the subagent title.
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// Returns `true` when the subagent is running.
    pub const fn is_running(&self) -> bool {
        self.running
    }
}

#[derive(Clone, Copy)]
pub(super) struct ActionRowSpec {
    pub(super) icon: IconName,
    pub(super) icon_color: gpui_kit::Hsla,
    pub(super) label: &'static str,
    pub(super) shortcut: Option<&'static str>,
    pub(super) trailing_count: Option<usize>,
    pub(super) chevron: bool,
}

#[derive(Clone, Debug)]
pub(super) struct LocalGitFile {
    pub(super) status: String,
    pub(super) path: String,
}

#[derive(Clone, Debug, Default)]
pub(super) struct LocalGitState {
    pub(super) branch: String,
    pub(super) head: String,
    pub(super) files: Vec<LocalGitFile>,
    pub(super) diff: String,
    pub(super) worktrees: Vec<GitWorktreeInfo>,
    pub(super) commits: Vec<GitCommitInfo>,
    pub(super) error: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) struct TerminalEntry {
    pub(super) cwd: String,
    pub(super) command: String,
    pub(super) output: String,
    pub(super) exit_code: Option<i32>,
}

#[derive(Clone, Debug)]
pub(super) struct WorkspaceFileEntry {
    pub(super) rel_path: String,
    pub(super) full_path: PathBuf,
}

pub(super) type Callback = Rc<dyn Fn(&mut Window, &mut App)>;
pub(super) type TextCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub(super) type GitRefreshCallback = Rc<dyn Fn(&str, &mut App)>;
pub(super) type GitStageAllCallback = Rc<dyn Fn(&str, &mut App)>;
pub(super) type GitCommitCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
pub(super) type GitWorktreeAddCallback = Rc<dyn Fn(&str, &str, &str, &mut Window, &mut App)>;
pub(super) type FileReadCallback = Rc<dyn Fn(&Path, &Path) -> Result<String, String>>;
pub(super) type FileWriteCallback = Rc<dyn Fn(&Path, &Path, &str) -> Result<(), String>>;
pub(super) type FileListCallback = Rc<dyn Fn(&Path, usize, &mut App)>;
pub(super) type TerminalRunCallback = Rc<dyn Fn(String, PathBuf, &mut App)>;
