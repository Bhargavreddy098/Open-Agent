//! Spring presets from the pinned Rune audit, plus the duration tiers the
//! existing motion primitives already use.

use std::time::Duration;

use super::spring::{Spring, SpringPair};

/// Minimal control feedback.
pub const INSTANT: SpringPair = SpringPair::new(
    Spring {
        duration: 0.1,
        bounce: 0.0,
    },
    Spring {
        duration: 0.1,
        bounce: 0.0,
    },
);
/// Buttons, menus and dropdowns.
pub const SNAP: SpringPair = SpringPair::new(
    Spring {
        duration: 0.25,
        bounce: 0.0,
    },
    Spring {
        duration: 0.2,
        bounce: 0.0,
    },
);
/// Tool cards and reasoning blocks.
pub const SETTLE: SpringPair = SpringPair::new(
    Spring {
        duration: 0.3,
        bounce: 0.0,
    },
    Spring {
        duration: 0.24,
        bounce: 0.0,
    },
);
/// Popovers, dialogs and model selectors.
pub const GLIDE: SpringPair = SpringPair::new(
    Spring {
        duration: 0.32,
        bounce: 0.0,
    },
    Spring {
        duration: 0.26,
        bounce: 0.0,
    },
);
/// Sidebar and inspector layout.
pub const REFLOW: SpringPair = SpringPair::new(
    Spring {
        duration: 0.4,
        bounce: 0.0,
    },
    Spring {
        duration: 0.32,
        bounce: 0.0,
    },
);
/// Selected indicators and shape changes.
pub const MORPH: SpringPair = SpringPair::new(
    Spring {
        duration: 0.3,
        bounce: 0.16,
    },
    Spring {
        duration: 0.27,
        bounce: 0.08,
    },
);
/// Small confirmation feedback.
pub const POP: SpringPair = SpringPair::new(
    Spring {
        duration: 0.25,
        bounce: 0.15,
    },
    Spring {
        duration: 0.2,
        bounce: 0.05,
    },
);
/// Rare, deliberate transitions.
pub const DRIFT: SpringPair = SpringPair::new(
    Spring {
        duration: 0.85,
        bounce: 0.0,
    },
    Spring {
        duration: 0.6,
        bounce: 0.0,
    },
);
/// Enter-only camera fly-to. There is no exit preset.
pub const CAMERA: Spring = Spring {
    duration: 1.2,
    bounce: 0.0,
};

/// Named presets, for selection and the showcase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    /// Minimal control feedback.
    Instant,
    /// Buttons, menus, dropdowns.
    Snap,
    /// Tool cards, reasoning blocks.
    Settle,
    /// Popovers, dialogs, model selectors.
    Glide,
    /// Sidebar and inspector layout.
    Reflow,
    /// Selected indicators, shape changes.
    Morph,
    /// Small confirmation feedback.
    Pop,
    /// Rare, deliberate transitions.
    Drift,
}

impl Preset {
    /// Every selectable preset, in the order the audit lists them.
    pub const ALL: [Preset; 8] = [
        Preset::Instant,
        Preset::Snap,
        Preset::Settle,
        Preset::Glide,
        Preset::Reflow,
        Preset::Morph,
        Preset::Pop,
        Preset::Drift,
    ];

    /// The enter and exit spring pair for the preset.
    pub const fn pair(self) -> SpringPair {
        match self {
            Preset::Instant => INSTANT,
            Preset::Snap => SNAP,
            Preset::Settle => SETTLE,
            Preset::Glide => GLIDE,
            Preset::Reflow => REFLOW,
            Preset::Morph => MORPH,
            Preset::Pop => POP,
            Preset::Drift => DRIFT,
        }
    }

    /// The enter spring.
    pub const fn enter(self) -> Spring {
        self.pair().enter
    }

    /// The exit spring. `Instant` pairs an equal exit, which is intentional.
    pub const fn exit(self) -> Spring {
        self.pair().exit
    }

    /// Lowercase name for the showcase and logs.
    pub const fn name(self) -> &'static str {
        match self {
            Preset::Instant => "instant",
            Preset::Snap => "snap",
            Preset::Settle => "settle",
            Preset::Glide => "glide",
            Preset::Reflow => "reflow",
            Preset::Morph => "morph",
            Preset::Pop => "pop",
            Preset::Drift => "drift",
        }
    }

    /// What the preset is for, shown beside the preview.
    pub const fn usage(self) -> &'static str {
        match self {
            Preset::Instant => "Minimal control feedback",
            Preset::Snap => "Buttons, menus, dropdowns",
            Preset::Settle => "Tool cards, reasoning blocks",
            Preset::Glide => "Popovers, dialogs, model selectors",
            Preset::Reflow => "Sidebar and inspector layout",
            Preset::Morph => "Selected indicators, shape changes",
            Preset::Pop => "Small confirmation feedback",
            Preset::Drift => "Rare, deliberate transitions",
        }
    }
}

/// Micro-interaction duration (100 ms) for hover, press, and toggles.
pub const MICRO_DURATION: Duration = Duration::from_millis(100);
/// Component duration (180 ms) for cards, messages, and menu items.
pub const COMPONENT_DURATION: Duration = Duration::from_millis(180);
/// Panel duration (260 ms) for sidebars, inspectors, and sheets.
pub const PANEL_DURATION: Duration = Duration::from_millis(260);
/// Page duration (300 ms) for view and workspace switches.
pub const PAGE_DURATION: Duration = Duration::from_millis(300);
/// Cinematic duration (500 ms) for onboarding and stage beats.
pub const CINEMATIC_DURATION: Duration = Duration::from_millis(500);

/// Base delay between staggered siblings in Full motion mode.
pub const STAGGER_STEP: Duration = Duration::from_millis(24);
/// Maximum stagger index considered by [`stagger_delay`].
pub const STAGGER_MAX_INDEX: usize = 10;

/// Named duration tiers for the native motion system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionDuration {
    /// Hover, press, and toggle feedback (80-120 ms).
    Micro,
    /// Component-level enter/exit (150-220 ms).
    #[default]
    Component,
    /// Sidebar, inspector, and sheet transitions (200-300 ms).
    Panel,
    /// Workspace and settings page switches (250-350 ms).
    Page,
    /// Welcome and cinematic beats (400-600 ms).
    Cinematic,
}

impl MotionDuration {
    /// Returns the unmodified Full-motion duration for this tier.
    pub const fn base(self) -> Duration {
        match self {
            Self::Micro => MICRO_DURATION,
            Self::Component => COMPONENT_DURATION,
            Self::Panel => PANEL_DURATION,
            Self::Page => PAGE_DURATION,
            Self::Cinematic => CINEMATIC_DURATION,
        }
    }

    /// Returns the duration after applying the active motion preference.
    pub fn resolved(self) -> Duration {
        super::reduced::motion_duration(self.base())
    }

    /// Returns the milliseconds after applying the active motion preference.
    pub fn resolved_ms(self) -> u64 {
        super::reduced::duration_ms(self.resolved())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_the_audited_values() {
        assert_eq!((INSTANT.enter.duration, INSTANT.enter.bounce), (0.1, 0.0));
        assert_eq!((INSTANT.exit.duration, INSTANT.exit.bounce), (0.1, 0.0));
        assert_eq!((SNAP.enter.duration, SNAP.enter.bounce), (0.25, 0.0));
        assert_eq!((SNAP.exit.duration, SNAP.exit.bounce), (0.2, 0.0));
        assert_eq!((SETTLE.enter.duration, SETTLE.enter.bounce), (0.3, 0.0));
        assert_eq!((SETTLE.exit.duration, SETTLE.exit.bounce), (0.24, 0.0));
        assert_eq!((GLIDE.enter.duration, GLIDE.enter.bounce), (0.32, 0.0));
        assert_eq!((GLIDE.exit.duration, GLIDE.exit.bounce), (0.26, 0.0));
        assert_eq!((REFLOW.enter.duration, REFLOW.enter.bounce), (0.4, 0.0));
        assert_eq!((REFLOW.exit.duration, REFLOW.exit.bounce), (0.32, 0.0));
        assert_eq!((MORPH.enter.duration, MORPH.enter.bounce), (0.3, 0.16));
        assert_eq!((MORPH.exit.duration, MORPH.exit.bounce), (0.27, 0.08));
        assert_eq!((POP.enter.duration, POP.enter.bounce), (0.25, 0.15));
        assert_eq!((POP.exit.duration, POP.exit.bounce), (0.2, 0.05));
        assert_eq!((DRIFT.enter.duration, DRIFT.enter.bounce), (0.85, 0.0));
        assert_eq!((DRIFT.exit.duration, DRIFT.exit.bounce), (0.6, 0.0));
        assert_eq!((CAMERA.duration, CAMERA.bounce), (1.2, 0.0));
    }

    #[test]
    fn instant_keeps_equal_durations() {
        assert_eq!(
            Preset::Instant.enter().duration,
            Preset::Instant.exit().duration
        );
    }

    #[test]
    fn every_preset_but_instant_has_a_faster_exit() {
        for preset in Preset::ALL {
            if preset == Preset::Instant {
                continue;
            }
            assert!(
                preset.exit().duration < preset.enter().duration,
                "{} exit should be faster",
                preset.name()
            );
        }
    }

    #[test]
    fn every_preset_name_is_unique() {
        let mut names: Vec<&str> = Preset::ALL.iter().map(|p| p.name()).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }
}
