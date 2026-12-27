//! Corner radius scale, matching the upstream `--radius-*` steps.

use gpui_kit::{Pixels, px};

/// 2 px, badges and keycaps.
pub const XS: Pixels = px(2.0);
/// 4 px, inputs and small controls.
pub const SM: Pixels = px(4.0);
/// 6 px, buttons and rows.
pub const MD: Pixels = px(6.0);
/// 8 px, cards and popovers.
pub const LG: Pixels = px(8.0);
/// 10 px, dialogs and large panels.
pub const XL: Pixels = px(10.0);
/// Fully rounded pills.
pub const FULL: Pixels = px(9999.0);
