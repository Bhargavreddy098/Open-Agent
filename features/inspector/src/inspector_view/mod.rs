//! Right-side inspector panel matching Electron's `RightInspector.tsx` with
//! working local views for Review/Git Diff, Files/Editor, Terminal, Browser, and Side Questions.
//! All filesystem and shell work is delegated to host callback ports wired by the
//! desktop shell into `openagent-runtime`; this crate performs no direct I/O.

mod actions;
mod activity;
mod automations;
mod changes;
mod checkpoints;
mod files;
mod helpers;
mod init;
mod overview;
mod preview;
mod state;
mod subview;
mod terminal;
#[cfg(test)]
mod tests;
mod widgets;
mod worktrees;

pub use state::SubagentEntry;

use gpui_kit::component::diff::{DiffMode, DiffState};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    Context, Entity, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, px,
};
use openagent_protocol::{
    AutomationTask, GitStatusInfo, InspectorView, SessionCheckpoint, ToolCallRecord,
};
use openagent_theme::{card_shadow, motion_slide_x};
use state::{
    Callback, FileListCallback, FileReadCallback, FileWriteCallback, GitCommitCallback,
    GitRefreshCallback, GitStageAllCallback, GitWorktreeAddCallback, LocalGitState, TerminalEntry,
    TerminalRunCallback, TextCallback, WorkspaceFileEntry,
};
use std::path::PathBuf;

/// Stateful right-side inspector panel owning the overview hub and live sub-views.
pub struct InspectorViewPanel {
    pub(super) search_input: Entity<InputState>,
    pub(super) side_question_input: Entity<InputState>,
    pub(super) terminal_input: Entity<InputState>,
    pub(super) browser_url_input: Entity<InputState>,
    pub(super) commit_msg_input: Entity<InputState>,
    pub(super) worktree_branch_input: Entity<InputState>,
    pub(super) checkpoint_label_input: Entity<InputState>,
    pub(super) editor_state: Entity<TextareaState>,
    pub(super) diff_state: Entity<DiffState>,
    pub(super) diff_mode: DiffMode,
    pub(super) git_action_status: Option<String>,
    pub(super) query: String,
    pub(super) side_question_draft: String,
    pub(super) terminal_draft: String,
    pub(super) active_view: InspectorView,
    pub(super) show_all_tasks: bool,
    pub(super) menu_open: bool,
    pub(super) preview_url: SharedString,
    pub(super) browser_status: Option<String>,
    pub(super) workspace_path: Option<PathBuf>,
    workspace_files: Vec<WorkspaceFileEntry>,
    pub(super) open_file_path: Option<PathBuf>,
    pub(super) open_file_label: SharedString,
    pub(super) editor_status: Option<String>,
    local_git: LocalGitState,
    pub(super) terminal_cwd: PathBuf,
    terminal_history: Vec<TerminalEntry>,
    pub(super) terminal_active_cmd: Option<(String, String)>,
    pub(super) terminal_running: bool,
    /// Indices of terminal history entries whose output is expanded (collapsible output).
    pub(super) terminal_expanded: std::collections::HashSet<usize>,
    pub(super) side_questions: Vec<String>,
    pub(super) git_status: Option<GitStatusInfo>,
    pub(super) subagents: Vec<SubagentEntry>,
    pub(super) background_tasks: Vec<ToolCallRecord>,
    pub(super) checkpoints: Vec<SessionCheckpoint>,
    pub(super) automations: Vec<AutomationTask>,
    pub(super) plugins_count: usize,
    pub(super) on_open_plugins: Option<Callback>,
    pub(super) on_side_question: Option<TextCallback>,
    pub(super) on_new_session: Option<Callback>,
    pub(super) on_hide_panel: Option<Callback>,
    pub(super) on_open_folder: Option<Callback>,
    pub(super) on_create_checkpoint: Option<TextCallback>,
    pub(super) on_restore_checkpoint: Option<TextCallback>,
    pub(super) on_run_automation: Option<TextCallback>,
    pub(super) on_switch_worktree: Option<TextCallback>,
    pub(super) on_git_refresh: Option<GitRefreshCallback>,
    pub(super) on_git_stage_all: Option<GitStageAllCallback>,
    pub(super) on_git_commit: Option<GitCommitCallback>,
    pub(super) on_git_add_worktree: Option<GitWorktreeAddCallback>,
    pub(super) on_read_file: Option<FileReadCallback>,
    pub(super) on_write_file: Option<FileWriteCallback>,
    pub(super) on_list_files: Option<FileListCallback>,
    pub(super) on_terminal_run: Option<TerminalRunCallback>,
    pub(super) _subscriptions: Vec<Subscription>,
}

impl Render for InspectorViewPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w(px(320.))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .rounded(px(12.))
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
