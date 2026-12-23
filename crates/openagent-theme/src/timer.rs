//! Live elapsed-time clock and badge that exclude time spent waiting for user approval.

use crate::icons::agent_state_color;
use crate::motion::pulse_dot;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::{
    App, FontWeight, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, px,
};
use openagent_protocol::AgentExecutionState;
use std::time::{Duration, Instant};

/// Monotonic run timer that automatically pauses while waiting for user approval
/// or after reaching an idle/terminal state.
#[derive(Clone, Debug)]
pub struct ElapsedClock {
    state: AgentExecutionState,
    accumulated: Duration,
    running_since: Option<Instant>,
}

impl ElapsedClock {
    /// Creates an idle clock with zero elapsed time.
    pub fn new() -> Self {
        Self {
            state: AgentExecutionState::Idle,
            accumulated: Duration::ZERO,
            running_since: None,
        }
    }

    /// Resets the clock for a brand-new run at `now`.
    pub fn start(&mut self, state: AgentExecutionState, now: Instant) {
        self.accumulated = Duration::ZERO;
        self.state = state;
        self.running_since = counts_as_working(state).then_some(now);
    }

    /// Transitions the clock to `next_state` at `now`, freezing elapsed time while
    /// awaiting approval or in terminal states.
    pub fn transition(&mut self, next_state: AgentExecutionState, now: Instant) {
        if self.state == next_state {
            return;
        }
        if let Some(started) = self.running_since.take() {
            self.accumulated = self
                .accumulated
                .saturating_add(now.saturating_duration_since(started));
        }
        self.state = next_state;
        if counts_as_working(next_state) {
            self.running_since = Some(now);
        }
    }

    /// Returns the current tracked execution state.
    pub const fn state(&self) -> AgentExecutionState {
        self.state
    }

    /// Returns active work duration at `now`, excluding approval wait intervals.
    pub fn elapsed(&self, now: Instant) -> Duration {
        match self.running_since {
            Some(started) => self
                .accumulated
                .saturating_add(now.saturating_duration_since(started)),
            None => self.accumulated,
        }
    }

    /// Returns `true` when elapsed time is paused waiting for the user.
    pub const fn is_waiting_for_user(&self) -> bool {
        matches!(self.state, AgentExecutionState::ToolPendingApproval)
    }
}

impl Default for ElapsedClock {
    fn default() -> Self {
        Self::new()
    }
}

const fn counts_as_working(state: AgentExecutionState) -> bool {
    state.is_active() && !matches!(state, AgentExecutionState::ToolPendingApproval)
}

/// Formats an elapsed [`Duration`] into a compact tabular clock string (`4.2s`, `1m 07s`, `1h 02m`).
pub fn format_elapsed(elapsed: Duration) -> String {
    let total_secs = elapsed.as_secs();
    if total_secs < 60 {
        let tenths = elapsed.subsec_millis() / 100;
        format!("{total_secs}.{tenths}s")
    } else if total_secs < 3600 {
        format!("{}m {:02}s", total_secs / 60, total_secs % 60)
    } else {
        let hours = total_secs / 3600;
        let mins = (total_secs % 3600) / 60;
        format!("{hours}h {mins:02}m")
    }
}

/// Compact elapsed-time display that reflects active, approval-paused, and settled states.
#[derive(IntoElement)]
pub struct ElapsedTimer {
    state: AgentExecutionState,
    elapsed: Duration,
    size: f32,
}

impl ElapsedTimer {
    /// Creates an elapsed timer badge for the given state and active duration.
    pub fn new(state: AgentExecutionState, elapsed: Duration) -> Self {
        Self {
            state,
            elapsed,
            size: 12.0,
        }
    }

    /// Sets the rendered visual size in pixels (clamped to `10.0..=28.0`).
    #[must_use]
    pub fn size(mut self, size: f32) -> Self {
        if size.is_finite() {
            self.size = size.clamp(10.0, 28.0);
        }
        self
    }
}

impl RenderOnce for ElapsedTimer {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let waiting = matches!(self.state, AgentExecutionState::ToolPendingApproval);
        let working = counts_as_working(self.state);
        let accent = agent_state_color(self.state, cx);
        let muted_fg = cx.theme().muted_foreground;
        let mono = cx.theme().mono_font_family.clone();
        let text_size = (self.size * 0.78).max(10.0);
        let icon_size = (self.size * 0.85).max(10.0);
        let label = format_elapsed(self.elapsed);
        let fg = if waiting || working { accent } else { muted_fg };

        h_flex()
            .gap_1()
            .items_center()
            .flex_shrink_0()
            .child(if working {
                pulse_dot(
                    "elapsed-timer-dot",
                    accent,
                    (self.size * 0.4).max(5.0),
                    true,
                )
                .into_any_element()
            } else {
                Icon::new(IconName::Clock)
                    .size(px(icon_size))
                    .text_color(fg)
                    .into_any_element()
            })
            .child(
                div()
                    .font_family(mono)
                    .text_size(px(text_size))
                    .font_weight(if waiting || working {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(fg)
                    .child(if waiting {
                        format!("{label} · paused")
                    } else {
                        label
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_clock_excludes_approval_wait_time() {
        let t0 = Instant::now();
        let mut clock = ElapsedClock::new();
        clock.start(AgentExecutionState::Thinking, t0);

        let t1 = t0 + Duration::from_secs(3);
        assert_eq!(clock.elapsed(t1), Duration::from_secs(3));

        clock.transition(AgentExecutionState::ToolPendingApproval, t1);
        assert!(clock.is_waiting_for_user());

        // User takes 12 seconds to approve; active elapsed must stay at 3s.
        let t2 = t1 + Duration::from_secs(12);
        assert_eq!(clock.elapsed(t2), Duration::from_secs(3));

        clock.transition(AgentExecutionState::ToolExecuting, t2);
        let t3 = t2 + Duration::from_secs(4);
        assert_eq!(clock.elapsed(t3), Duration::from_secs(7));

        clock.transition(AgentExecutionState::Completed, t3);
        let t4 = t3 + Duration::from_secs(20);
        assert_eq!(clock.elapsed(t4), Duration::from_secs(7));
    }

    #[test]
    fn formats_seconds_minutes_and_hours() {
        assert_eq!(format_elapsed(Duration::from_millis(4200)), "4.2s");
        assert_eq!(format_elapsed(Duration::from_secs(67)), "1m 07s");
        assert_eq!(format_elapsed(Duration::from_secs(3725)), "1h 02m");
    }
}
