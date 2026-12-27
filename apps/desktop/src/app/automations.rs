//! Scheduled and on-demand workspace automation runners.

use super::catalog::TerminalLeaseGuard;
use super::startup::{format_automation_outcome, format_lease_owner, now_unix_secs};
use super::{AUTOMATION_OUTPUT_CAP_BYTES, AUTOMATION_TIMEOUT_SECS, ActiveScreen, OpenAgentShell};
use gpui_kit::Context;
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use openagent_protocol::{AutomationKind, AutomationTask, ChatMessage, MessageId, MessageRole};
use openagent_runtime::db::{LeaseOwner, LeaseRequest, SqliteError};
use openagent_runtime::policy::baseline_host_env_allowlist;
use openagent_runtime::process_service::{ProcessRequest, ProcessService};
use openagent_runtime::{new_id, now_ms};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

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
        let lease_guard = if let Some(store) = self.sqlite_store.clone() {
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
                                    "Refused to run automation `{}`: workspace write lease is held \
                                     by {holder}. Cancel the active run or wait for it to finish.",
                                    task.name
                                )
                            }
                            other => format!(
                                "Refused to run automation `{}`: could not acquire workspace write \
                                 lease ({other}).",
                                task.name
                            ),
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
                    self.report_notice(msg, cx);
                    return;
                }
            }
        } else {
            None
        };

        let policy = EffectivePolicy {
            generation: PolicyGeneration::new(self.live_policy_generation.load(Ordering::Relaxed)),
            fs_read_roots: vec![root.clone()],
            fs_write_roots: vec![root.clone()],
            network: NetworkPolicy::Deny,
            env: baseline_host_env_allowlist(),
            host_execution: HostExecution::Allowed,
            sandbox_required: SandboxRequirement::NotRequired,
        };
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
        if lease_guard.is_some() {
            self.sync_views(cx);
        }

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let summary = cx
                .background_executor()
                .spawn(async move {
                    let result = ProcessService::new().run(&request, &policy, None);
                    drop(lease_guard);
                    format_automation_outcome(&task_name, &command, result, &secret_snapshot)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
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
                this.sync_views(cx);
            });
        })
        .detach();
    }
}
