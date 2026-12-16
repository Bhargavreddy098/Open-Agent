//! OpenAgent native desktop shell, built on GPUI Kit.
//!
//! Phase 2 feasibility surface: proves a real native window opens, takes
//! keyboard input, moves focus, dismisses overlays, resizes, switches theme,
//! and exposes accessible names without WebView2, Tauri, or a JS renderer.

pub mod app;
pub mod contracts;
pub mod features;
pub mod platform;
pub mod transport;
