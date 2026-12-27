//! Seeded deterministic verb cycler for active agent status labels.

use gpui_kit::assets::IconName;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, FontWeight, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, px,
};
use openagent_protocol::AgentExecutionState;
use std::time::{Duration, Instant};

use crate::motion::motion_loops_enabled;

/// Interval between consecutive verbs in the active cycle.
pub const VERB_CYCLE_INTERVAL: Duration = Duration::from_millis(2400);

const CODER_VERBS: &[&str] = &[
    "Analyzing",
    "Inspecting",
    "Drafting",
    "Refactoring",
    "Compiling",
    "Checking",
    "Polishing",
    "Synthesizing",
];

const ANALYST_VERBS: &[&str] = &[
    "Reading",
    "Correlating",
    "Measuring",
    "Comparing",
    "Validating",
    "Summarizing",
];

const WRITER_VERBS: &[&str] = &[
    "Outlining",
    "Drafting",
    "Refining",
    "Editing",
    "Tightening",
    "Reviewing",
];

const DEFAULT_VERBS: &[&str] = &[
    "Thinking",
    "Working",
    "Planning",
    "Exploring",
    "Composing",
    "Finalizing",
];

/// Curated verb vocabulary selected for an agent persona.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VerbPack {
    /// Engineering and coding workflow verbs (`"coder"`).
    Coder,
    /// Investigation and data analysis verbs (`"analyst"`).
    Analyst,
    /// Drafting and editorial verbs (`"writer"`).
    Writer,
    /// Balanced general-purpose verbs (`"default"`).
    #[default]
    Default,
}

impl VerbPack {
    /// Resolves a verb pack by label (e.g. `"coder"`, `"analyst"`, `"writer"`).
    pub fn from_label(label: &str) -> Self {
        match label.trim().to_ascii_lowercase().as_str() {
            "coder" | "code" | "eng" => Self::Coder,
            "analyst" | "research" => Self::Analyst,
            "writer" | "docs" => Self::Writer,
            _ => Self::Default,
        }
    }

    /// Returns the base verb slice for this pack.
    pub const fn verbs(self) -> &'static [&'static str] {
        match self {
            Self::Coder => CODER_VERBS,
            Self::Analyst => ANALYST_VERBS,
            Self::Writer => WRITER_VERBS,
            Self::Default => DEFAULT_VERBS,
        }
    }
}

/// Computes a deterministic per-run shuffled verb order using `SplitMix64` + Fisher-Yates.
pub fn deterministic_verb_order(pack: VerbPack, seed: u64) -> Vec<&'static str> {
    let mut verbs = pack.verbs().to_vec();
    let mut state = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    for i in (1..verbs.len()).rev() {
        state = splitmix64(state);
        // Modulo bound is tiny (<= 8), so truncation is irrelevant.
        #[allow(clippy::cast_possible_truncation)]
        let j = (state as usize) % (i + 1);
        verbs.swap(i, j);
    }
    verbs
}

const fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Picks the display verb for `state` given a run `seed`, `pack`, and elapsed duration.
pub fn select_verb(
    state: AgentExecutionState,
    pack: VerbPack,
    seed: u64,
    elapsed: Duration,
) -> &'static str {
    if !state.is_active() {
        return state.label();
    }
    if matches!(state, AgentExecutionState::ToolPendingApproval) {
        return "Awaiting approval";
    }
    let ordered = deterministic_verb_order(pack, seed);
    if ordered.is_empty() {
        return state.label();
    }
    let interval_ms = VERB_CYCLE_INTERVAL.as_millis().max(1);
    let step = elapsed.as_millis() / interval_ms;
    #[allow(clippy::cast_possible_truncation)]
    let idx = (step as usize) % ordered.len();
    ordered[idx]
}

/// Animated status label that cycles deterministically through verbs for a given run seed.
#[derive(IntoElement)]
pub struct VerbCycler {
    state: AgentExecutionState,
    elapsed: Duration,
    pack: VerbPack,
    seed: u64,
    size: f32,
}

impl VerbCycler {
    /// Creates a verb cycler using a pre-computed elapsed duration within the run.
    pub fn new(state: AgentExecutionState, elapsed: Duration) -> Self {
        Self {
            state,
            elapsed,
            pack: VerbPack::Default,
            seed: 0,
            size: 14.0,
        }
    }

    /// Creates a verb cycler using a run start instant and current clock instant.
    pub fn with_instants(state: AgentExecutionState, started_at: Instant, now: Instant) -> Self {
        Self::new(state, now.saturating_duration_since(started_at))
    }

    /// Selects a [`VerbPack`].
    #[must_use]
    pub fn pack(mut self, pack: VerbPack) -> Self {
        self.pack = pack;
        self
    }

    /// Selects a verb pack by label (e.g. `"coder"`).
    #[must_use]
    pub fn pack_name(mut self, name: &str) -> Self {
        self.pack = VerbPack::from_label(name);
        self
    }

    /// Sets the deterministic run seed so the same run keeps the same verb sequence.
    #[must_use]
    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Sets the visual size in pixels (clamped to `11.0..=28.0`).
    #[must_use]
    pub fn size(mut self, size: f32) -> Self {
        if size.is_finite() {
            self.size = size.clamp(11.0, 28.0);
        }
        self
    }
}

impl RenderOnce for VerbCycler {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let active = self.state.is_active();
        let waiting = matches!(self.state, AgentExecutionState::ToolPendingApproval);
        let animated = active && !waiting && motion_loops_enabled();
        let muted_fg = cx.theme().muted_foreground;
        let warning = cx.theme().colors.warning;
        let text_color = if waiting { warning } else { muted_fg };
        let label = match self.state {
            AgentExecutionState::Streaming => "Writing…".to_owned(),
            AgentExecutionState::ToolPendingApproval => "Awaiting approval".to_owned(),
            state if active => format!("{}…", state.label()),
            state => state.label().to_owned(),
        };
        let text_size = (self.size * 0.85).max(12.0);
        let _ = (self.pack, self.seed, self.elapsed);

        h_flex()
            .gap_1p5()
            .items_center()
            .flex_shrink_0()
            .when(active && !waiting, |row| {
                if animated {
                    row.child(
                        Spinner::new()
                            .icon(Icon::new(IconName::LoaderCircle).size(px(12.5)))
                            .color(muted_fg),
                    )
                } else {
                    row.child(
                        Icon::new(IconName::LoaderCircle)
                            .size(px(12.5))
                            .text_color(muted_fg),
                    )
                }
            })
            .when(waiting, |row| {
                row.child(
                    Icon::new(IconName::ShieldAlert)
                        .size(px(12.5))
                        .text_color(warning),
                )
            })
            .child(
                div()
                    .text_size(px(text_size))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_color)
                    .child(label),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_produces_identical_verb_order() {
        let a = deterministic_verb_order(VerbPack::Coder, 42);
        let b = deterministic_verb_order(VerbPack::Coder, 42);
        assert_eq!(a, b);
        assert_eq!(a.len(), CODER_VERBS.len());
    }

    #[test]
    fn different_seeds_vary_verb_order() {
        let orders: Vec<_> = (0..10u64)
            .map(|seed| deterministic_verb_order(VerbPack::Coder, seed))
            .collect();
        let first = &orders[0];
        assert!(orders.iter().any(|o| o != first));
    }

    #[test]
    fn select_verb_cycles_when_active_and_settles_when_done() {
        let v0 = select_verb(
            AgentExecutionState::Thinking,
            VerbPack::from_label("coder"),
            99,
            Duration::ZERO,
        );
        let v1 = select_verb(
            AgentExecutionState::Thinking,
            VerbPack::from_label("coder"),
            99,
            VERB_CYCLE_INTERVAL,
        );
        assert_ne!(v0, v1);
        assert_eq!(
            select_verb(
                AgentExecutionState::ToolPendingApproval,
                VerbPack::Coder,
                99,
                Duration::from_secs(10),
            ),
            "Awaiting approval"
        );
        assert_eq!(
            select_verb(
                AgentExecutionState::Completed,
                VerbPack::Coder,
                99,
                Duration::from_secs(10),
            ),
            "Completed"
        );
    }
}
