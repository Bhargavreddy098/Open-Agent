//! Scheduled and on-demand workspace automation runners.

use super::catalog::TerminalLeaseGuard;
use super::startup::{format_automation_outcome, format_lease_owner, now_unix_secs};
use super::{AUTOMATION_OUTPUT_CAP_BYTES, AUTOMATION_TIMEOUT_SECS, ActiveScreen, OpenAgentShell};
use gpui_kit::Context;
use openagent_protocol::policy::{CapabilitySet, NetworkPolicy, WorkspaceRoot};
use openagent_protocol::{
    AutomationKind, AutomationTask, ChatMessage, MessageId, MessageRole, PermissionMode,
};
use openagent_runtime::db::{LeaseOwner, LeaseRequest, SqliteError};
use openagent_runtime::policy::{
    PolicyRequest, UserPolicySettings, baseline_host_env_allowlist, resolve_policy,
};
use openagent_runtime::process_service::{ProcessRequest, ProcessService};
use openagent_runtime::{new_id, now_ms};
use std::collections::BTreeMap;
use std::sync::mpsc::Sender;
use std::time::Duration;

pub(super) struct WorkerDoneGuard(pub(super) Sender<()>);

impl Drop for WorkerDoneGuard {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// Runs `work` while holding `lease_guard`, guaranteeing LIFO drop order so
/// `lease_guard` always drops strictly BEFORE `done_tx.send(())` fires —
/// even on early return or unwind (`IMP-32b`).
#[cfg(test)]
pub(super) fn run_with_lease_then_signal<L, T>(
    done_tx: Sender<()>,
    lease_guard: L,
    work: impl FnOnce() -> T,
) -> T {
    let _done_guard = WorkerDoneGuard(done_tx);
    let _lease_guard = lease_guard;
    work()
}

impl OpenAgentShell {
    pub(super) fn run_automation(&mut self, auto_id: &str, cx: &mut Context<Self>) {
        let Some(task) = self
            .store
            .data()
            .automations
            .iter()
            .find(|a| a.id.as_str() == auto_id)
            .cloned()
        else {
            return;
        };
        self.screen = ActiveScreen::Workspace;
        match task.kind {
            AutomationKind::Command => self.run_command_automation(&task, cx),
            AutomationKind::Prompt => self.send_prompt(task.payload, cx),
            _ => self.report_notice(
                format!("Unsupported automation kind for `{}`.", task.name),
                cx,
            ),
        }
    }

    pub(super) fn run_command_automation(&mut self, task: &AutomationTask, cx: &mut Context<Self>) {
        if let Err(msg) = self.run_coord.check_session_action_allowed() {
            self.report_notice(msg, cx);
            return;
        }
        if let Some(reason) = self.sqlite_mutating_blocked.clone() {
            self.report_store_error(
                format!("Refused to run automation `{}`: {reason}", task.name),
                cx,
            );
            return;
        }
        let Some(ws_root) = self.active_workspace_dir() else {
            self.report_notice(
                format!(
                    "Refused to run automation `{}`: no active workspace is open.",
                    task.name
                ),
                cx,
            );
            return;
        };
        if !self.active_workspace_trusted() {
            self.report_notice(
                format!(
                    "Refused to run automation `{}`: workspace {} is untrusted. Trust the \
                     workspace first.",
                    task.name,
                    ws_root.display()
                ),
                cx,
            );
            return;
        }
        let command = task.payload.trim().to_owned();
        if command.is_empty() {
            self.report_notice(
                format!(
                    "Refused to run automation `{}`: command is empty.",
                    task.name
                ),
                cx,
            );
            return;
        }
        let root = match WorkspaceRoot::new(&ws_root) {
            Ok(root) => root,
            Err(err) => {
                self.report_notice(
                    format!(
                        "Refused to run automation `{}`: invalid workspace root ({err}).",
                        task.name
                    ),
                    cx,
                );
                return;
            }
        };
        let lease_request = self.sqlite_store.clone().map(|store| {
            let workspace_id = self.terminal_lease_workspace_id(&ws_root);
            let owner_session_id = self
                .active_session_id
                .as_ref()
                .map_or_else(|| "automation".to_owned(), |id| id.as_str().to_owned());
            let owner = LeaseOwner {
                session_id: owner_session_id,
                run_id: Some(new_id("auto")),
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

        let trust = openagent_runtime::trust::lookup(self.store.data(), &ws_root)
            .ok()
            .flatten()
            .cloned()
            .unwrap_or_default();
        let mut req = PolicyRequest::new(trust, PermissionMode::Ask, CapabilitySet::host_process());
        req.user_settings = UserPolicySettings {
            env_allowlist: baseline_host_env_allowlist(),
            network: NetworkPolicy::Deny,
            ..UserPolicySettings::default()
        };
        req.workspace_root = Some(root.clone());
        let policy =
            resolve_policy(&req).with_generation(self.run_coord.policy_epoch.live_generation());
        #[cfg(target_os = "windows")]
        let (program, args) = (
            "powershell.exe".to_owned(),
            vec![
                "-NoProfile".to_owned(),
                "-Command".to_owned(),
                command.clone(),
            ],
        );
        #[cfg(not(target_os = "windows"))]
        let (program, args) = ("sh".to_owned(), vec!["-c".to_owned(), command.clone()]);
        let request = ProcessRequest {
            program,
            args,
            cwd: root.as_path().to_path_buf(),
            timeout: Duration::from_secs(AUTOMATION_TIMEOUT_SECS),
            output_cap_bytes: AUTOMATION_OUTPUT_CAP_BYTES,
            extra_env: BTreeMap::new(),
        };
        let secret_snapshot = self.secrets.secret_snapshot();
        let origin_session_id = self.active_session_id.clone();
        let task_id = task.id.clone();
        let task_name = task.name.clone();

        self.report_notice(format!("Running automation `{task_name}`..."), cx);

        let (cancel_bg, done_tx) = self.register_background_job();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let outcome_res = cx
                .background_executor()
                .spawn(async move {
                    // Declare `_done_guard` strictly BEFORE `lease_guard` so Rust's
                    // LIFO drop order always releases the write lease BEFORE signaling completion.
                    let _done_guard = WorkerDoneGuard(done_tx);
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
                                        "Refused to run automation `{task_name}`: workspace write \
                                         lease is held by {holder}. Cancel the active run or wait \
                                         for it to finish."
                                    )
                                }
                                other => format!(
                                    "Refused to run automation `{task_name}`: could not acquire \
                                     workspace write lease ({other})."
                                ),
                            })?;
                        Some(TerminalLeaseGuard {
                            store,
                            lease_id: lease.lease_id,
                            owner,
                        })
                    } else {
                        None
                    };
                    let result =
                        ProcessService::new().run_with_cancel_handle(&request, &policy, &cancel_bg);
                    let outcome =
                        format_automation_outcome(&task_name, &command, result, &secret_snapshot);
                    drop(lease_guard);
                    Ok::<_, String>(outcome)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let summary = match outcome_res {
                    Ok(summary) => summary,
                    Err(lease_err) => {
                        this.report_notice(lease_err, cx);
                        this.schedule_write_lease_refresh(cx);
                        this.sync_views(cx);
                        return;
                    }
                };
                if let Some(entry) = this
                    .store
                    .data_mut()
                    .automations
                    .iter_mut()
                    .find(|a| a.id == task_id)
                {
                    entry.last_run_at = Some(now_ms());
                    entry.last_status = Some(summary.status_label.clone());
                }
                this.save_store(cx);
                this.report_notice(summary.notice, cx);
                if let Some(sid) = origin_session_id
                    && this.active_session_id.as_ref() == Some(&sid)
                {
                    this.active_messages.push(ChatMessage {
                        id: MessageId::new(new_id("msg")),
                        session_id: sid.clone(),
                        role: MessageRole::Assistant,
                        content: summary.transcript_note,
                        reasoning: None,
                        tool_calls: Vec::new(),
                        plan: Vec::new(),
                        created_at: now_ms(),
                        model: None,
                        error: summary.error,
                        is_streaming: false,
                    });
                    this.persist_messages(&sid, this.active_messages.clone(), cx);
                }
                this.schedule_write_lease_refresh(cx);
                this.sync_views(cx);
            });
        })
        .detach();
    }
}
