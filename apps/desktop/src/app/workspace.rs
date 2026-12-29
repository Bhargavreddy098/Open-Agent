//! Workspace folder picking, inspector git/file actions, and terminal runs.

use super::catalog::TerminalLeaseGuard;
use super::startup::{format_lease_owner, now_unix_secs};
use super::{ActiveScreen, OpenAgentShell};
use gpui_kit::{Context, PathPromptOptions, Window};
use openagent_protocol::{SettingsSection, Workspace, WorkspaceId};
use openagent_runtime::db::{LeaseOwner, LeaseRequest, SqliteError};
use openagent_runtime::shell_exec::{list_workspace_files, run_terminal_command_with_trust};
use openagent_runtime::{
    add_worktree, commit_changes, new_id, now_ms, read_git_inspector_snapshot,
    read_git_status_full, stage_all,
};
use std::path::PathBuf;

pub(super) struct WorkspaceFields {
    pub(super) active_workspace_id: Option<WorkspaceId>,
    pub(super) active_workspace_name: String,
    pub(super) active_branch: Option<String>,
    pub(super) changed_files: usize,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_workspace_transition<S>(
    state: &mut S,
    ws_id: WorkspaceId,
    ws_name: String,
    git_is_repo: bool,
    git_branch: String,
    git_changed_files: usize,
    fallback_branch: Option<String>,
    update_fields: impl FnOnce(&mut S, WorkspaceFields),
    bump_policy_generation: impl FnOnce(&mut S),
) {
    let active_branch = if git_is_repo && !git_branch.is_empty() {
        Some(git_branch)
    } else {
        fallback_branch
    };
    update_fields(
        state,
        WorkspaceFields {
            active_workspace_id: Some(ws_id),
            active_workspace_name: ws_name,
            active_branch,
            changed_files: git_changed_files,
        },
    );
    bump_policy_generation(state);
}

impl OpenAgentShell {
    pub(super) fn apply_workspace_change(
        &mut self,
        ws_id: WorkspaceId,
        ws_name: String,
        ws_path: PathBuf,
        fallback_branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let ws_path_for_panel = ws_path.clone();
        let ws_path_for_bg = ws_path;
        let mut ctx = (self, &mut *cx);
        apply_workspace_transition(
            &mut ctx,
            ws_id,
            ws_name,
            false,
            String::new(),
            0,
            fallback_branch.clone(),
            |(this, _cx), fields| {
                this.active_workspace_id = fields.active_workspace_id;
                this.active_workspace_name = fields.active_workspace_name;
                this.active_branch = fields.active_branch;
                this.changed_files = fields.changed_files;
                this.cached_workspace_instructions = None;
            },
            |(this, cx)| {
                this.bump_policy_generation(cx);
                this.refresh_discovered_skills();
                this.inspector.update(*cx, |panel, cx| {
                    panel.set_workspace_path(Some(ws_path_for_panel), cx);
                });
            },
        );
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let ws_bg = ws_path_for_bg.clone();
            let (git_status, project_mem) = cx
                .background_executor()
                .spawn(async move {
                    let git = read_git_status_full(&ws_bg);
                    let mem = std::fs::read_to_string(ws_bg.join("AGENTS.md")).unwrap_or_default();
                    (git, mem)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.active_workspace_dir().as_ref() != Some(&ws_path_for_bg) {
                    return;
                }
                if git_status.is_repo && !git_status.branch.is_empty() {
                    this.active_branch = Some(git_status.branch);
                } else if this.active_branch.is_none() {
                    this.active_branch = fallback_branch;
                }
                this.changed_files = git_status.files.len();
                this.settings_view.update(cx, |v, cx| {
                    v.set_workspace_memory(&project_mem, cx);
                });
                this.sync_views(cx);
            });
        })
        .detach();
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
        if let Some(reason) = self.sqlite_mutating_blocked.clone() {
            self.inspector.update(cx, |panel, cx| {
                panel.push_terminal_result("", &reason, Some(1), cx);
            });
            self.report_store_error(reason, cx);
            return;
        }
        let lease_request = self.sqlite_store.clone().map(|store| {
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
            (store, request, owner, now_unix_secs())
        });
        let trust = openagent_runtime::trust::lookup(self.store.data(), &cwd)
            .ok()
            .flatten()
            .cloned()
            .unwrap_or_default();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let lease_guard = if let Some((store, req, owner, now_ts)) = lease_request {
                        let lease = store
                            .exec(move |db| db.acquire_lease(&req, now_ts))
                            .map_err(|err| match err {
                                SqliteError::LeaseConflict {
                                    owner_session_id,
                                    owner_run_id,
                                    ..
                                } => {
                                    let holder = format_lease_owner(
                                        &owner_session_id,
                                        owner_run_id.as_deref(),
                                    );
                                    format!(
                                        "Workspace write lease is held by {holder}. Cancel the \
                                         active run or wait for it to finish before writing from \
                                         the terminal."
                                    )
                                }
                                other => {
                                    format!("Could not acquire workspace write lease: {other}")
                                }
                            })?;
                        Some(TerminalLeaseGuard {
                            store,
                            lease_id: lease.lease_id,
                            owner,
                        })
                    } else {
                        None
                    };
                    let output = run_terminal_command_with_trust(&command, &cwd, &trust);
                    drop(lease_guard);
                    Ok::<_, String>(output)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                match result {
                    Ok(output) => {
                        this.inspector.update(cx, |panel, cx| {
                            panel.push_terminal_result(
                                &output.stdout,
                                &output.stderr,
                                output.exit_code,
                                cx,
                            );
                        });
                    }
                    Err(msg) => {
                        this.inspector.update(cx, |panel, cx| {
                            panel.push_terminal_result("", &msg, Some(1), cx);
                        });
                        this.report_notice(msg, cx);
                    }
                }
                this.schedule_write_lease_refresh(cx);
                this.sync_views(cx);
            });
        })
        .detach();
    }
}
