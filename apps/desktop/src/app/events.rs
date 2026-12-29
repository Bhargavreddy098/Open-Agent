//! Streaming bridge batch application, off-thread reconciliation, cancellation, and permissions.

use super::OpenAgentShell;
use super::run_state::{PermissionUiUpdate, SessionViewState};
use gpui_kit::Context;
use openagent_protocol::{PermissionDecision, SessionId};
use openagent_runtime::{DrainedBridgeBatch, read_git_status_full};

impl OpenAgentShell {
    pub(super) fn apply_bridge_batch(
        &mut self,
        session_id: &SessionId,
        run_id: &str,
        batch: DrainedBridgeBatch,
        cx: &mut Context<Self>,
    ) -> bool {
        let active_model = self.active_session_model();
        let active_model_opt = (!active_model.is_empty()).then_some(active_model.as_str());
        let effects = self.run_coord.apply_bridge_batch(
            session_id,
            run_id,
            batch,
            &mut self.store,
            SessionViewState {
                session_id: &mut self.active_session_id,
                messages: &mut self.active_messages,
                plan: &mut self.active_plan,
                subagents: &mut self.active_subagents,
                model: active_model_opt,
            },
        );

        match effects.permission_update {
            PermissionUiUpdate::NoChange => {}
            PermissionUiUpdate::Clear => {
                self.chat.update(cx, |chat, cx| {
                    chat.set_pending_permission(None, cx);
                });
            }
            PermissionUiUpdate::Set(req) => {
                self.chat.update(cx, |chat, cx| {
                    chat.set_pending_permission(Some(*req), cx);
                });
            }
        }
        if effects.workspace_mutated {
            self.refresh_workspace_git_async(cx);
        }
        if let Some((sid, _msg_id)) = effects.reconcile_truncated {
            self.reconcile_truncated_preview_async(&sid, cx);
        }
        if let Some((msg, is_error)) = effects.notice {
            if is_error {
                self.report_store_error(msg, cx);
            } else {
                self.report_notice(msg, cx);
            }
        }
        if effects.persist_active_messages {
            self.persist_messages(session_id, self.active_messages.clone(), cx);
        } else if effects.save_store {
            self.save_store(cx);
        }
        if effects.done {
            self.schedule_write_lease_refresh(cx);
            self.schedule_transcript_refresh(session_id, cx);
        }
        if effects.sync_views {
            self.sync_views(cx);
        }
        effects.done
    }

    fn refresh_workspace_git_async(&self, cx: &mut Context<Self>) {
        let Some(ws_path) = self.active_workspace_dir() else {
            return;
        };
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let path_bg = ws_path.clone();
            let git_status = cx
                .background_executor()
                .spawn(async move { read_git_status_full(&path_bg) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.active_workspace_dir().as_ref() != Some(&ws_path) {
                    return;
                }
                if git_status.is_repo && !git_status.branch.is_empty() {
                    this.active_branch = Some(git_status.branch);
                }
                this.changed_files = git_status.files.len();
                this.inspector.update(cx, |panel, cx| {
                    panel.set_workspace_path(Some(ws_path), cx);
                });
                this.sync_views(cx);
            });
        })
        .detach();
    }

    fn reconcile_truncated_preview_async(&self, sid: &SessionId, cx: &mut Context<Self>) {
        let Ok(dir) = self.store.freehand_session_dir(sid.as_str()) else {
            return;
        };
        let transcript_path = dir.join("transcript.json");
        let sid_owned = sid.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let raw = cx
                .background_executor()
                .spawn(async move { std::fs::read_to_string(&transcript_path).ok() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let bytes = raw.as_ref().map_or(0, String::len);
                if this.active_session_id.as_ref() == Some(&sid_owned) {
                    this.cached_transcript_raw = Some((sid_owned.clone(), raw));
                    if bytes > 0 {
                        this.report_notice(
                            "Large display preview was truncated; authoritative transcript saved on disk."
                                .to_owned(),
                            cx,
                        );
                    }
                    this.sync_views(cx);
                }
            });
        })
        .detach();
    }

    /// Advances the live policy generation and cancels any active run at its
    /// next boundary.
    ///
    /// Called whenever workspace trust or a policy-affecting setting changes.
    /// An active run is cancelled via its cancel handle and any pending approval denied so
    /// work bound to the superseded policy cannot continue.
    pub(crate) fn bump_policy_generation(&mut self, cx: &mut Context<Self>) {
        let cancelled = self.run_coord.bump_policy_generation(
            &mut self.store,
            self.active_session_id.as_ref(),
            &mut self.active_messages,
        );
        if cancelled {
            self.chat.update(cx, |chat, cx| {
                chat.set_pending_permission(None, cx);
            });
            if let Some(sid) = self.active_session_id.clone() {
                self.persist_messages(&sid, self.active_messages.clone(), cx);
            } else {
                self.save_store(cx);
            }
            self.report_notice(
                "Workspace policy changed (trust or permissions); the active run was cancelled."
                    .to_owned(),
                cx,
            );
        }
        self.sync_views(cx);
    }

    pub(super) fn stop_streaming(&mut self, cx: &mut Context<Self>) {
        self.run_coord.stop_streaming(
            &mut self.store,
            self.active_session_id.as_ref(),
            &mut self.active_messages,
        );
        self.chat.update(cx, |chat, cx| {
            chat.set_pending_permission(None, cx);
        });
        if let Some(sid) = self.active_session_id.clone() {
            self.persist_messages(&sid, self.active_messages.clone(), cx);
        }
        self.sync_views(cx);
    }

    pub(super) fn resolve_permission(
        &mut self,
        decision: PermissionDecision,
        cx: &mut Context<Self>,
    ) {
        self.run_coord.resolve_permission(decision);
        self.chat.update(cx, |chat, cx| {
            chat.set_pending_permission(None, cx);
        });
        cx.notify();
    }
}
