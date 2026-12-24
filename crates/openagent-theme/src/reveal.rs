//! Append-only progressive text reveal primitive with soft tail fade.

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, px,
};
use std::time::{Duration, Instant};

use crate::motion_system::{motion_duration, motion_is_off};

/// Duration over which a newly appended chunk fades from translucent to solid.
pub const REVEAL_CHUNK_FADE: Duration = Duration::from_millis(260);

/// Retains append-only arrival timestamps so freshly appended text fades smoothly
/// while older settled text stays crisp at full opacity.
#[derive(Clone, Debug)]
pub struct TextRevealState {
    settled_len: usize,
    last_text_len: usize,
    last_text_head: String,
    chunk_started_at: Option<Instant>,
}

impl TextRevealState {
    /// Creates an empty reveal state.
    pub fn new() -> Self {
        Self {
            settled_len: 0,
            last_text_len: 0,
            last_text_head: String::new(),
            chunk_started_at: None,
        }
    }

    /// Synchronizes reveal tracking with the latest append-only `text` at `now`.
    ///
    /// If `text` replaces rather than extends the prior prefix, the cursor resets
    /// immediately so the replacement displays without an awkward partial fade.
    pub fn sync(&mut self, text: &str, now: Instant, ended: bool) {
        if ended {
            self.settled_len = text.len();
            self.last_text_len = text.len();
            self.last_text_head = snapshot_head(text);
            self.chunk_started_at = None;
            return;
        }

        let is_reset = text.len() < self.last_text_len || !matches_head(text, &self.last_text_head);
        if is_reset {
            self.settled_len = text.len();
            self.last_text_len = text.len();
            self.last_text_head = snapshot_head(text);
            self.chunk_started_at = None;
            return;
        }

        let fade = motion_duration(REVEAL_CHUNK_FADE);
        if fade.is_zero() {
            self.settled_len = text.len();
            self.last_text_len = text.len();
            self.last_text_head = snapshot_head(text);
            self.chunk_started_at = None;
            return;
        }

        if let Some(started) = self.chunk_started_at
            && now.saturating_duration_since(started) >= fade
        {
            self.settled_len = self.last_text_len;
            self.chunk_started_at = None;
        }

        if text.len() > self.last_text_len {
            if self.chunk_started_at.is_none() {
                self.settled_len = self.last_text_len;
                self.chunk_started_at = Some(now);
            }
            self.last_text_len = text.len();
            self.last_text_head = snapshot_head(text);
        }
    }

    /// Computes `(settled_prefix, fading_tail, tail_opacity)` for `text` at `now`.
    pub fn split<'a>(&self, text: &'a str, now: Instant, ended: bool) -> (&'a str, &'a str, f32) {
        if ended {
            return (text, "", 1.0);
        }
        let split_at = clamp_char_boundary(text, self.settled_len.min(text.len()));
        let (settled, tail) = text.split_at(split_at);
        if tail.is_empty() {
            return (settled, "", 1.0);
        }
        let opacity = self.chunk_started_at.map_or(1.0, |started| {
            let elapsed = now.saturating_duration_since(started).as_secs_f32();
            let total = motion_duration(REVEAL_CHUNK_FADE).as_secs_f32().max(0.001);
            let t = (elapsed / total).clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            0.25 + 0.75 * eased
        });
        (settled, tail, opacity)
    }
}

impl Default for TextRevealState {
    fn default() -> Self {
        Self::new()
    }
}

fn snapshot_head(text: &str) -> String {
    text.chars().take(24).collect()
}

fn matches_head(text: &str, head: &str) -> bool {
    head.is_empty() || text.starts_with(head)
}

fn clamp_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Renders append-only streaming text with a fading tail and optional streaming cursor.
#[derive(IntoElement)]
pub struct TextReveal {
    text: SharedString,
    settled_len: usize,
    tail_opacity: f32,
    ended: bool,
    show_cursor: bool,
}

impl TextReveal {
    /// Creates a `TextReveal` from the text received so far, current timestamp, and completion flag.
    pub fn new(text: impl Into<SharedString>, now: Instant, ended: bool) -> Self {
        let shared = text.into();
        let len = shared.len();
        let _ = now;
        Self {
            text: shared,
            settled_len: len,
            tail_opacity: 1.0,
            ended,
            show_cursor: !ended,
        }
    }

    /// Creates a `TextReveal` driven by a retained [`TextRevealState`].
    pub fn with_state(
        text: impl Into<SharedString>,
        state: &TextRevealState,
        now: Instant,
        ended: bool,
    ) -> Self {
        let shared = text.into();
        let (settled, _, tail_opacity) = state.split(shared.as_ref(), now, ended);
        Self {
            settled_len: settled.len(),
            text: shared,
            tail_opacity,
            ended,
            show_cursor: !ended,
        }
    }

    /// Controls whether the subtle trailing caret displays while streaming.
    #[must_use]
    pub fn show_cursor(mut self, show: bool) -> Self {
        self.show_cursor = show;
        self
    }
}

impl RenderOnce for TextReveal {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let accent = cx.theme().colors.info;
        let reduce_motion = cx.reduce_motion() || motion_is_off();
        let raw = self.text.as_ref();
        let split_at = clamp_char_boundary(raw, self.settled_len.min(raw.len()));
        let (settled, tail) = raw.split_at(split_at);
        let effective_opacity = if self.ended || reduce_motion {
            1.0
        } else {
            self.tail_opacity.clamp(0.15, 1.0)
        };

        h_flex()
            .flex_wrap()
            .items_baseline()
            .min_w_0()
            .text_color(fg)
            .when(!settled.is_empty(), |el| {
                el.child(div().child(settled.to_owned()))
            })
            .when(!tail.is_empty(), |el| {
                el.child(div().opacity(effective_opacity).child(tail.to_owned()))
            })
            .when(!self.ended && self.show_cursor, |el| {
                el.child(
                    div()
                        .ml(px(2.))
                        .w(px(2.))
                        .h(px(13.))
                        .rounded_full()
                        .bg(accent),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_only_updates_fade_tail_then_settle() {
        let t0 = Instant::now();
        let mut state = TextRevealState::new();
        state.sync("Hello", t0, false);
        let (settled, tail, _) = state.split("Hello", t0, false);
        assert_eq!(settled, "");
        assert_eq!(tail, "Hello");

        let t1 = t0 + REVEAL_CHUNK_FADE + Duration::from_millis(20);
        state.sync("Hello world", t1, false);
        let (settled, tail, opacity) = state.split("Hello world", t1, false);
        assert_eq!(settled, "Hello");
        assert_eq!(tail, " world");
        assert!(opacity < 0.5);

        let t2 = t1 + REVEAL_CHUNK_FADE;
        let (_, _, opacity_done) = state.split("Hello world", t2, false);
        assert!(opacity_done > 0.99);

        state.sync("Hello world", t2, true);
        let (settled_end, tail_end, opacity_end) = state.split("Hello world", t2, true);
        assert_eq!(settled_end, "Hello world");
        assert_eq!(tail_end, "");
        assert!((opacity_end - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn replacement_text_resets_without_stale_slice() {
        let t0 = Instant::now();
        let mut state = TextRevealState::new();
        state.sync("A very long initial sentence", t0, false);
        let t1 = t0 + Duration::from_millis(50);
        state.sync("Short", t1, false);
        let (settled, tail, _) = state.split("Short", t1, false);
        assert_eq!(settled, "Short");
        assert_eq!(tail, "");
    }
}
