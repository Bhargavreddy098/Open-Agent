//! Shared component primitives.
//!
//! Every primitive takes its colour, type, spacing, radius, sizing and motion
//! from the design tokens. Primitives own local interaction state (hover,
//! pressed, focused, selected, open); business state stays in the feature.
//
//! These constructors are deliberately PascalCase to mirror OpenCode's UI
//! component naming, so `non_snake_case` is allowed at module scope.
#![allow(non_snake_case)]

/// Badge, keycap and status indicators.
pub mod badge;
/// Buttons and icon buttons.
pub mod button;
/// Skeleton, spinner and progress feedback.
pub mod feedback;
/// Text fields, text areas and labelled form rows.
pub mod field;
/// List rows, menus, dropdown triggers and segmented controls.
pub mod list;
/// Static layout helpers and surfaces.
pub mod surface;

pub use badge::{Badge, BadgeTone, Keycap, StatusIndicator, StatusTone};
pub use button::{ButtonVariant, button, icon_button};
pub use feedback::{EmptyState, Progress, Spinner};
pub use field::{Field, TextField};
pub use list::{ListRow, Segmented, SegmentedItem, dropdown_trigger, menu_item, menu_surface};
pub use surface::{Divider, focus_ring, hairline_shadow, panel};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, BoxShadow, Pixels, point, px};

use crate::tokens::{CONTROL_LG, CONTROL_MD, CONTROL_SM};

/// Control height scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ControlSize {
    /// 24 px, dense chrome.
    Compact,
    /// 28 px, the default.
    #[default]
    Default,
    /// 32 px, primary actions.
    Large,
}

impl ControlSize {
    /// Resolved control height.
    pub const fn height(self) -> Pixels {
        match self {
            ControlSize::Compact => CONTROL_SM,
            ControlSize::Default => CONTROL_MD,
            ControlSize::Large => CONTROL_LG,
        }
    }

    /// Horizontal padding for the size.
    pub const fn padding_x(self) -> Pixels {
        match self {
            ControlSize::Compact => px(8.0),
            ControlSize::Default => px(10.0),
            ControlSize::Large => px(12.0),
        }
    }
}

/// A hairline ring drawn as a zero-blur shadow so borders never shift layout.
pub fn ring(cx: &App) -> Vec<BoxShadow> {
    let color = if cx.theme().mode.is_dark() {
        gpui_kit::rgba(0xffff_ff18).into()
    } else {
        gpui_kit::rgba(0x0000_0014).into()
    };
    vec![BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_heights_follow_the_size_scale() {
        assert_eq!(ControlSize::Compact.height(), px(24.));
        assert_eq!(ControlSize::Default.height(), px(28.));
        assert_eq!(ControlSize::Large.height(), px(32.));
        assert!(ControlSize::Compact.padding_x() < ControlSize::Large.padding_x());
    }
}
