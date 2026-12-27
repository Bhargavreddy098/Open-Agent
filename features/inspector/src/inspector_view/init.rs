use super::InspectorViewPanel;
use super::helpers::{looks_like_url, normalize_url, split_cwd_sentinel};
use super::state::{LocalGitFile, LocalGitState, SubagentEntry, TerminalEntry, WorkspaceFileEntry};
use gpui_kit::component::diff::{DiffFile, DiffMode, DiffState};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{AppContext as _, Context, SharedString, Window};
use openagent_protocol::{
    AutomationTask, GitInspectorSnapshot, GitStatusInfo, InspectorView, SessionCheckpoint,
    ToolCallRecord,
};
use std::path::PathBuf;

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
            terminal_expanded: std::collections::HashSet::default(),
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
}
