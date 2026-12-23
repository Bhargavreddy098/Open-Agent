//! Shared desktop application library for `openagent` (`openagent-desktop`).
//!
//! Mirrors `OpenCode`'s `apps/desktop/src/lib.rs` layout: the thin native binary
//! in `main.rs` delegates straight to [`run_native`].

mod app;
mod dialogs;
mod exports;
mod extensions;
mod shell;

use app::OpenAgentShell;
use gpui_kit::component::TitleBar as ComponentTitleBar;
use gpui_kit::{
    AppContext as _, Bounds, KeyBinding, TaskExt as _, WindowBounds, WindowOptions, px, size,
};
use openagent_protocol::ThemeAppearance;
use openagent_runtime::telemetry::{
    CURRENT_SCHEMA_VERSION, TelemetryConfig, init_telemetry, install_panic_hook, startup_span,
};
use openagent_theme::{OpenAgentAssets, apply_appearance};

/// Launches the native GPUI Kit desktop application window.
pub fn run_native() {
    let data_dir = openagent_runtime::default_data_dir();
    let _telemetry_guard = init_telemetry(&data_dir, &TelemetryConfig::default());
    // `CURRENT_SCHEMA_VERSION` serves as the startup fallback until live SQLite
    // initialization registers `openagent_runtime::db::APP_SCHEMA_VERSION` via
    // `openagent_runtime::telemetry::set_crash_schema_version`.
    install_panic_hook(&data_dir, env!("CARGO_PKG_VERSION"), CURRENT_SCHEMA_VERSION);
    gpui_kit::application()
        .with_assets(OpenAgentAssets)
        .run(|cx| {
            let _startup = startup_span(env!("CARGO_PKG_VERSION"));
            gpui_kit::init(cx);
            apply_appearance(ThemeAppearance::Light, cx);

            // Bind desktop shortcuts before opening the window.
            cx.bind_keys([
                KeyBinding::new("ctrl-k", shell::TogglePalette, None),
                KeyBinding::new("escape", shell::CloseOverlay, None),
                KeyBinding::new("ctrl-b", shell::ToggleSidebar, None),
                KeyBinding::new("ctrl-j", shell::ToggleInspector, None),
                KeyBinding::new("ctrl-,", shell::ToggleSettings, None),
                KeyBinding::new("ctrl-n", shell::NewSession, None),
            ]);

            let bounds = Bounds::centered(None, size(px(1440.), px(920.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(640.))),
                ..ComponentTitleBar::window_options()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| OpenAgentShell::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
