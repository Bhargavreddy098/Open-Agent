//! Elevation shadows for floating surfaces.

use gpui_kit::{App, BoxShadow, point, px, rgba};

use crate::is_dark;

/// Theme-aware elevation shadow for floating composers, popovers, and approval cards.
pub fn elevated_shadow(cx: &App) -> Vec<BoxShadow> {
    if is_dark(cx) {
        vec![
            BoxShadow {
                color: rgba(0xffff_ff14).into(),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: false,
            },
            BoxShadow {
                color: rgba(0x00_00_00_66).into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(-8.),
                inset: false,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: rgba(0x00_00_00_14).into(),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: false,
            },
            BoxShadow {
                color: rgba(0x00_00_00_0f).into(),
                offset: point(px(0.), px(4.)),
                blur_radius: px(8.),
                spread_radius: px(-4.),
                inset: false,
            },
            BoxShadow {
                color: rgba(0x00_00_00_0f).into(),
                offset: point(px(0.), px(16.)),
                blur_radius: px(24.),
                spread_radius: px(-8.),
                inset: false,
            },
        ]
    }
}

/// Returns a subtle elevation shadow suitable for popovers, composers, and modals.
pub fn subtle_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0x00_00_00_14).into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: false,
        },
        BoxShadow {
            color: rgba(0x00_00_00_08).into(),
            offset: point(px(0.), px(2.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: rgba(0x00_00_00_0a).into(),
            offset: point(px(0.), px(8.)),
            blur_radius: px(16.),
            spread_radius: px(-4.),
            inset: false,
        },
    ]
}

/// Returns a delicate card elevation shadow matching the composer and sidebar cards.
pub fn card_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0x00_00_00_14).into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: false,
        },
        BoxShadow {
            color: rgba(0x00_00_00_0a).into(),
            offset: point(px(0.), px(2.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}
