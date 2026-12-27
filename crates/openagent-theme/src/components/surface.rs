//! Surfaces: dividers, panels, and the shadow helpers they share.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, BoxShadow, Div, Hsla, Styled as _, div, point, px};

use crate::tokens::HAIRLINE;

/// A hairline ring drawn as a zero-blur shadow, so borders never shift layout.
pub fn hairline_shadow(cx: &App) -> Vec<BoxShadow> {
    let color: Hsla = if cx.theme().mode.is_dark() {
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

/// Double-ring keyboard focus shadow.
pub fn focus_ring(cx: &App) -> Vec<BoxShadow> {
    let inner = cx.theme().background;
    let outer = cx.theme().colors.ring;
    vec![
        BoxShadow {
            color: inner,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
            inset: false,
        },
        BoxShadow {
            color: outer,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(4.),
            inset: false,
        },
    ]
}

/// An elevated panel surface with a hairline ring.
pub fn panel(cx: &App) -> Div {
    div()
        .rounded(crate::tokens::LG)
        .bg(crate::card_surface(cx))
        .shadow(hairline_shadow(cx))
}

/// A one pixel rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Divider {
    /// Horizontal rule spanning the container width.
    #[default]
    Horizontal,
    /// Vertical rule spanning the container height.
    Vertical,
}

impl Divider {
    /// Renders the rule.
    pub fn render(self, cx: &App) -> Div {
        let color = cx.theme().border;
        match self {
            Divider::Horizontal => div().w_full().h(HAIRLINE).bg(color),
            Divider::Vertical => div().h_full().w(HAIRLINE).bg(color),
        }
    }
}
