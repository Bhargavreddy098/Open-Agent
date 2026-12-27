//! Border widths shared by every surface.

use gpui_kit::{Pixels, px};

/// One pixel hairline, the default border.
pub const HAIRLINE: Pixels = px(1.0);
/// Two pixel border, selected and emphasised states.
pub const THICK: Pixels = px(2.0);
/// Focus ring width.
pub const FOCUS_RING: Pixels = px(2.0);
