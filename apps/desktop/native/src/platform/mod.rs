//! OS-facing window configuration and platform adapters for the native shell.
//!
//! Window geometry, titles, and minimum sizes stay here so feature views never
//! tune the shell. The adapters own the only privileged code in the crate: the
//! Bun child process, the loopback credential vault, OS keychain access, and the
//! validated `https:`-only browser launch.

use gpui_kit::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};

pub mod assets;
pub mod browser;
pub mod gateway;
pub mod host;
pub mod keychain;
pub mod preferences;
pub mod supervisor;
pub mod token;
pub mod vault;

/// Window title shown in the native title bar.
pub const WINDOW_TITLE: &str = "OpenAgent";

/// Minimum width at which the shell layout still works.
pub const MIN_WINDOW_WIDTH: f32 = 720.;

/// Minimum height at which the shell layout still works.
pub const MIN_WINDOW_HEIGHT: f32 = 520.;

/// Preferred opening size for the main shell window.
pub const DEFAULT_WINDOW_WIDTH: f32 = 1080.;

/// Preferred opening height for the main shell window.
pub const DEFAULT_WINDOW_HEIGHT: f32 = 720.;

/// Builds the main window options: centered, resizable, with a documented
/// minimum size and a native title bar.
pub fn main_window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(
        None,
        size(px(DEFAULT_WINDOW_WIDTH), px(DEFAULT_WINDOW_HEIGHT)),
        cx,
    );

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(WINDOW_TITLE.into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT))),
        ..Default::default()
    }
}
