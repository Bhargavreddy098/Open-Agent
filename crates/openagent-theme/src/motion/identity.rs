//! Animation identity: owner, element and property.
//!
//! A bare element id collides the moment two panes, sessions or windows reuse
//! it, and two properties on one element collide when only the element is
//! keyed. Identity carries all three parts.

/// A stable scope that owns animation tracks: a window, a session, a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OwnerId(u64);

impl OwnerId {
    /// Owner id for the main window.
    pub const WINDOW: OwnerId = OwnerId(0);
    /// Owner id for the sidebar scope.
    pub const SIDEBAR: OwnerId = OwnerId(1);
    /// Owner id for the chat transcript scope.
    pub const CHAT: OwnerId = OwnerId(2);
    /// Owner id for the inspector scope.
    pub const INSPECTOR: OwnerId = OwnerId(3);

    /// Wraps a caller-chosen owner number.
    pub const fn new(raw: u64) -> OwnerId {
        OwnerId(raw)
    }

    /// The raw owner number.
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// The animated quantity. Two properties on one element never share a track.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionProperty {
    /// Layer opacity in `0..=1`.
    Opacity,
    /// Horizontal offset in logical pixels.
    OffsetX,
    /// Vertical offset in logical pixels.
    OffsetY,
    /// Width in logical pixels.
    Width,
    /// Height in logical pixels.
    Height,
    /// Uniform scale factor.
    Scale,
}

/// A unique animation track key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MotionId {
    /// Owning scope.
    pub owner: OwnerId,
    /// Element identity within the owner.
    pub element: u64,
    /// Property on the element.
    pub property: MotionProperty,
}

impl MotionId {
    /// Builds an identity from its three parts.
    pub const fn new(owner: OwnerId, element: u64, property: MotionProperty) -> MotionId {
        MotionId {
            owner,
            element,
            property,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_element_in_two_owners_does_not_collide() {
        let a = MotionId::new(OwnerId::SIDEBAR, 7, MotionProperty::Width);
        let b = MotionId::new(OwnerId::INSPECTOR, 7, MotionProperty::Width);
        assert_ne!(a, b);
    }

    #[test]
    fn two_properties_on_one_element_do_not_collide() {
        let a = MotionId::new(OwnerId::WINDOW, 7, MotionProperty::Width);
        let b = MotionId::new(OwnerId::WINDOW, 7, MotionProperty::Height);
        assert_ne!(a, b);
    }
}
