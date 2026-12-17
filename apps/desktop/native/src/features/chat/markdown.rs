//! Shared Markdown presentation for conversation text.
//!
//! One style definition keeps every assistant response on the same type scale:
//! paragraph rhythm, document-style headings, scrollable tables, and code
//! blocks that carry the language and a copy action in their corner. The
//! parser and renderer stay with GPUI Kit's `TextView`; this module only
//! supplies the application's visual policy.

use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::{ActiveTheme as _, clipboard::Clipboard, h_flex, text::TextViewStyle};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, IntoElement, Overflow, StyleRefinement, Window, div, rems};

/// Tallest a fenced code block grows before it scrolls inside itself, in rem.
const CODE_BLOCK_MAX_HEIGHT_REMS: f32 = 22.;

/// The application's Markdown style for the current window scale.
pub fn style(window: &Window) -> TextViewStyle {
    let rem = window.rem_size();
    let mut code_block = StyleRefinement::default()
        .pt(rems(1.75).to_pixels(rem))
        .max_h(rems(CODE_BLOCK_MAX_HEIGHT_REMS).to_pixels(rem));
    code_block.overflow.y = Some(Overflow::Scroll);
    let mut table = StyleRefinement::default();
    table.overflow.x = Some(Overflow::Scroll);
    TextViewStyle::default()
        .paragraph_gap(rems(0.75))
        .heading_font_size(move |level, _| match level {
            1 => rems(1.5).to_pixels(rem),
            2 => rems(1.3).to_pixels(rem),
            3 => rems(1.125).to_pixels(rem),
            _ => rems(1.).to_pixels(rem),
        })
        .code_block(code_block)
        .table(table)
}

/// Language label plus copy action in the corner of every fenced code block.
pub fn code_block_actions()
-> impl Fn(&CodeBlock, &mut Window, &mut App) -> AnyElement + Send + Sync + 'static {
    |block, _window, cx| {
        let language = block.lang().filter(|language| !language.is_empty());
        h_flex()
            .gap_2()
            .items_center()
            .when_some(language, |row, language| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(language),
                )
            })
            .child(
                Clipboard::new("copy-code")
                    .label("Copy")
                    .tooltip("Copy code")
                    .accessibility_label("Copy code")
                    .value(block.code().to_string()),
            )
            .into_any_element()
    }
}
