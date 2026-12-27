//! Numeric design tokens: the single home for raw spacing, radius, elevation,
//! border, icon and control measurements.
//!
//! Feature crates read these values instead of writing literal pixel numbers, so
//! a density change lands in one place. Colour tokens stay in [`crate`].

mod border;
mod elevation;
mod layout;
mod radius;
mod sizing;
mod spacing;

pub use border::{FOCUS_RING, HAIRLINE, THICK};
pub use elevation::{card_shadow, elevated_shadow, subtle_shadow};
pub use layout::{
    COMPOSER_GUTTER, COMPOSER_MAX_HEIGHT, COMPOSER_MIN_HEIGHT, COMPOSER_PAD_BOTTOM,
    COMPOSER_PAD_LEFT, COMPOSER_PAD_RIGHT, COMPOSER_PAD_TOP, COMPOSER_RADIUS, SESSION_DEFAULT,
    SESSION_FOCUSED, SESSION_WIDE, SessionWidth, session_column,
};
pub use radius::{FULL, LG, MD, SM, XL, XS};
pub use sizing::{CONTROL_LG, CONTROL_MD, CONTROL_SM, ICON_LG, ICON_MD, ICON_SM, ICON_XL, ICON_XS};
pub use spacing::{
    LG as SPACE_LG, MD as SPACE_MD, NONE as SPACE_NONE, SM as SPACE_SM, STEP as SPACING_STEP,
    XL as SPACE_XL, XS as SPACE_XS, XXL as SPACE_XXL, space,
};
