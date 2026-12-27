//! Workspace folder picking, inspector git/file actions, and terminal runs.

use super::catalog::TerminalLeaseGuard;
use super::startup::{format_lease_owner, now_unix_secs};
use super::{ActiveScreen, OpenAgentShell};
use gpui_kit::{Context, PathPromptOptions, Window};
use openagent_protocol::{SettingsSection, Workspace, WorkspaceId};
use openagent_runtime::db::{LeaseOwner, LeaseRequest, SqliteError};
use openagent_runtime::shell_exec::{list_workspace_files, run_terminal_command};
use openagent_runtime::{
    add_worktree, commit_changes, new_id, now_ms, read_git_inspector_snapshot,
    read_git_status_full, stage_all,
};
use std::path::PathBuf;

impl OpenAgentShell {
    pub(super) fn apply_workspace_change(
        &mut self,
        ws_id: WorkspaceId,
        ws_name: String,
        ws_path: PathBuf,
        fallback_branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let git_status = read_git_status_full(&ws_path);
        self.active_workspace_id = Some(ws_id);
        self.active_workspace_name = ws_name;
        self.active_branch = if git_status.is_repo && !git_status.branch.is_empty() {
            Some(git_status.branch)
        } else {
            fallback_branch
        };
        self.changed_files = git_status.files.len();
        let project_mem = std::fs::read_to_string(ws_path.join("AGENTS.md")).unwrap_or_default();
        self.settings_view.update(cx, |v, cx| {
            v.set_workspace_memory(&project_mem, cx);
        });
        self.inspector.update(cx, |panel, cx| {
            panel.set_workspace_path(Some(ws_path), cx);
        });
        self.bump_policy_generation(cx);
        self.rescan_skills(cx);
    }

    pub(super) fn select_workspace(&mut self, wid: &WorkspaceId, cx: &mut Context<Self>) {
        if let Some(ws) = self
            .store
            .data()
            .workspaces
            .iter()
            .find(|w| &w.id == wid)
            .cloned()
        {
            self.apply_workspace_change(
                ws.id,
                ws.name,
                PathBuf::from(ws.path),
                ws.default_branch,
                cx,
            );
        }
    }

    pub(super) fn pick_attachments(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach files".into()),
        });
        let chat = self.chat.clone();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let () = chat.update(cx, |view, cx| {
                view.add_attached_files(paths, cx);
            });
        })
        .detach();
    }

    pub(super) fn pick_workspace_folder(cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select project folder".into()),
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let path_str = path.display().to_string();
            let _ = weak.update(cx, |this, cx| {
                let ws_id = this
                    .store
                    .data()
                    .workspaces
                    .iter()
                    .find(|w| w.path == path_str)
                    .map_or_else(|| WorkspaceId::new(new_id("ws")), |w| w.id.clone());
                let exists = this.store.data().workspaces.iter().any(|w| w.id == ws_id);
                if !exists {
                    this.store.data_mut().workspaces.insert(
                        0,
                        Workspace {
                            id: ws_id.clone(),
                            name: name.clone(),
                            path: path_str,
                            default_branch: None,
                            last_opened_at: now_ms(),
                        },
                    );
                    this.save_store(cx);
                }
                this.apply_workspace_change(ws_id, name, path, None, cx);
            });
        })
        .detach();
    }

    pub(super) fn open_settings(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.screen = ActiveScreen::Settings;
        self.settings_view.update(cx, |view, cx| {
            view.set_section(section, cx);
        });
        cx.notify();
    }

    pub(super) fn open_workspace_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let path_str = path.display().to_string();
        let ws_id = self
            .store
            .data()
            .workspaces
            .iter()
            .find(|w| w.path == path_str)
            .map_or_else(|| WorkspaceId::new(new_id("ws")), |w| w.id.clone());
        let exists = self.store.data().workspaces.iter().any(|w| w.id == ws_id);
        if !exists {
            self.store.data_mut().workspaces.insert(
                0,
                Workspace {
                    id: ws_id.clone(),
                    name: name.clone(),
                    path: path_str,
                    default_branch: None,
                    last_opened_at: now_ms(),
                },
            );
            self.save_store(cx);
        }
        self.apply_workspace_change(ws_id, name, path, None, cx);
    }

    pub(super) fn refresh_inspector_git(root: PathBuf, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let snapshot = cx
                .background_executor()
                .spawn(async move { read_git_inspector_snapshot(&root) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_git_snapshot(snapshot, cx);
                });
                this.sync_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn stage_all_inspector_git(root: PathBuf, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let refresh_root = root.clone();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { stage_all(&root) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_git_stage_all_result(result, cx);
                });
                Self::refresh_inspector_git(refresh_root, cx);
                this.sync_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn commit_inspector_git(
        root: PathBuf,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refresh_root = root.clone();
        cx.spawn_in(window, async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { commit_changes(&root, &message) })
                .await;
            let _ = weak.update_in(cx, |this, window, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_git_commit_result(result, window, cx);
                });
                Self::refresh_inspector_git(refresh_root, cx);
                this.sync_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn add_inspector_worktree(
        root: PathBuf,
        branch: String,
        target: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let refresh_root = root.clone();
        cx.spawn_in(window, async move |weak, cx| {
            let target_path = PathBuf::from(&target);
            let result = cx
                .background_executor()
                .spawn(async move { add_worktree(&root, &branch, &target_path) })
                .await;
            let _ = weak.update_in(cx, |this, window, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_git_worktree_result(&target, result, window, cx);
                });
                Self::refresh_inspector_git(refresh_root, cx);
                this.sync_views(cx);
            });
        })
        .detach();
    }

    pub(super) fn refresh_inspector_files(root: PathBuf, limit: usize, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { list_workspace_files(&root, limit) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.set_workspace_files(files, cx);
                });
            });
        })
        .detach();
    }

    pub(super) fn run_inspector_terminal(
        &mut self,
        command: String,
        cwd: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let lease_guard = if let Some(store) = self.sqlite_store.clone() {
            let workspace_id = self.terminal_lease_workspace_id(&cwd);
            let owner_session_id = self
                .active_session_id
                .as_ref()
                .map_or_else(|| "terminal".to_owned(), |id| id.as_str().to_owned());
            let owner = LeaseOwner {
                session_id: owner_session_id,
                run_id: Some(new_id("term")),
                process_id: std::process::id(),
                boot_id: self.boot_id.clone(),
            };
            let request = LeaseRequest {
                lease_id: new_id("lease"),
                workspace_id,
                owner: owner.clone(),
            };
            let acquire_result = store.lock().map_or_else(
                |_| Err("SQLite lease store lock is poisoned.".to_owned()),
                |mut db| {
                    db.acquire_lease(&request, now_unix_secs())
                        .map_err(|err| match err {
                            SqliteError::LeaseConflict {
                                owner_session_id,
                                owner_run_id,
                                ..
                            } => {
                                let holder =
                                    format_lease_owner(&owner_session_id, owner_run_id.as_deref());
                                format!(
                                    "Workspace write lease is held by {holder}. Cancel the active \
                                     run or wait for it to finish before writing from the \
                                     terminal."
                                )
                            }
                            other => format!("Could not acquire workspace write lease: {other}"),
                        })
                },
            );
            match acquire_result {
                Ok(lease) => Some(TerminalLeaseGuard {
                    store,
                    lease_id: lease.lease_id,
                    owner,
                }),
                Err(msg) => {
                    self.inspector.update(cx, |panel, cx| {
                        panel.push_terminal_result("", &msg, Some(1), cx);
                    });
                    self.report_notice(msg, cx);
                    return;
                }
            }
        } else {
            None
        };
        if lease_guard.is_some() {
            self.sync_views(cx);
        }
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let output = run_terminal_command(&command, &cwd);
                    drop(lease_guard);
                    output
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.inspector.update(cx, |panel, cx| {
                    panel.push_terminal_result(
                        &result.stdout,
                        &result.stderr,
                        result.exit_code,
                        cx,
                    );
                });
                this.sync_views(cx);
            });
        })
        .detach();
    }
}
