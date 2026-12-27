//! Spacing scale on a 4 px step, matching the upstream `--spacing: 0.25rem`.

use gpui_kit::{Pixels, px};

/// Base spacing step in pixels.
pub const STEP: f32 = 4.0;

/// No space.
pub const NONE: Pixels = px(0.0);
/// One step, 4 px.
pub const XS: Pixels = px(4.0);
/// Two steps, 8 px.
pub const SM: Pixels = px(8.0);
/// Three steps, 12 px.
pub const MD: Pixels = px(12.0);
/// Four steps, 16 px.
pub const LG: Pixels = px(16.0);
/// Six steps, 24 px.
pub const XL: Pixels = px(24.0);
/// Eight steps, 32 px.
pub const XXL: Pixels = px(32.0);

/// Returns `steps` multiplied by the base spacing step.
pub fn space(steps: f32) -> Pixels {
    px(steps * STEP)
}
