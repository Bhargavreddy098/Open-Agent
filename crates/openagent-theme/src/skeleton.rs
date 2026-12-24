//! Theme-aware skeleton placeholders for messages, cards, lines, and blocks.
//!
//! Wraps [`gpui_kit::component::skeleton::Skeleton`] so pulse timing and palette
//! tokens stay aligned with the active light/dark theme.

use gpui_kit::component::skeleton::Skeleton as BaseSkeleton;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, px,
    relative,
};

use crate::motion_system::motion_loops_enabled;

/// Structural shape rendered while a [`Skeleton`] is loading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SkeletonShape {
    /// Assistant message placeholder with optional circular avatar and staggered lines.
    #[default]
    Message,
    /// Bordered card placeholder with a heading bar and body lines.
    Card,
    /// Compact stack of text lines.
    Lines,
    /// Solid rectangular media or code block placeholder.
    Block,
}

impl SkeletonShape {
    /// Parses a shape label such as `"message"`, `"card"`, `"lines"`, or `"block"`.
    pub fn from_label(label: &str) -> Self {
        match label.trim().to_ascii_lowercase().as_str() {
            "card" => Self::Card,
            "lines" | "line" | "text" => Self::Lines,
            "block" | "rect" | "code" => Self::Block,
            _ => Self::Message,
        }
    }
}

/// Returns staggered relative widths (`0.0..=1.0`) for placeholder text lines.
pub fn skeleton_line_width(index: usize, total: usize) -> f32 {
    const PATTERN: [f32; 5] = [0.92, 0.84, 0.62, 0.78, 0.48];
    if total <= 1 {
        return 0.72;
    }
    if index + 1 == total {
        return PATTERN[index % PATTERN.len()].min(0.62);
    }
    PATTERN[index % PATTERN.len()]
}

/// Loading placeholder wrapper that reveals its child once `loading` becomes `false`.
#[derive(IntoElement)]
pub struct Skeleton {
    lines: usize,
    avatar: bool,
    shape: SkeletonShape,
    loading: bool,
    child: Option<AnyElement>,
}

impl Skeleton {
    /// Creates a new loading skeleton defaulting to a 3-line message with an avatar.
    pub fn new() -> Self {
        Self {
            lines: 3,
            avatar: true,
            shape: SkeletonShape::Message,
            loading: true,
            child: None,
        }
    }

    /// Sets the number of text placeholder lines (clamped to at least 1).
    #[must_use]
    pub fn lines(mut self, lines: usize) -> Self {
        self.lines = lines.max(1);
        self
    }

    /// Sets whether a circular avatar placeholder is rendered for message/card shapes.
    #[must_use]
    pub fn avatar(mut self, avatar: bool) -> Self {
        self.avatar = avatar;
        self
    }

    /// Sets the placeholder [`SkeletonShape`].
    #[must_use]
    pub fn shape(mut self, shape: SkeletonShape) -> Self {
        self.shape = shape;
        self
    }

    /// Sets the placeholder shape from a string label (e.g. `"message"`).
    #[must_use]
    pub fn shape_name(mut self, name: &str) -> Self {
        self.shape = SkeletonShape::from_label(name);
        self
    }

    /// Controls whether the skeleton placeholder (`true`) or wrapped content (`false`) renders.
    #[must_use]
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Supplies the real element shown when `loading` is `false`.
    #[must_use]
    pub fn content(mut self, child: impl IntoElement) -> Self {
        self.child = Some(child.into_any_element());
        self
    }
}

impl Default for Skeleton {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for Skeleton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        if !self.loading {
            return self.child.unwrap_or_else(|| div().into_any_element());
        }

        let border = gpui_kit::component::ActiveTheme::theme(cx).border;
        let bg = gpui_kit::component::ActiveTheme::theme(cx).background;
        let line_count = self.lines.max(1);
        let animate = motion_loops_enabled();

        let line_stack = v_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .children((0..line_count).map(|idx| {
                let width = skeleton_line_width(idx, line_count);
                let secondary = idx + 1 == line_count;
                if animate {
                    let bar = BaseSkeleton::new()
                        .w(relative(width))
                        .h(px(10.))
                        .rounded(px(5.));
                    if secondary {
                        bar.secondary().into_any_element()
                    } else {
                        bar.into_any_element()
                    }
                } else {
                    div()
                        .w(relative(width))
                        .h(px(10.))
                        .rounded(px(5.))
                        .bg(if secondary {
                            border.opacity(0.7)
                        } else {
                            border
                        })
                        .into_any_element()
                }
            }));

        let avatar_box = |size: f32| -> AnyElement {
            if animate {
                BaseSkeleton::new()
                    .size(px(size))
                    .flex_shrink_0()
                    .rounded_full()
                    .into_any_element()
            } else {
                div()
                    .size(px(size))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(border)
                    .into_any_element()
            }
        };

        match self.shape {
            SkeletonShape::Message => h_flex()
                .w_full()
                .items_start()
                .gap_3()
                .when(self.avatar, |row| row.child(avatar_box(22.)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .pt_0p5()
                        .child(line_stack),
                )
                .into_any_element(),
            SkeletonShape::Card => v_flex()
                .w_full()
                .p_3()
                .gap_2p5()
                .rounded(px(10.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .when(self.avatar, |row| row.child(avatar_box(20.)))
                        .child(if animate {
                            BaseSkeleton::new()
                                .w(relative(0.38))
                                .h(px(12.))
                                .rounded(px(6.))
                                .into_any_element()
                        } else {
                            div()
                                .w(relative(0.38))
                                .h(px(12.))
                                .rounded(px(6.))
                                .bg(border)
                                .into_any_element()
                        }),
                )
                .child(line_stack)
                .into_any_element(),
            SkeletonShape::Lines => line_stack.into_any_element(),
            SkeletonShape::Block => {
                // Display-only pixel height for placeholder blocks.
                #[allow(clippy::cast_precision_loss)]
                let height = line_count as f32 * 24.0;
                if animate {
                    BaseSkeleton::new()
                        .w_full()
                        .h(px(height))
                        .rounded(px(8.))
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .h(px(height))
                        .rounded(px(8.))
                        .bg(border)
                        .into_any_element()
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shape_labels_and_defaults_to_message() {
        assert_eq!(SkeletonShape::from_label("message"), SkeletonShape::Message);
        assert_eq!(SkeletonShape::from_label("CARD"), SkeletonShape::Card);
        assert_eq!(SkeletonShape::from_label("lines"), SkeletonShape::Lines);
        assert_eq!(SkeletonShape::from_label("block"), SkeletonShape::Block);
        assert_eq!(SkeletonShape::from_label("unknown"), SkeletonShape::Message);
    }

    #[test]
    fn staggered_line_widths_keep_last_line_shorter() {
        let first = skeleton_line_width(0, 3);
        let middle = skeleton_line_width(1, 3);
        let last = skeleton_line_width(2, 3);
        assert!(first > last);
        assert!(middle > last);
        assert!(last > 0.0 && last <= 0.62);
    }
}
