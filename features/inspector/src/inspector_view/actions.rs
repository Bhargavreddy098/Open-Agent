use super::InspectorViewPanel;
use super::helpers::format_prompt;
use super::state::{LocalGitState, MAX_FILES};
use gpui_kit::{App, Context, Window};
use openagent_protocol::InspectorView;
use std::path::{Path, PathBuf};
use std::rc::Rc;

impl InspectorViewPanel {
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

    pub(super) fn refresh_files(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.workspace_path.clone() else {
            self.workspace_files.clear();
            return;
        };
        let Some(handler) = self.on_list_files.clone() else {
            return;
        };
        handler(&root, MAX_FILES, cx);
    }

    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn open_file(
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

    pub(super) fn save_active_file(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn run_terminal_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn submit_side_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
}
