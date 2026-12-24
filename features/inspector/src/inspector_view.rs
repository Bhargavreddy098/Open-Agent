//! Right-side inspector panel matching Electron's `RightInspector.tsx` with
//! working local views for Review/Git Diff, Files/Editor, Terminal, Browser, and Side Questions.
//! All filesystem and shell work is delegated to host callback ports wired by the
//! desktop shell into `openagent-runtime`; this crate performs no direct I/O.

use gpui_kit::assets::IconName;
use gpui_kit::component::diff::{Diff, DiffFile, DiffMode, DiffState};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, ElementId, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use openagent_protocol::{
    AutomationKind, AutomationTask, GitCommitInfo, GitInspectorSnapshot, GitStatusInfo,
    GitWorktreeInfo, InspectorView, SessionCheckpoint, ToolCallRecord, ToolStatus,
};
use openagent_theme::{card_shadow, file_icon_for, format_duration_ms, motion_slide_x, pulse_dot};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const MAX_FILES: usize = 250;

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
struct ActionRowSpec {
    icon: IconName,
    icon_color: gpui_kit::Hsla,
    label: &'static str,
    shortcut: Option<&'static str>,
    trailing_count: Option<usize>,
    chevron: bool,
}

#[derive(Clone, Debug)]
struct LocalGitFile {
    status: String,
    path: String,
}

#[derive(Clone, Debug, Default)]
struct LocalGitState {
    branch: String,
    head: String,
    files: Vec<LocalGitFile>,
    diff: String,
    worktrees: Vec<GitWorktreeInfo>,
    commits: Vec<GitCommitInfo>,
    error: Option<String>,
}

#[derive(Clone, Debug)]
struct TerminalEntry {
    cwd: String,
    command: String,
    output: String,
    exit_code: Option<i32>,
}

#[derive(Clone, Debug)]
struct WorkspaceFileEntry {
    rel_path: String,
    full_path: PathBuf,
}

type Callback = Rc<dyn Fn(&mut Window, &mut App)>;
type TextCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type GitRefreshCallback = Rc<dyn Fn(&str, &mut App)>;
type GitStageAllCallback = Rc<dyn Fn(&str, &mut App)>;
type GitCommitCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
type GitWorktreeAddCallback = Rc<dyn Fn(&str, &str, &str, &mut Window, &mut App)>;
type FileReadCallback = Rc<dyn Fn(&Path, &Path) -> Result<String, String>>;
type FileWriteCallback = Rc<dyn Fn(&Path, &Path, &str) -> Result<(), String>>;
type FileListCallback = Rc<dyn Fn(&Path, usize, &mut App)>;
type TerminalRunCallback = Rc<dyn Fn(String, PathBuf, &mut App)>;

/// Stateful right-side inspector panel owning the overview hub and live sub-views.
pub struct InspectorViewPanel {
    search_input: Entity<InputState>,
    side_question_input: Entity<InputState>,
    terminal_input: Entity<InputState>,
    browser_url_input: Entity<InputState>,
    commit_msg_input: Entity<InputState>,
    worktree_branch_input: Entity<InputState>,
    checkpoint_label_input: Entity<InputState>,
    editor_state: Entity<TextareaState>,
    diff_state: Entity<DiffState>,
    diff_mode: DiffMode,
    git_action_status: Option<String>,
    query: String,
    side_question_draft: String,
    terminal_draft: String,
    active_view: InspectorView,
    show_all_tasks: bool,
    menu_open: bool,
    preview_url: SharedString,
    browser_status: Option<String>,
    workspace_path: Option<PathBuf>,
    workspace_files: Vec<WorkspaceFileEntry>,
    open_file_path: Option<PathBuf>,
    open_file_label: SharedString,
    editor_status: Option<String>,
    local_git: LocalGitState,
    terminal_cwd: PathBuf,
    terminal_history: Vec<TerminalEntry>,
    terminal_active_cmd: Option<(String, String)>,
    terminal_running: bool,
    side_questions: Vec<String>,
    git_status: Option<GitStatusInfo>,
    subagents: Vec<SubagentEntry>,
    background_tasks: Vec<ToolCallRecord>,
    checkpoints: Vec<SessionCheckpoint>,
    automations: Vec<AutomationTask>,
    plugins_count: usize,
    on_open_plugins: Option<Callback>,
    on_side_question: Option<TextCallback>,
    on_new_session: Option<Callback>,
    on_hide_panel: Option<Callback>,
    on_open_folder: Option<Callback>,
    on_create_checkpoint: Option<TextCallback>,
    on_restore_checkpoint: Option<TextCallback>,
    on_run_automation: Option<TextCallback>,
    on_switch_worktree: Option<TextCallback>,
    on_git_refresh: Option<GitRefreshCallback>,
    on_git_stage_all: Option<GitStageAllCallback>,
    on_git_commit: Option<GitCommitCallback>,
    on_git_add_worktree: Option<GitWorktreeAddCallback>,
    on_read_file: Option<FileReadCallback>,
    on_write_file: Option<FileWriteCallback>,
    on_list_files: Option<FileListCallback>,
    on_terminal_run: Option<TerminalRunCallback>,
    _subscriptions: Vec<Subscription>,
}

impl InspectorViewPanel {
    /// Creates a new inspector panel defaulting to the overview hub.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search or enter a URL"));
        let side_question_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Ask anything about this codebase...")
        });
        let terminal_input = cx.new(|cx| InputState::new(window, cx));
        let browser_url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://localhost:5173"));
        let commit_msg_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Commit message..."));
        let worktree_branch_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("feat/new-branch"));
        let checkpoint_label_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Checkpoint label..."));
        let editor_state = cx.new(|cx| TextareaState::new(window, cx));
        let diff_state = cx.new(|cx| DiffState::new(Vec::<DiffFile>::new(), cx));

        let search_sub = cx.subscribe_in(
            &search_input,
            window,
            |this, state, event, window, cx| match event {
                InputEvent::Change => {
                    this.query = state.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let value = this.query.trim().to_owned();
                    if looks_like_url(&value) {
                        let url = normalize_url(&value);
                        this.preview_url = url.clone().into();
                        this.browser_url_input.update(cx, |input, cx| {
                            input.set_value(&url, window, cx);
                        });
                        this.query.clear();
                        this.active_view = InspectorView::Preview;
                        this.search_input.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                        });
                        cx.notify();
                    }
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let side_sub = cx.subscribe_in(
            &side_question_input,
            window,
            |this, state, event, window, cx| match event {
                InputEvent::Change => {
                    this.side_question_draft = state.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.submit_side_question(window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let term_sub = cx.subscribe_in(
            &terminal_input,
            window,
            |this, state, event, window, cx| match event {
                InputEvent::Change => {
                    this.terminal_draft = state.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.run_terminal_command(window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let browser_sub = cx.subscribe_in(
            &browser_url_input,
            window,
            |this, state, event, window, cx| match event {
                InputEvent::Change => {
                    this.preview_url = state.read(cx).value().to_string().into();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let raw = this.preview_url.to_string();
                    if !raw.trim().is_empty() {
                        let url = normalize_url(&raw);
                        this.preview_url = url.clone().into();
                        cx.open_url(&url);
                        this.browser_status =
                            Some(format!("Opened {url} in your default browser."));
                        let _ = window;
                        cx.notify();
                    }
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let mut this = Self {
            search_input,
            side_question_input,
            terminal_input,
            browser_url_input,
            commit_msg_input,
            worktree_branch_input,
            checkpoint_label_input,
            editor_state,
            diff_state,
            diff_mode: DiffMode::Unified,
            git_action_status: None,
            query: String::new(),
            side_question_draft: String::new(),
            terminal_draft: String::new(),
            active_view: InspectorView::Overview,
            show_all_tasks: false,
            menu_open: false,
            preview_url: String::new().into(),
            browser_status: None,
            workspace_path: None,
            workspace_files: Vec::new(),
            open_file_path: None,
            open_file_label: SharedString::from("No file selected"),
            editor_status: None,
            local_git: LocalGitState::default(),
            terminal_cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            terminal_history: Vec::new(),
            terminal_active_cmd: None,
            terminal_running: false,
            side_questions: Vec::new(),
            git_status: None,
            subagents: Vec::new(),
            background_tasks: Vec::new(),
            checkpoints: Vec::new(),
            automations: Vec::new(),
            plugins_count: 0,
            on_open_plugins: None,
            on_side_question: None,
            on_new_session: None,
            on_hide_panel: None,
            on_open_folder: None,
            on_create_checkpoint: None,
            on_restore_checkpoint: None,
            on_run_automation: None,
            on_switch_worktree: None,
            on_git_refresh: None,
            on_git_stage_all: None,
            on_git_commit: None,
            on_git_add_worktree: None,
            on_read_file: None,
            on_write_file: None,
            on_list_files: None,
            on_terminal_run: None,
            _subscriptions: vec![search_sub, side_sub, term_sub, browser_sub],
        };
        if let Ok(cwd) = std::env::current_dir() {
            this.workspace_path = Some(cwd);
            this.refresh_files(cx);
            this.refresh_git(cx);
        }
        this
    }

    /// Sets the active local workspace directory and refreshes Files and Review data.
    pub fn set_workspace_path(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if let Some(ref next_cwd) = path {
            self.terminal_cwd = next_cwd.clone();
        }
        self.workspace_path = path;
        self.open_file_path = None;
        self.open_file_label = SharedString::from("No file selected");
        self.editor_status = None;
        self.refresh_files(cx);
        self.refresh_git(cx);
        cx.notify();
    }

    /// Switches the active inspector view and refreshes data when entering Files or Review.
    pub fn set_view(&mut self, view: InspectorView, cx: &mut Context<Self>) {
        self.active_view = view;
        self.menu_open = false;
        match view {
            InspectorView::Files => self.refresh_files(cx),
            InspectorView::Changes | InspectorView::Review => self.refresh_git(cx),
            _ => {}
        }
        cx.notify();
    }

    /// Updates live git status displayed under Review.
    pub fn set_git_status(&mut self, status: Option<GitStatusInfo>, cx: &mut Context<Self>) {
        self.git_status = status;
        cx.notify();
    }

    /// Applies a full git snapshot returned by the runtime to the review and worktree views.
    pub fn set_git_snapshot(&mut self, snapshot: GitInspectorSnapshot, cx: &mut Context<Self>) {
        let parsed_files = DiffFile::parse(&snapshot.diff).unwrap_or_default();
        self.diff_state.update(cx, |ds, cx| {
            ds.set_files(parsed_files, cx);
        });
        self.local_git = LocalGitState {
            branch: snapshot.status.branch.clone(),
            head: snapshot.status.head.clone(),
            files: snapshot
                .status
                .files
                .iter()
                .map(|f| LocalGitFile {
                    status: f.status.clone(),
                    path: f.path.clone(),
                })
                .collect(),
            diff: snapshot.diff,
            worktrees: snapshot.status.worktrees.clone(),
            commits: snapshot.status.commits.clone(),
            error: snapshot.error,
        };
        self.git_status = Some(snapshot.status);
        cx.notify();
    }

    /// Updates the transient git action status line.
    pub fn set_git_action_status(&mut self, status: Option<String>, cx: &mut Context<Self>) {
        self.git_action_status = status;
        cx.notify();
    }

    /// Applies the result of staging all changes.
    pub fn set_git_stage_all_result(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.git_action_status = Some(match result {
            Ok(()) => "Staged all changes.".to_owned(),
            Err(err) => err,
        });
        cx.notify();
    }

    /// Applies the result of committing staged changes and clears the input on success.
    pub fn set_git_commit_result(
        &mut self,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(_) => {
                self.commit_msg_input.update(cx, |inp, cx| {
                    inp.set_value("", window, cx);
                });
                self.git_action_status = Some("Committed changes.".to_owned());
            }
            Err(err) => {
                self.git_action_status = Some(err);
            }
        }
        cx.notify();
    }

    /// Applies the result of creating a worktree and clears the branch input on success.
    pub fn set_git_worktree_result(
        &mut self,
        target: &str,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(_) => {
                self.worktree_branch_input.update(cx, |i, cx| {
                    i.set_value("", window, cx);
                });
                self.git_action_status = Some(format!("Created worktree at {target}"));
            }
            Err(err) => {
                self.git_action_status = Some(err);
            }
        }
        cx.notify();
    }

    /// Replaces the Files view listing with a freshly enumerated workspace snapshot.
    pub fn set_workspace_files(&mut self, files: Vec<(String, PathBuf)>, cx: &mut Context<Self>) {
        self.workspace_files = files
            .into_iter()
            .map(|(rel_path, full_path)| WorkspaceFileEntry {
                rel_path,
                full_path,
            })
            .collect();
        cx.notify();
    }

    /// Applies a finished terminal command to the history, tracks the new cwd,
    /// and refreshes git state. Uses the prompt/command captured when the
    /// command started; stale results without an active command are ignored.
    pub fn push_terminal_result(
        &mut self,
        raw_stdout: &str,
        raw_stderr: &str,
        exit_code: Option<i32>,
        cx: &mut Context<Self>,
    ) {
        self.terminal_running = false;
        let Some((prompt_label, command)) = self.terminal_active_cmd.take() else {
            cx.notify();
            return;
        };
        let (stdout, next_cwd) = split_cwd_sentinel(raw_stdout);
        let stderr = raw_stderr.trim_end();
        let output = match (stdout.trim().is_empty(), raw_stderr.trim().is_empty()) {
            (true, true) => String::new(),
            (false, true) => stdout,
            (true, false) => stderr.to_owned(),
            (false, false) => format!("{stdout}\n{stderr}"),
        };
        if let Some(dir) = next_cwd {
            self.terminal_cwd = dir;
        }
        self.terminal_history.push(TerminalEntry {
            cwd: prompt_label,
            command,
            output,
            exit_code,
        });
        self.refresh_git(cx);
        cx.notify();
    }

    /// Updates parallel subagent entries.
    pub fn set_subagents(&mut self, subagents: Vec<SubagentEntry>, cx: &mut Context<Self>) {
        self.subagents = subagents;
        cx.notify();
    }

    /// Updates background tasks derived from session tool calls.
    pub fn set_background_tasks(&mut self, tasks: Vec<ToolCallRecord>, cx: &mut Context<Self>) {
        self.background_tasks = tasks;
        cx.notify();
    }

    /// Sets the connected plugins count badge.
    pub fn set_plugins_count(&mut self, count: usize, cx: &mut Context<Self>) {
        self.plugins_count = count;
        cx.notify();
    }

    /// Updates saved session checkpoints shown in the Checkpoints sub-view.
    pub fn set_checkpoints(&mut self, checkpoints: Vec<SessionCheckpoint>, cx: &mut Context<Self>) {
        self.checkpoints = checkpoints;
        cx.notify();
    }

    /// Updates saved workspace automations shown in the Automations sub-view.
    pub fn set_automations(&mut self, automations: Vec<AutomationTask>, cx: &mut Context<Self>) {
        self.automations = automations;
        cx.notify();
    }

    /// Registers callback invoked when creating a session checkpoint.
    pub fn set_on_create_checkpoint(
        &mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.on_create_checkpoint = Some(Rc::new(handler));
    }

    /// Registers callback invoked when restoring a session checkpoint.
    pub fn set_on_restore_checkpoint(
        &mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.on_restore_checkpoint = Some(Rc::new(handler));
    }

    /// Registers callback invoked when running an automation task.
    pub fn set_on_run_automation(
        &mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.on_run_automation = Some(Rc::new(handler));
    }

    /// Registers callback invoked when switching workspace to a git worktree path.
    pub fn set_on_switch_worktree(
        &mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.on_switch_worktree = Some(Rc::new(handler));
    }

    /// Registers callback invoked to refresh git status, diff, worktrees, and commits.
    pub fn set_on_git_refresh(&mut self, handler: impl Fn(&str, &mut App) + 'static) {
        self.on_git_refresh = Some(Rc::new(handler));
    }

    /// Registers callback invoked to stage all working-tree changes.
    pub fn set_on_git_stage_all(&mut self, handler: impl Fn(&str, &mut App) + 'static) {
        self.on_git_stage_all = Some(Rc::new(handler));
    }

    /// Registers callback invoked to commit staged changes.
    pub fn set_on_git_commit(
        &mut self,
        handler: impl Fn(&str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.on_git_commit = Some(Rc::new(handler));
    }

    /// Registers callback invoked to add a git worktree on a new branch.
    pub fn set_on_git_add_worktree(
        &mut self,
        handler: impl Fn(&str, &str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.on_git_add_worktree = Some(Rc::new(handler));
    }

    /// Registers callback invoked to read a workspace file into the editor.
    pub fn set_on_read_file(
        &mut self,
        handler: impl Fn(&Path, &Path) -> Result<String, String> + 'static,
    ) {
        self.on_read_file = Some(Rc::new(handler));
    }

    /// Registers callback invoked to persist editor content back to disk.
    pub fn set_on_write_file(
        &mut self,
        handler: impl Fn(&Path, &Path, &str) -> Result<(), String> + 'static,
    ) {
        self.on_write_file = Some(Rc::new(handler));
    }

    /// Registers callback invoked to enumerate workspace files for the Files view.
    pub fn set_on_list_files(&mut self, handler: impl Fn(&Path, usize, &mut App) + 'static) {
        self.on_list_files = Some(Rc::new(handler));
    }

    /// Registers callback invoked to run a terminal command in the host shell.
    pub fn set_on_terminal_run(&mut self, handler: impl Fn(String, PathBuf, &mut App) + 'static) {
        self.on_terminal_run = Some(Rc::new(handler));
    }

    /// Registers callback invoked when clicking `Plugins`.
    pub fn set_on_open_plugins(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_plugins = Some(Rc::new(handler));
    }

    /// Registers callback invoked when submitting a side question.
    pub fn set_on_side_question(
        &mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) {
        self.on_side_question = Some(Rc::new(handler));
    }

    /// Registers callback invoked from the overflow menu `New session` entry.
    pub fn set_on_new_session(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_new_session = Some(Rc::new(handler));
    }

    /// Registers callback invoked when hiding the panel.
    pub fn set_on_hide_panel(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_hide_panel = Some(Rc::new(handler));
    }

    /// Registers callback invoked when the user clicks `Open folder` inside an empty sub-view.
    pub fn set_on_open_folder(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_folder = Some(Rc::new(handler));
    }

    fn refresh_files(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.workspace_path.clone() else {
            self.workspace_files.clear();
            return;
        };
        let Some(handler) = self.on_list_files.clone() else {
            return;
        };
        handler(&root, MAX_FILES, cx);
    }

    fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.workspace_path.clone() else {
            self.local_git = LocalGitState::default();
            return;
        };
        let Some(handler) = self.on_git_refresh.clone() else {
            return;
        };
        let root_str = root.display().to_string();
        handler(&root_str, cx);
    }

    fn open_file(
        &mut self,
        full_path: PathBuf,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace_root = self.workspace_path.clone().unwrap_or_default();
        let read_result = match &self.on_read_file {
            Some(handler) => handler(&workspace_root, &full_path),
            None => Err("File reading is unavailable.".to_owned()),
        };
        match read_result {
            Ok(content) => {
                self.open_file_path = Some(full_path);
                self.open_file_label = label.into();
                self.editor_status = None;
                self.editor_state.update(cx, |state, cx| {
                    state.set_value(&content, window, cx);
                });
                self.active_view = InspectorView::Editor;
            }
            Err(err) => {
                self.open_file_path = None;
                self.open_file_label = label.into();
                self.editor_status = Some(format!("Could not read file: {err}"));
                self.active_view = InspectorView::Editor;
            }
        }
        cx.notify();
    }

    fn save_active_file(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.open_file_path.clone() else {
            return;
        };
        let content = self.editor_state.read(cx).value().to_string();
        let workspace_root = self.workspace_path.clone().unwrap_or_default();
        let write_result = match &self.on_write_file {
            Some(handler) => handler(&workspace_root, &path, &content),
            None => Err("File writing is unavailable.".to_owned()),
        };
        match write_result {
            Ok(()) => {
                self.editor_status = Some("Saved".to_owned());
                self.refresh_git(cx);
            }
            Err(err) => {
                self.editor_status = Some(format!("Save failed: {err}"));
            }
        }
        cx.notify();
    }

    fn run_terminal_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cmd = self.terminal_draft.trim().to_owned();
        if cmd.is_empty() || self.terminal_running {
            return;
        }
        self.terminal_draft.clear();
        self.terminal_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        if matches!(cmd.to_lowercase().as_str(), "clear" | "cls") {
            self.terminal_history.clear();
            cx.notify();
            return;
        }
        let Some(handler) = self.on_terminal_run.clone() else {
            return;
        };
        let cwd = self.terminal_cwd.clone();
        let prompt_label = format_prompt(&cwd);
        self.terminal_active_cmd = Some((prompt_label, cmd.clone()));
        self.terminal_running = true;
        handler(cmd, cwd, cx);
        cx.notify();
    }

    fn submit_side_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trimmed = self.side_question_draft.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        self.side_question_draft.clear();
        self.side_question_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.side_questions.push(trimmed.clone());
        if let Some(cb) = self.on_side_question.clone() {
            window.defer(cx, move |window, cx| {
                cb(&trimmed, window, cx);
            });
        }
        cx.notify();
    }

    fn matches(&self, label: &str) -> bool {
        let needle = self.query.trim().to_lowercase();
        needle.is_empty() || label.to_lowercase().contains(&needle)
    }

    fn render_count_pill(count: usize, cx: &Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_0p5()
            .rounded_full()
            .bg(cx.theme().muted)
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(count.to_string())
    }

    fn action_row(
        id: impl Into<ElementId>,
        spec: ActionRowSpec,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let bg = cx.theme().background;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;

        h_flex()
            .id(id.into())
            .w_full()
            .py_1()
            .px_1()
            .gap_2()
            .items_center()
            .justify_between()
            .rounded(px(8.))
            .cursor(CursorStyle::PointingHand)
            .text_color(fg)
            .hover(move |s| s.bg(hover_bg))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .min_w_0()
                    .child(
                        Icon::new(spec.icon)
                            .size(px(15.))
                            .text_color(spec.icon_color),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(spec.label),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .flex_shrink_0()
                    .when_some(spec.trailing_count, |r, count| {
                        r.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(muted)
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted_fg)
                                .child(count.to_string()),
                        )
                    })
                    .when_some(spec.shortcut, |r, kbd| {
                        r.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(6.))
                                .bg(hover_bg)
                                .text_size(px(11.))
                                .text_color(muted_fg)
                                .child(kbd),
                        )
                    })
                    .when(spec.chevron, |r| {
                        r.child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(13.5))
                                .text_color(muted_fg),
                        )
                    })
                    .when(!spec.chevron, |r| {
                        r.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(26.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .text_color(muted_fg)
                                .child(Icon::new(IconName::Ellipsis).size(px(13.))),
                        )
                    }),
            )
            .on_click(move |_, window, cx| on_click(window, cx))
    }

    fn render_overview(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_plugins = self.on_open_plugins.clone();
        let on_new_session = self.on_new_session.clone();
        let on_hide = self.on_hide_panel.clone();
        let on_hide_tab = on_hide.clone();
        let changed_count = self
            .git_status
            .as_ref()
            .map_or(self.local_git.files.len(), |git| git.files.len());
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let popover_bg = cx.theme().popover;
        let info = cx.theme().colors.info;
        let success = cx.theme().colors.success;

        let visible_tasks = if self.show_all_tasks {
            &self.background_tasks[..]
        } else {
            let end = self.background_tasks.len().min(4);
            &self.background_tasks[..end]
        };

        v_flex()
            .id("inspector-overview-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_4()
            // Top inspector tab bar matching Stitch Screen 2
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                h_flex()
                                    .id("inspector-tab-overview")
                                    .px_2()
                                    .py_1()
                                    .gap_2()
                                    .items_center()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(bg)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Overview")
                                    .child(
                                        Icon::new(IconName::X)
                                            .size(px(12.))
                                            .text_color(muted_fg),
                                    )
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_hide_tab {
                                            cb(window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id("inspector-new-side-tab")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.))
                                    .rounded(px(8.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::Plus).size(px(14.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_view(InspectorView::SideQuestion, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .id("inspector-overflow")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.))
                                    .rounded(px(8.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::EllipsisVertical).size(px(14.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.menu_open = !this.menu_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("inspector-close-panel")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.))
                                    .rounded(px(8.))
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::X).size(px(14.)))
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_hide {
                                            cb(window, cx);
                                        }
                                    }),
                            ),
                    ),
            )
            // Search / Address bar matching Stitch Screen 2
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(36.))
                            .px_2p5()
                            .gap_2()
                            .items_center()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(Icon::new(IconName::Globe).size(px(15.)).text_color(info))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.search_input).appearance(false)),
                            ),
                    )
                    .when(self.menu_open, |col| {
                        let on_hide_menu = self.on_hide_panel.clone();
                        col.child(
                            v_flex()
                                .p_1p5()
                                .gap_0p5()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(border)
                                .bg(popover_bg)
                                .child(
                                    div()
                                        .id("inspector-menu-new-session")
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(px(6.))
                                        .text_size(px(13.))
                                        .text_color(fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child("New session")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.menu_open = false;
                                            if let Some(cb) = on_new_session.clone() {
                                                window.defer(cx, move |window, cx| {
                                                    cb(window, cx);
                                                });
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("inspector-menu-review")
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(px(6.))
                                        .text_size(px(13.))
                                        .text_color(fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child("PR & Branch Review")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Review, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("inspector-menu-hide")
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(px(6.))
                                        .text_size(px(13.))
                                        .text_color(fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg))
                                        .child("Hide panel")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.menu_open = false;
                                            if let Some(cb) = on_hide_menu.clone() {
                                                window.defer(cx, move |window, cx| {
                                                    cb(window, cx);
                                                });
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                    }),
            )
            // Tools section matching Stitch Screen 2
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .px_1()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_fg)
                            .child("Tools"),
                    )
                    .when(self.matches("Terminal"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-terminal",
                            ActionRowSpec {
                                icon: IconName::SquareTerminal,
                                icon_color: success,
                                label: "Terminal",
                                shortcut: Some("^`"),
                                trailing_count: None,
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Terminal, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Browser"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-browser",
                            ActionRowSpec {
                                icon: IconName::Globe,
                                icon_color: info,
                                label: "Browser",
                                shortcut: None,
                                trailing_count: None,
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Preview, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Open File"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-open-file",
                            ActionRowSpec {
                                icon: IconName::File,
                                icon_color: info,
                                label: "Open File",
                                shortcut: None,
                                trailing_count: None,
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Files, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Review"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-review",
                            ActionRowSpec {
                                icon: IconName::FilePlusCorner,
                                icon_color: muted_fg,
                                label: "Review",
                                shortcut: None,
                                trailing_count: (changed_count > 0).then_some(changed_count),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Changes, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Side Question"), |col| {
                        let entity = cx.entity().downgrade();
                        col.child(Self::action_row(
                            "inspector-action-side-question",
                            ActionRowSpec {
                                icon: IconName::MessageSquarePlus,
                                icon_color: muted_fg,
                                label: "Side Question",
                                shortcut: None,
                                trailing_count: (!self.side_questions.is_empty())
                                    .then_some(self.side_questions.len()),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::SideQuestion, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Worktrees"), |col| {
                        let entity = cx.entity().downgrade();
                        let wt_count = self.local_git.worktrees.len();
                        col.child(Self::action_row(
                            "inspector-action-worktrees",
                            ActionRowSpec {
                                icon: IconName::FolderGit2,
                                icon_color: muted_fg,
                                label: "Worktrees",
                                shortcut: None,
                                trailing_count: (wt_count > 0).then_some(wt_count),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Worktrees, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Checkpoints"), |col| {
                        let entity = cx.entity().downgrade();
                        let cp_count = self.checkpoints.len();
                        col.child(Self::action_row(
                            "inspector-action-checkpoints",
                            ActionRowSpec {
                                icon: IconName::Clock,
                                icon_color: muted_fg,
                                label: "Checkpoints",
                                shortcut: None,
                                trailing_count: (cp_count > 0).then_some(cp_count),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Checkpoints, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Automations"), |col| {
                        let entity = cx.entity().downgrade();
                        let auto_count = self.automations.len();
                        col.child(Self::action_row(
                            "inspector-action-automations",
                            ActionRowSpec {
                                icon: IconName::Zap,
                                icon_color: muted_fg,
                                label: "Automations",
                                shortcut: None,
                                trailing_count: (auto_count > 0).then_some(auto_count),
                                chevron: false,
                            },
                            cx,
                            move |_, cx| {
                                if let Some(panel) = entity.upgrade() {
                                    panel.update(cx, |this, cx| {
                                        this.set_view(InspectorView::Automations, cx);
                                    });
                                }
                            },
                        ))
                    })
                    .when(self.matches("Plugins"), |col| {
                        let cb = on_plugins.clone();
                        col.child(Self::action_row(
                            "inspector-action-plugins",
                            ActionRowSpec {
                                icon: IconName::Puzzle,
                                icon_color: muted_fg,
                                label: "Plugins",
                                shortcut: None,
                                trailing_count: (self.plugins_count > 0)
                                    .then_some(self.plugins_count),
                                chevron: true,
                            },
                            cx,
                            move |window, cx| {
                                if let Some(handler) = &cb {
                                    handler(window, cx);
                                }
                            },
                        ))
                    }),
            )
            // Subagents list styled like Stitch Suggested cards
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .px_1()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(muted_fg)
                                    .child("Subagents"),
                            )
                            .child(Self::render_count_pill(self.subagents.len(), cx)),
                    )
                    .when(self.subagents.is_empty(), |col| {
                        col.child(
                            div()
                                .px_1()
                                .text_size(px(12.))
                                .text_color(muted_fg)
                                .child("No active subagents"),
                        )
                    })
                    .children(self.subagents.iter().map(|entry| {
                        let running = entry.is_running();
                        let dot_color = if running {
                            cx.theme().colors.info
                        } else {
                            cx.theme().colors.success
                        };
                        let initial = entry
                            .title()
                            .chars()
                            .next()
                            .map_or('A', |c| c.to_ascii_uppercase())
                            .to_string();
                        h_flex()
                            .px_1()
                            .py_1()
                            .gap_2p5()
                            .items_center()
                            .rounded(px(8.))
                            .hover(move |s| s.bg(hover_bg))
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .rounded(px(8.))
                                    .bg(muted)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(if running {
                                        Spinner::new()
                                            .icon(Icon::new(IconName::LoaderCircle))
                                            .color(dot_color)
                                            .into_any_element()
                                    } else {
                                        div().child(initial).into_any_element()
                                    }),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(entry.title().clone()),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(pulse_dot(
                                                format!("sub-dot-{}", entry.id()),
                                                dot_color,
                                                6.,
                                                running,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(muted_fg)
                                                    .child(if running {
                                                        "Running"
                                                    } else {
                                                        "Completed"
                                                    }),
                                            ),
                                    ),
                            )
                    })),
            )
            // Background Tasks styled like Stitch Suggested rows
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .px_1()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(muted_fg)
                                    .child("Background Tasks"),
                            )
                            .child(Self::render_count_pill(self.background_tasks.len(), cx)),
                    )
                    .when(self.background_tasks.is_empty(), |col| {
                        col.child(
                            div()
                                .px_1()
                                .text_size(px(12.))
                                .text_color(muted_fg)
                                .child("No background tasks yet"),
                        )
                    })
                    .children(visible_tasks.iter().map(|task| {
                        let running = matches!(task.status, ToolStatus::Running);
                        let icon = match task.status {
                            ToolStatus::Running => IconName::LoaderCircle,
                            ToolStatus::Error | ToolStatus::Denied | ToolStatus::Cancelled => {
                                IconName::CircleX
                            }
                            ToolStatus::Completed | ToolStatus::PendingApproval | _ => {
                                IconName::SquareTerminal
                            }
                        };
                        let icon_color = openagent_theme::tool_status_color(task.status, cx);
                        let label = task_label(task);
                        h_flex()
                            .px_1()
                            .py_1()
                            .gap_2p5()
                            .items_center()
                            .rounded(px(8.))
                            .hover(move |s| s.bg(hover_bg))
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .rounded(px(8.))
                                    .bg(muted)
                                    .child(if running {
                                        Spinner::new()
                                            .icon(Icon::new(icon))
                                            .color(icon_color)
                                            .into_any_element()
                                    } else {
                                        Icon::new(icon)
                                            .size(px(13.5))
                                            .text_color(icon_color)
                                            .into_any_element()
                                    }),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(muted_fg)
                                            .child(
                                                task.duration_ms
                                                    .map_or_else(
                                                        || task.name.clone(),
                                                        format_duration_ms,
                                                    ),
                                            ),
                                    ),
                            )
                    }))
                    .when(self.background_tasks.len() > 4, |col| {
                        col.child(
                            div()
                                .id("inspector-toggle-all-tasks")
                                .px_1()
                                .py_1()
                                .text_size(px(12.))
                                .text_color(muted_fg)
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| s.text_color(fg))
                                .child(if self.show_all_tasks {
                                    "Show less"
                                } else {
                                    "See all"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_all_tasks = !this.show_all_tasks;
                                    cx.notify();
                                })),
                        )
                    }),
            )
    }

    fn render_sub_view(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = self.active_view;
        let show_review_toggle = matches!(view, InspectorView::Changes | InspectorView::Review);
        let show_file_toggle = matches!(view, InspectorView::Files | InspectorView::Editor);
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let active_bg = cx.theme().list_active;
        let hover_bg = cx.theme().list_hover;

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .h(px(48.))
                    .px_3()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .id("inspector-back")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.))
                                    .rounded_full()
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(fg)
                                    .hover(move |s| s.bg(hover_bg))
                                    .child(Icon::new(IconName::ArrowLeft).size(px(15.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_view = InspectorView::Overview;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(view.title()),
                            ),
                    )
                    .when(show_review_toggle, |row| {
                        row.child(
                            h_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .id("inspector-toggle-diff")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(view == InspectorView::Changes, |el| {
                                            el.bg(active_bg).text_color(fg)
                                        })
                                        .when(view != InspectorView::Changes, |el| {
                                            el.text_color(muted_fg).hover(move |s| s.bg(hover_bg))
                                        })
                                        .child("Diff")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Changes, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("inspector-toggle-summary")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(view == InspectorView::Review, |el| {
                                            el.bg(active_bg).text_color(fg)
                                        })
                                        .when(view != InspectorView::Review, |el| {
                                            el.text_color(muted_fg).hover(move |s| s.bg(hover_bg))
                                        })
                                        .child("Summary")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Review, cx);
                                        })),
                                ),
                        )
                    })
                    .when(show_file_toggle, |row| {
                        row.child(
                            h_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .id("inspector-toggle-files")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(view == InspectorView::Files, |el| {
                                            el.bg(active_bg).text_color(fg)
                                        })
                                        .when(view != InspectorView::Files, |el| {
                                            el.text_color(muted_fg).hover(move |s| s.bg(hover_bg))
                                        })
                                        .child("Files")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Files, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("inspector-toggle-editor")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor(CursorStyle::PointingHand)
                                        .when(view == InspectorView::Editor, |el| {
                                            el.bg(active_bg).text_color(fg)
                                        })
                                        .when(view != InspectorView::Editor, |el| {
                                            el.text_color(muted_fg).hover(move |s| s.bg(hover_bg))
                                        })
                                        .child("Editor")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_view(InspectorView::Editor, cx);
                                        })),
                                ),
                        )
                    }),
            )
            .child(self.render_sub_view_body(view, cx))
    }

    fn render_sub_view_body(&self, view: InspectorView, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;

        match view {
            InspectorView::Files => {
                let on_open_folder = self.on_open_folder.clone();
                let root_label = self.workspace_path.as_ref().map_or_else(
                    || "No folder selected".to_owned(),
                    |p| p.display().to_string(),
                );
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        h_flex()
                            .px_3()
                            .py_2()
                            .gap_2()
                            .justify_between()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(11.))
                                    .text_color(muted_fg)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(root_label),
                            )
                            .child(
                                div()
                                    .id("inspector-files-refresh")
                                    .p_1()
                                    .rounded_full()
                                    .cursor(CursorStyle::PointingHand)
                                    .text_color(muted_fg)
                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                    .child(Icon::new(IconName::RefreshCw).size(px(13.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_files(cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("inspector-files-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .gap_0p5()
                            .when(self.workspace_files.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .p_4()
                                        .gap_3()
                                        .items_start()
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(muted_fg)
                                                .child("No files found in the selected folder."),
                                        )
                                        .child(
                                            div()
                                                .id("inspector-files-open-folder")
                                                .px_3()
                                                .py_1p5()
                                                .rounded_full()
                                                .border_1()
                                                .border_color(border)
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(fg)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(move |s| s.bg(hover_bg))
                                                .child("Open folder")
                                                .on_click(move |_, window, cx| {
                                                    if let Some(cb) = &on_open_folder {
                                                        cb(window, cx);
                                                    }
                                                }),
                                        ),
                                )
                            })
                            .children(self.workspace_files.iter().map(|entry| {
                                let path = entry.full_path.clone();
                                let label = entry.rel_path.clone();
                                let row_id = format!("ws-file-{}", entry.rel_path);
                                let (f_icon, f_tone) = file_icon_for(&entry.rel_path);
                                h_flex()
                                    .id(ElementId::from(row_id))
                                    .w_full()
                                    .px_2p5()
                                    .py_1p5()
                                    .gap_2()
                                    .items_center()
                                    .rounded(px(6.))
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(hover_bg))
                                    .child(
                                        Icon::new(f_icon)
                                            .size(px(13.))
                                            .text_color(f_tone.color(cx)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(12.))
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(entry.rel_path.clone()),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_file(path.clone(), label.clone(), window, cx);
                                    }))
                            })),
                    )
                    .into_any_element()
            }
            InspectorView::Editor => v_flex()
                .flex_1()
                .min_h_0()
                .child(
                    h_flex()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .justify_between()
                        .items_center()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(self.open_file_label.clone()),
                        )
                        .when(self.open_file_path.is_some(), |row| {
                            row.child(
                                div()
                                    .id("inspector-editor-save")
                                    .px_3()
                                    .py_1()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Save")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_active_file(cx);
                                    })),
                            )
                        }),
                )
                .when_some(self.editor_status.clone(), |col, status| {
                    col.child(
                        div()
                            .px_3()
                            .py_1()
                            .bg(muted)
                            .text_size(px(11.))
                            .text_color(muted_fg)
                            .child(status),
                    )
                })
                .child(
                    div().flex_1().min_h_0().p_2().child(
                        Textarea::new(&self.editor_state)
                            .appearance(false)
                            .h(px(600.)),
                    ),
                )
                .into_any_element(),
            InspectorView::Changes | InspectorView::Review => v_flex()
                .flex_1()
                .min_h_0()
                .child(
                    h_flex()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .justify_between()
                        .items_center()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    Icon::new(IconName::GitBranch)
                                        .size(px(13.))
                                        .text_color(muted_fg),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .child(if self.local_git.branch.is_empty() {
                                            "Not a git repo".to_owned()
                                        } else {
                                            self.local_git.branch.clone()
                                        }),
                                )
                                .when(!self.local_git.head.is_empty(), |r| {
                                    r.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(muted)
                                            .text_size(px(10.))
                                            .text_color(muted_fg)
                                            .child(self.local_git.head.clone()),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .id("inspector-diff-mode")
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(border)
                                        .text_size(px(10.5))
                                        .text_color(muted_fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        .child(if self.diff_mode == DiffMode::Split {
                                            "Split"
                                        } else {
                                            "Unified"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.diff_mode = if this.diff_mode == DiffMode::Split {
                                                DiffMode::Unified
                                            } else {
                                                DiffMode::Split
                                            };
                                            let next = this.diff_mode;
                                            this.diff_state.update(cx, |ds, cx| {
                                                ds.set_mode(next, cx);
                                            });
                                            cx.notify();
                                        })),
                                )
                                .when(!self.local_git.files.is_empty(), |r| {
                                    r.child(
                                        div()
                                            .id("inspector-git-stage-all")
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(muted)
                                            .text_size(px(10.5))
                                            .text_color(fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg))
                                            .child("Stage all")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let Some(root) = this.workspace_path.clone() else {
                                                    return;
                                                };
                                                let Some(handler) = this.on_git_stage_all.clone()
                                                else {
                                                    return;
                                                };
                                                let root_str = root.display().to_string();
                                                handler(&root_str, cx);
                                            })),
                                    )
                                })
                                .child(
                                    div()
                                        .id("inspector-git-refresh")
                                        .p_1()
                                        .rounded_full()
                                        .cursor(CursorStyle::PointingHand)
                                        .text_color(muted_fg)
                                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        .child(Icon::new(IconName::RefreshCw).size(px(13.)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_git(cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .when_some(self.git_action_status.clone(), |col, status| {
                    col.child(
                        div()
                            .px_3()
                            .py_1()
                            .bg(muted)
                            .text_size(px(11.))
                            .text_color(muted_fg)
                            .child(status),
                    )
                })
                .when(!self.local_git.files.is_empty(), |col| {
                    col.child(
                        h_flex()
                            .px_2p5()
                            .py_1p5()
                            .gap_1p5()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .child(Input::new(&self.commit_msg_input).appearance(false)),
                            )
                            .child(
                                div()
                                    .id("inspector-git-commit")
                                    .px_2p5()
                                    .py_1()
                                    .rounded(px(6.))
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Commit")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let msg = this
                                            .commit_msg_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if msg.is_empty() {
                                            this.git_action_status =
                                                Some("Enter a commit message first.".to_owned());
                                            cx.notify();
                                            return;
                                        }
                                        let Some(root) = this.workspace_path.clone() else {
                                            return;
                                        };
                                        let Some(handler) = this.on_git_commit.clone() else {
                                            return;
                                        };
                                        let root_str = root.display().to_string();
                                        handler(&root_str, &msg, window, cx);
                                    })),
                            ),
                    )
                })
                .child(
                    v_flex()
                        .id("inspector-git-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .gap_3()
                        .when_some(self.local_git.error.clone(), |col, err| {
                            col.child(div().text_size(px(12.)).text_color(muted_fg).child(err))
                        })
                        .when(
                            self.local_git.error.is_none() && self.local_git.files.is_empty(),
                            |col| {
                                col.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("Working tree clean — no uncommitted changes."),
                                )
                            },
                        )
                        .when(!self.local_git.files.is_empty(), |col| {
                            col.child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(muted_fg)
                                            .child(format!(
                                                "CHANGED FILES ({})",
                                                self.local_git.files.len()
                                            )),
                                    )
                                    .children(self.local_git.files.iter().map(|f| {
                                        let ws = self.workspace_path.clone();
                                        let rel = f.path.clone();
                                        h_flex()
                                            .id(ElementId::from(format!("git-file-{}", f.path)))
                                            .gap_2()
                                            .px_2()
                                            .py_1()
                                            .rounded(px(6.))
                                            .items_center()
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(move |s| s.bg(hover_bg))
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_full()
                                                    .bg(muted)
                                                    .text_size(px(10.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(fg)
                                                    .child(f.status.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(12.))
                                                    .text_color(fg)
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .child(f.path.clone()),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(root) = &ws {
                                                    let full = root.join(&rel);
                                                    this.open_file(full, rel.clone(), window, cx);
                                                }
                                            }))
                                    })),
                            )
                        })
                        .when(
                            view == InspectorView::Changes && !self.local_git.diff.is_empty(),
                            |col| {
                                col.child(
                                    div()
                                        .w_full()
                                        .h(px(360.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(border)
                                        .child(
                                            Diff::new(&self.diff_state)
                                                .line_number(true)
                                                .sticky_header(true)
                                                .change_background(true)
                                                .h_full()
                                                .w_full(),
                                        ),
                                )
                            },
                        )
                        .when(
                            view == InspectorView::Review && !self.local_git.commits.is_empty(),
                            |col| {
                                col.child(
                                    v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(muted_fg)
                                                .child("RECENT COMMITS"),
                                        )
                                        .children(self.local_git.commits.iter().map(|c| {
                                            v_flex()
                                                .px_2()
                                                .py_1p5()
                                                .gap_0p5()
                                                .rounded(px(6.))
                                                .bg(muted.opacity(0.55))
                                                .child(
                                                    h_flex()
                                                        .gap_1p5()
                                                        .justify_between()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(cx.theme().colors.info)
                                                                .child(c.hash.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(10.))
                                                                .text_color(muted_fg)
                                                                .child(c.date.clone()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(fg)
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .child(c.subject.clone()),
                                                )
                                        })),
                                )
                            },
                        ),
                )
                .into_any_element(),
            InspectorView::Terminal => {
                let cwd_label = self.terminal_cwd.display().to_string();
                let prompt_label = format_prompt(&self.terminal_cwd);
                let shell_name = if cfg!(target_os = "windows") {
                    "powershell"
                } else {
                    "sh"
                };
                let banner = if cfg!(target_os = "windows") {
                    "Windows PowerShell"
                } else {
                    "POSIX shell"
                };
                let mono = cx.theme().mono_font_family.clone();
                let term_input = self.terminal_input.clone();

                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        h_flex()
                            .px_3()
                            .py_1p5()
                            .gap_2()
                            .justify_between()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .bg(cx.theme().background)
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        Icon::new(IconName::SquareTerminal)
                                            .size(px(12.))
                                            .text_color(fg),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(shell_name),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(mono.clone())
                                            .text_size(px(10.))
                                            .text_color(muted_fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(cwd_label.clone()),
                                    ),
                            )
                            .when(!self.terminal_history.is_empty(), |row| {
                                row.child(
                                    div()
                                        .id("inspector-terminal-clear")
                                        .flex_shrink_0()
                                        .text_size(px(11.))
                                        .text_color(muted_fg)
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(move |s| s.text_color(fg))
                                        .child("Clear")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.terminal_history.clear();
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .id("inspector-terminal-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .bg(muted)
                            .px_3()
                            .py_2p5()
                            .gap_1p5()
                            .font_family(mono.clone())
                            .text_size(px(12.))
                            .cursor(CursorStyle::IBeam)
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                if !window.default_prevented() {
                                    let handle = term_input.read(cx).focus_handle(cx);
                                    window.focus(&handle, cx);
                                }
                            })
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .pb_1()
                                    .text_size(px(11.))
                                    .text_color(muted_fg)
                                    .child(banner)
                                    .child(format!("cwd: {cwd_label}")),
                            )
                            .children(self.terminal_history.iter().map(|entry| {
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .w_full()
                                            .text_color(fg)
                                            .child(format!("{} {}", entry.cwd, entry.command)),
                                    )
                                    .when(!entry.output.trim().is_empty(), |block| {
                                        block.child(v_flex().w_full().text_color(fg).children(
                                            entry.output.lines().map(|line| {
                                                div().w_full().child(if line.is_empty() {
                                                    " ".to_owned()
                                                } else {
                                                    line.to_owned()
                                                })
                                            }),
                                        ))
                                    })
                                    .when(
                                        matches!(entry.exit_code, Some(code) if code != 0),
                                        |block| {
                                            block.child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(muted_fg)
                                                    .child(format!(
                                                        "[exit {}]",
                                                        entry.exit_code.unwrap_or(-1)
                                                    )),
                                            )
                                        },
                                    )
                            }))
                            .when_some(self.terminal_active_cmd.clone(), |col, (p, cmd)| {
                                col.child(
                                    v_flex()
                                        .gap_0p5()
                                        .child(div().text_color(fg).child(format!("{p} {cmd}")))
                                        .child(
                                            h_flex()
                                                .gap_1p5()
                                                .items_center()
                                                .text_size(px(11.))
                                                .text_color(muted_fg)
                                                .child(
                                                    Icon::new(IconName::LoaderCircle).size(px(12.)),
                                                )
                                                .child("running..."),
                                        ),
                                )
                            })
                            .when(!self.terminal_running, |col| {
                                col.child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(muted_fg)
                                                .child(prompt_label),
                                        )
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                Input::new(&self.terminal_input)
                                                    .appearance(false)
                                                    .bordered(false)
                                                    .focus_bordered(false)
                                                    .font_family(mono)
                                                    .text_size(px(12.)),
                                            ),
                                        ),
                                )
                            }),
                    )
                    .into_any_element()
            }
            InspectorView::Worktrees => {
                let on_switch = self.on_switch_worktree.clone();
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted_fg)
                            .child("Create isolated git worktrees to run parallel coding sessions without branch conflicts."),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px_2p5()
                                    .py_1()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .child(Input::new(&self.worktree_branch_input).appearance(false)),
                            )
                            .child(
                                div()
                                    .id("inspector-worktree-add")
                                    .px_3()
                                    .py_1p5()
                                    .rounded(px(6.))
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Create")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let branch = this
                                            .worktree_branch_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if branch.is_empty() {
                                            return;
                                        }
                                        let Some(root) = this.workspace_path.clone() else {
                                            return;
                                        };
                                        let Some(handler) = this.on_git_add_worktree.clone() else {
                                            return;
                                        };
                                        let slug = branch.replace(['/', '\\', ' '], "-");
                                        let target = root
                                            .parent()
                                            .unwrap_or(&root)
                                            .join(format!("wt-{slug}"));
                                        let root_str = root.display().to_string();
                                        let target_str = target.display().to_string();
                                        handler(&root_str, &branch, &target_str, window, cx);
                                    })),
                            ),
                    )
                    .when_some(self.git_action_status.clone(), |col, msg| {
                        col.child(
                            div()
                                .px_2p5()
                                .py_1()
                                .rounded(px(6.))
                                .bg(muted)
                                .text_size(px(11.))
                                .text_color(muted_fg)
                                .child(msg),
                        )
                    })
                    .child(
                        v_flex()
                            .id("inspector-worktrees-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .gap_2()
                            .when(self.local_git.worktrees.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("No git worktrees detected for this folder."),
                                )
                            })
                            .children(self.local_git.worktrees.iter().map(|wt| {
                                let switch_path = wt.path.clone();
                                let cb = on_switch.clone();
                                v_flex()
                                    .p_2p5()
                                    .gap_1()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(if wt.is_current { fg } else { border })
                                    .bg(muted.opacity(0.45))
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .child(
                                                        Icon::new(IconName::GitBranch)
                                                            .size(px(13.))
                                                            .text_color(fg),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(fg)
                                                            .child(if wt.branch.is_empty() {
                                                                "HEAD".to_owned()
                                                            } else {
                                                                wt.branch.clone()
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(muted_fg)
                                                    .child(wt.head.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(muted_fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(wt.path.clone()),
                                    )
                                    .when(!wt.is_current, |inner| {
                                        inner.child(
                                            h_flex().justify_end().child(
                                                div()
                                                    .id(ElementId::from(format!(
                                                        "wt-switch-{}",
                                                        wt.path
                                                    )))
                                                    .px_2p5()
                                                    .py_0p5()
                                                    .rounded(px(6.))
                                                    .border_1()
                                                    .border_color(border)
                                                    .text_size(px(11.))
                                                    .text_color(fg)
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(move |s| s.bg(hover_bg))
                                                    .child("Open")
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(handler) = &cb {
                                                            handler(&switch_path, window, cx);
                                                        }
                                                    }),
                                            ),
                                        )
                                    })
                            })),
                    )
                    .into_any_element()
            }
            InspectorView::Checkpoints => {
                let on_create = self.on_create_checkpoint.clone();
                let on_restore = self.on_restore_checkpoint.clone();
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted_fg)
                            .child("Snapshot transcript messages, plan state, and git HEAD for instant rollback."),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px_2p5()
                                    .py_1()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(border)
                                    .child(Input::new(&self.checkpoint_label_input).appearance(false)),
                            )
                            .child(
                                div()
                                    .id("inspector-checkpoint-save")
                                    .px_3()
                                    .py_1p5()
                                    .rounded(px(6.))
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Save")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let label = this
                                            .checkpoint_label_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        let effective = if label.is_empty() {
                                            "Manual snapshot".to_owned()
                                        } else {
                                            label
                                        };
                                        this.checkpoint_label_input.update(cx, |i, cx| {
                                            i.set_value("", window, cx);
                                        });
                                        if let Some(cb) = on_create.clone() {
                                            window.defer(cx, move |window, cx| {
                                                cb(&effective, window, cx);
                                            });
                                        }
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("inspector-checkpoints-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .gap_2()
                            .when(self.checkpoints.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .child("No checkpoints saved in this session yet."),
                                )
                            })
                            .children(self.checkpoints.iter().map(|cp| {
                                let cp_id = cp.id.as_str().to_owned();
                                let cb = on_restore.clone();
                                v_flex()
                                    .p_2p5()
                                    .gap_1p5()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(muted.opacity(0.45))
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(cp.label.clone()),
                                            )
                                            .when_some(cp.git_head.clone(), |r, sha| {
                                                r.child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .text_color(cx.theme().colors.info)
                                                        .child(sha),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(muted_fg)
                                                    .child(format!(
                                                        "{} msg(s) · {} step(s)",
                                                        cp.messages.len(),
                                                        cp.plan.len()
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!(
                                                        "cp-restore-{cp_id}"
                                                    )))
                                                    .px_2()
                                                    .py_0p5()
                                                    .rounded(px(5.))
                                                    .border_1()
                                                    .border_color(border)
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(move |s| s.bg(hover_bg))
                                                    .child("Restore")
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(handler) = &cb {
                                                            handler(&cp_id, window, cx);
                                                        }
                                                    }),
                                            ),
                                    )
                            })),
                    )
                    .into_any_element()
            }
            InspectorView::Automations => {
                let on_run = self.on_run_automation.clone();
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted_fg)
                            .child("One-click workspace automations for verification, review, and repeated prompts."),
                    )
                    .child(
                        v_flex()
                            .id("inspector-automations-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .gap_2()
                            .children(self.automations.iter().map(|task| {
                                let tid = task.id.as_str().to_owned();
                                let cb = on_run.clone();
                                let kind_label = match task.kind {
                                    AutomationKind::Command => "CMD",
                                    AutomationKind::Prompt => "PROMPT",
                                    _ => "TASK",
                                };
                                v_flex()
                                    .p_2p5()
                                    .gap_1p5()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(muted.opacity(0.45))
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded(px(4.))
                                                            .bg(muted)
                                                            .text_size(px(9.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(muted_fg)
                                                            .child(kind_label),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(fg)
                                                            .child(task.name.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!(
                                                        "auto-run-{tid}"
                                                    )))
                                                    .px_2p5()
                                                    .py_0p5()
                                                    .rounded(px(5.))
                                                    .bg(primary)
                                                    .text_color(primary_fg)
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .cursor(CursorStyle::PointingHand)
                                                    .child("Run")
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(handler) = &cb {
                                                            handler(&tid, window, cx);
                                                        }
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(muted_fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(task.payload.clone()),
                                    )
                            })),
                    )
                    .into_any_element()
            }
            InspectorView::Preview => v_flex()
                .flex_1()
                .p_4()
                .gap_3()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(muted_fg)
                        .child("Enter a URL to open it in your default browser."),
                )
                .child(
                    div()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .border_1()
                        .border_color(border)
                        .child(Input::new(&self.browser_url_input).appearance(false)),
                )
                .child(
                    h_flex().gap_2().child(
                        h_flex()
                            .id("inspector-browser-open")
                            .px_4()
                            .py_1p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_full()
                            .bg(primary)
                            .text_color(primary_fg)
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .child(Icon::new(IconName::ExternalLink).size(px(13.)))
                            .child("Open in browser")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let raw = this.preview_url.to_string();
                                if !raw.trim().is_empty() {
                                    let url = normalize_url(&raw);
                                    this.preview_url = url.clone().into();
                                    cx.open_url(&url);
                                    this.browser_status =
                                        Some(format!("Opened {url} in your default browser."));
                                    cx.notify();
                                }
                            })),
                    ),
                )
                .when_some(self.browser_status.clone(), |col, msg| {
                    col.child(div().text_size(px(12.)).text_color(muted_fg).child(msg))
                })
                .into_any_element(),
            InspectorView::SideQuestion | _ => {
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_3()
                    .child(div().text_size(px(13.)).text_color(muted_fg).child(
                        "Ask a quick side question without losing your place in the workspace.",
                    ))
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .child(Input::new(&self.side_question_input).appearance(false)),
                    )
                    .child(
                        h_flex().justify_end().child(
                            h_flex()
                                .id("inspector-send-side-question")
                                .px_4()
                                .py_1p5()
                                .gap_1p5()
                                .items_center()
                                .rounded_full()
                                .bg(if self.side_question_draft.trim().is_empty() {
                                    border
                                } else {
                                    primary
                                })
                                .text_color(primary_fg)
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .cursor(CursorStyle::PointingHand)
                                .child(Icon::new(IconName::ArrowUp).size(px(14.)))
                                .child("Ask")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_side_question(window, cx);
                                })),
                        ),
                    )
                    .when(!self.side_questions.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .id("inspector-side-history")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .gap_2()
                                .children(self.side_questions.iter().rev().map(|q| {
                                    div()
                                        .p_2p5()
                                        .rounded(px(8.))
                                        .bg(muted)
                                        .text_size(px(12.))
                                        .text_color(fg)
                                        .child(q.clone())
                                })),
                        )
                    })
                    .into_any_element()
            }
        }
    }
}

impl Render for InspectorViewPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w(px(320.))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .rounded(px(16.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .shadow(card_shadow())
            .overflow_hidden()
            .child(motion_slide_x(
                format!("inspector-content-{:?}", self.active_view),
                10.0,
                0,
                if self.active_view == InspectorView::Overview {
                    self.render_overview(cx).into_any_element()
                } else {
                    self.render_sub_view(cx).into_any_element()
                },
            ))
    }
}

fn looks_like_url(raw: &str) -> bool {
    if raw.is_empty() || raw.chars().any(char::is_whitespace) {
        return false;
    }
    raw.starts_with("http://")
        || raw.starts_with("https://")
        || raw.starts_with("localhost")
        || raw.starts_with("127.0.0.1")
        || (raw.contains('.') && !raw.ends_with('.'))
}

fn normalize_url(raw: &str) -> String {
    let s = raw.trim();
    if s.starts_with("http://") || s.starts_with("https://") {
        s.to_owned()
    } else {
        format!("http://{s}")
    }
}

/// Sentinel line emitted by the runtime terminal wrapper; must match the
/// `openagent-runtime` `shell_exec` sentinel so `cd` can be tracked.
const CWD_SENTINEL: &str = "__OPENAGENT_CWD__";

fn format_prompt(cwd: &Path) -> String {
    let label = cwd
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map_or_else(|| cwd.display().to_string(), str::to_owned);
    if cfg!(target_os = "windows") {
        format!("PS {label}>")
    } else {
        format!("{label} $")
    }
}

fn split_cwd_sentinel(stdout: &str) -> (String, Option<PathBuf>) {
    let mut lines: Vec<&str> = Vec::new();
    let mut next_cwd = None;
    for line in stdout.lines() {
        if let Some(path_str) = line.strip_prefix(CWD_SENTINEL) {
            let trimmed = path_str.trim();
            if !trimmed.is_empty() {
                next_cwd = Some(PathBuf::from(trimmed));
            }
        } else {
            lines.push(line);
        }
    }
    (lines.join("\n").trim_end().to_owned(), next_cwd)
}

fn task_label(task: &ToolCallRecord) -> String {
    for key in ["command", "path", "query", "pattern"] {
        if let Some(val) = task.args.get(key).and_then(|value| value.as_str()) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return if trimmed.len() > 40 {
                    format!("{}…", &trimmed[..40])
                } else {
                    trimmed.to_owned()
                };
            }
        }
    }
    task.name.replace('_', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_local_and_https_urls() {
        assert!(looks_like_url("http://localhost:4173"));
        assert!(looks_like_url("localhost:5173"));
        assert!(looks_like_url("127.0.0.1:8080/v1"));
        assert!(!looks_like_url("search files"));
        assert!(!looks_like_url(""));
    }

    #[test]
    fn splits_cwd_sentinel_from_stdout() {
        let raw = "hello\nworld\n__OPENAGENT_CWD__D:\\craft\\claude-code-desktop\n";
        let (clean, next) = split_cwd_sentinel(raw);
        assert_eq!(clean, "hello\nworld");
        assert_eq!(next, Some(PathBuf::from("D:\\craft\\claude-code-desktop")));
    }
}
