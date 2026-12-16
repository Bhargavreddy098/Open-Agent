//! Application bootstrap and root window ownership.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Render, Window};

use crate::features::providers::panel::ProviderPanel;
use crate::features::workspace::{self, WorkspaceView};
use crate::platform;
use crate::platform::host::HostRuntime;
use crate::transport;

/// Maximum time spent trying to notify the sidecar to cancel an in-flight
/// agent run before `shutdown_blocking` terminates the child.
const QUIT_CANCEL_TIMEOUT: Duration = Duration::from_millis(500);

/// Root view for the native shell window.
///
/// The shell owns the window's feature view; the feature owns its own state.
pub struct AppShell {
    workspace: Entity<WorkspaceView>,
}

impl AppShell {
    fn new(
        host: Option<Arc<HostRuntime>>,
        host_error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let providers = cx.new(|cx| ProviderPanel::new(host.clone(), window, cx));
        let store = crate::platform::preferences::PreferencesStore::default_location();
        let workspace = cx.new(|cx| {
            WorkspaceView::with_preferences(host, host_error, Some(providers), store, window, cx)
        });
        Self { workspace }
    }

    fn workspace(&self) -> &Entity<WorkspaceView> {
        &self.workspace
    }
}

impl Render for AppShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.workspace.clone())
    }
}

/// Starts the native application: initializes GPUI Kit, binds workspace keys,
/// launches the background host, and opens the shell window.
pub fn run() {
    gpui_kit::application()
        .with_assets(platform::assets::OpenAgentAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            workspace::bind_keys(cx);

            let (host, host_error) = match HostRuntime::launch_default() {
                Ok(host) => (Some(host), None),
                Err(error) => {
                    // The shell still opens so the failure is visible in the
                    // runtime panel instead of the app dying at launch.
                    eprintln!("[app] background host unavailable: {error}");
                    (None, Some(error.message))
                }
            };

            let shell_slot: Rc<RefCell<Option<Entity<AppShell>>>> = Rc::new(RefCell::new(None));

            if let Some(host) = host.clone() {
                let quit_shell = shell_slot.clone();
                // GPUI gives quit observers only 200 ms, so any active agent
                // run cancellation and bounded child shutdown happen here
                // before the future returns.
                cx.on_app_quit(move |cx| {
                    if let Some(shell) = quit_shell.borrow().as_ref() {
                        let run_id = shell.read(cx).workspace().read(cx).active_run_id(cx);
                        if let Some(run_id) = run_id {
                            let _ = host.block_on_bounded(
                                QUIT_CANCEL_TIMEOUT,
                                transport::cancel_agent_run(host.as_ref(), &run_id),
                            );
                        }
                    }
                    host.shutdown_blocking();
                    async {}
                })
                .detach();
            }

            let options = platform::main_window_options(cx);
            let build_slot = shell_slot;
            gpui_kit::open_window(options, cx, move |window, cx| {
                let shell = cx.new(|cx| AppShell::new(host, host_error, window, cx));
                *build_slot.borrow_mut() = Some(shell.clone());
                shell
            })
            .detach_and_log_err(cx);
        });
}
