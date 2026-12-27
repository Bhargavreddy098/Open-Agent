//! Settings and UI navigation enums shared across openagent crates.

mod app;
mod appearance;
mod freehand;
#[cfg(test)]
mod tests;

pub use app::{AppSettings, GatewaySettings};
pub use appearance::{
    DiffViewMode, EffortLevel, HarnessMode, InspectorView, MotionPreference, PermissionMode,
    SettingsSection, ThemeAppearance,
};
pub use freehand::{
    ContextManagementConfig, FallbackReason, FreehandConfig, GenerationParams, ModelRouteTarget,
};
