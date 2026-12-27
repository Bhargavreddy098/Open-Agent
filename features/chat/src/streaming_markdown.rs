//! Editorial Markdown renderer with crisp typography, normalized LLM list
//! spacing, copyable code blocks, adaptive tables, timing metadata, and
//! interactive inline `[n]` citation pills.
//!
//! Note: Syntax highlighting in `gpui-kit`'s `TextView` is gated behind the
//! `tree-sitter` / `syntect` Cargo features, which are not enabled in this
//! workspace's `Cargo.toml`. Fenced code blocks therefore render cleanly in
//! monochrome IBM Plex Mono without a custom regex highlighter.

use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, Overflow, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled as _,
    Window, div, rems,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::tokens::{
    FULL, HAIRLINE, ICON_XS, MD, SM, SPACE_LG, SPACE_MD, SPACE_NONE, SPACE_SM, SPACE_XS, THICK, XS,
    space,
};
use openagent_theme::{code_well_surface, format_duration_ms};
use std::sync::Arc;

const CITE_SCHEME: &str = "cite:";
const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FenceState {
    Open,
    InFence { ch: u8, len: usize },
}

fn step_fence(state: FenceState, trimmed: &str) -> (FenceState, bool) {
    let bytes = trimmed.as_bytes();
    let Some(&mark) = bytes.first() else {
        return (state, matches!(state, FenceState::InFence { .. }));
    };
    let run = bytes.iter().take_while(|&&b| b == mark).count();
    match state {
        FenceState::InFence { ch, len } => {
            let closes =
                mark == ch && run >= len && bytes[run..].iter().all(u8::is_ascii_whitespace);
            let next = if closes { FenceState::Open } else { state };
            (next, true)
        }
        FenceState::Open => {
            if (mark == b'`' || mark == b'~')
                && run >= 3
                && (mark == b'~' || !bytes[run..].contains(&b'`'))
            {
                (FenceState::InFence { ch: mark, len: run }, true)
            } else {
                (FenceState::Open, false)
            }
        }
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = FNV1A_OFFSET_BASIS;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

/// Builds a unique, deterministic element ID for a fenced code block's copy control.
///
/// Prefers the block's Markdown source start offset so streaming appends keep
/// existing copy buttons' copied state intact; falls back to an FNV-1a hash of
/// the code text when no source span is recorded (e.g. HTML or synthetic blocks).
fn code_block_copy_id(view_id: &ElementId, span_start: Option<usize>, code: &str) -> ElementId {
    let key = match span_start {
        Some(start) => format!("{view_id}-copy-code-s{start}"),
        None => format!("{view_id}-copy-code-h{:016x}", fnv1a_64(code.as_bytes())),
    };
    ElementId::from(key)
}

fn is_list_item_line(trimmed: &str) -> bool {
    if trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
        || trimmed.starts_with("• ")
    {
        return true;
    }
    let digits_end = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits_end == 0 {
        return false;
    }
    let rest = &trimmed[digits_end..];
    rest.starts_with(". ") || rest.starts_with(") ")
}

fn is_non_prose_block_prefix(trimmed: &str) -> bool {
    trimmed.starts_with('#')
        || trimmed.starts_with('>')
        || trimmed.starts_with('|')
        || trimmed.starts_with("```")
        || trimmed.starts_with("~~~")
        || trimmed.starts_with("---")
        || trimmed.starts_with("***")
        || trimmed.starts_with("___")
}

/// Inserts a blank line before a Markdown list that immediately follows a
/// plain or bold label line (e.g. `**Tech stack**\n- Kotlin`), so `CommonMark`
/// parses it as a real list instead of literal `- ` prose. Skips fenced code blocks
/// using matched fence delimiter and run length per `CommonMark` 4.5.
pub fn normalize_markdown_lists(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    let mut fence = FenceState::Open;
    let mut prev_trimmed: Option<&str> = None;

    for (idx, line) in text.split('\n').enumerate() {
        let trimmed = line.trim_start();
        let (next_fence, is_fence_line) = step_fence(fence, trimmed);

        if idx > 0 {
            if fence == FenceState::Open
                && !is_fence_line
                && is_list_item_line(trimmed)
                && let Some(prev) = prev_trimmed
                && !prev.is_empty()
                && !is_list_item_line(prev)
                && !is_non_prose_block_prefix(prev)
            {
                out.push('\n');
            }
            out.push('\n');
        }

        fence = next_fence;
        out.push_str(line);
        prev_trimmed = Some(trimmed);
    }

    out
}

/// Rewrites inline numeric citations like `[1]` (outside fenced code blocks,
/// inline code spans, and existing Markdown links) into clickable `cite:n` links.
///
/// Returns `(rewritten_markdown, unique_citations_in_order)`.
pub fn linkify_citations(text: &str) -> (String, Vec<u32>) {
    let mut out = String::with_capacity(text.len());
    let mut citations = Vec::new();
    let mut fence = FenceState::Open;

    for (line_idx, line) in text.split('\n').enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        let (next_fence, is_fence_line) = step_fence(fence, trimmed);
        fence = next_fence;
        if is_fence_line {
            out.push_str(line);
            continue;
        }
        rewrite_line_citations(line, &mut out, &mut citations);
    }

    (out, citations)
}

fn rewrite_line_citations(line: &str, out: &mut String, citations: &mut Vec<u32>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut code_ticks = 0usize;

    while i < bytes.len() {
        let ch = bytes[i];
        if ch == b'`' {
            let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            if code_ticks == 0 {
                code_ticks = run;
            } else if run == code_ticks {
                code_ticks = 0;
            }
            for _ in 0..run {
                out.push('`');
            }
            i += run;
            continue;
        }
        if code_ticks == 0
            && ch == b'['
            && let Some((num, close_idx)) = parse_bracket_number(line, i)
        {
            let next_byte = bytes.get(close_idx + 1).copied();
            if next_byte != Some(b'(') && next_byte != Some(b':') && next_byte != Some(b'[') {
                if !citations.contains(&num) {
                    citations.push(num);
                }
                out.push('[');
                out.push_str(&num.to_string());
                out.push_str("](");
                out.push_str(CITE_SCHEME);
                out.push_str(&num.to_string());
                out.push(')');
                i = close_idx + 1;
                continue;
            }
        }
        if let Some(c) = line[i..].chars().next() {
            out.push(c);
            i += c.len_utf8();
        } else {
            break;
        }
    }
}

fn parse_bracket_number(line: &str, open_idx: usize) -> Option<(u32, usize)> {
    let rest = line.get(open_idx + 1..)?;
    let close_rel = rest.find(']')?;
    let inside = &rest[..close_rel];
    if inside.is_empty() || !inside.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = inside.parse::<u32>().ok()?;
    (num > 0).then_some((num, open_idx + 1 + close_rel))
}

fn parse_cite_uri(uri: &str) -> Option<u32> {
    uri.strip_prefix(CITE_SCHEME)?.parse::<u32>().ok()
}

type CiteCallback = Arc<dyn Fn(u32, &mut Window, &mut App) + Send + Sync>;

/// Rich Markdown view with clean assistant prose, adaptive tables, copyable
/// code wells, timing telemetry, and interactive citation callbacks.
#[derive(IntoElement)]
pub struct StreamingMarkdown {
    id: ElementId,
    text: SharedString,
    elapsed_ms: Option<u64>,
    first_token_ms: Option<u64>,
    streaming: bool,
    on_cite: Option<CiteCallback>,
}

impl StreamingMarkdown {
    /// Creates a new streaming Markdown renderer.
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            elapsed_ms: None,
            first_token_ms: None,
            streaming: false,
            on_cite: None,
        }
    }

    /// Supplies total elapsed milliseconds for the response.
    #[must_use]
    pub fn elapsed_ms(mut self, elapsed_ms: u64) -> Self {
        self.elapsed_ms = Some(elapsed_ms);
        self
    }

    /// Supplies time-to-first-token latency in milliseconds.
    #[must_use]
    pub fn first_token_ms(mut self, first_token_ms: u64) -> Self {
        self.first_token_ms = Some(first_token_ms);
        self
    }

    /// Controls whether newly streamed words fade in progressively.
    #[must_use]
    pub fn streaming(mut self, streaming: bool) -> Self {
        self.streaming = streaming;
        self
    }

    /// Registers a callback invoked when the user clicks an inline `[n]` citation.
    #[must_use]
    pub fn on_cite(
        mut self,
        handler: impl Fn(u32, &mut Window, &mut App) + Send + Sync + 'static,
    ) -> Self {
        self.on_cite = Some(Arc::new(handler));
        self
    }
}

impl RenderOnce for StreamingMarkdown {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let info = cx.theme().colors.info;
        let hover_bg = cx.theme().list_hover;
        let mono = cx.theme().mono_font_family.clone();
        let well_bg = code_well_surface(cx);
        let is_dark = cx.theme().mode.is_dark();

        let normalized = normalize_markdown_lists(self.text.as_ref());
        let (processed, citations) = linkify_citations(&normalized);
        let has_on_cite = self.on_cite.is_some();
        let on_cite_link = self.on_cite.clone();
        let view_id_for_actions = self.id.clone();

        let mut table_style = StyleRefinement::default()
            .typography(TypeRole::ChatMessage)
            .rounded(MD)
            .border_color(border);
        table_style.overflow.x = Some(Overflow::Scroll);
        table_style.min_size.width = Some(SPACE_NONE.into());

        let table_head_style = StyleRefinement::default()
            .bg(muted.opacity(0.65))
            .text_color(fg)
            .font_weight(FontWeight::SEMIBOLD)
            .border_b(HAIRLINE)
            .border_color(border);

        let table_cell_style = StyleRefinement::default().px(SPACE_MD).py(SPACE_SM);

        // Top padding clears the floating top_2() action pill (8 px offset + ~26 px pill height)
        // with 6 px breathing room so line 1 of code never overlaps the badge or Copy button.
        let mut code_block_style = StyleRefinement::default()
            .bg(well_bg)
            .border_color(border)
            .rounded(MD)
            .font_family(mono.clone())
            .typography(TypeRole::Code)
            .whitespace_nowrap()
            .pt(space(10.0))
            .pb(SPACE_MD)
            .px(SPACE_LG);
        code_block_style.overflow.x = Some(Overflow::Scroll);
        code_block_style.min_size.width = Some(SPACE_NONE.into());

        // Exact audited type-scale steps for headings (20 / 16 / 14 / 14 px).
        let md_style = TextViewStyle {
            paragraph_gap: rems(0.75),
            heading_base_font_size: openagent_theme::typography::BODY_LARGE.size,
            heading_font_size: Some(Arc::new(|level, _| match level {
                1 => openagent_theme::typography::HEADING.size,
                2 => openagent_theme::typography::TITLE.size,
                _ => openagent_theme::typography::BODY_LARGE.size,
            })),
            table: table_style,
            table_head: table_head_style,
            table_cell: table_cell_style,
            code_block: code_block_style,
            is_dark,
            ..Default::default()
        };

        let inline_code = StyleRefinement::default()
            .font_family(mono.clone())
            .typography(TypeRole::Code)
            .bg(muted.opacity(0.75))
            .rounded(SM)
            .px(SPACE_XS)
            .py(HAIRLINE);

        let list_marker = StyleRefinement::default()
            .typography(TypeRole::Compact)
            .text_color(muted_fg);

        let blockquote = StyleRefinement::default()
            .border_l(THICK)
            .border_color(border)
            .text_color(muted_fg)
            .pl(SPACE_MD)
            .py(SPACE_XS);

        let md_view = TextView::markdown(self.id.clone(), processed)
            .style(md_style)
            .selectable(true)
            .inline_code_style(inline_code)
            .list_style(list_marker)
            .blockquote_style(blockquote)
            .stream_fade(false)
            .code_block_actions(move |block, _, cx| {
                let code_text = block.code();
                let lang = block
                    .lang()
                    .map(|l| l.trim().to_owned())
                    .filter(|l| !l.is_empty());
                let has_lang = lang.is_some();
                let copy_id = code_block_copy_id(
                    &view_id_for_actions,
                    block.span.map(|s| s.start),
                    code_text.as_ref(),
                );
                let pill_bg = code_well_surface(cx);
                let pill_border = cx.theme().border;
                h_flex()
                    .gap(SPACE_XS)
                    .items_center()
                    .bg(pill_bg)
                    .rounded(MD)
                    .border(HAIRLINE)
                    .border_color(pill_border.opacity(0.55))
                    .pl(if has_lang { SPACE_SM } else { XS })
                    .pr(XS)
                    .py(XS)
                    .when_some(lang, |row, l| {
                        row.child(
                            div()
                                .typography(TypeRole::Metadata)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().muted_foreground)
                                .child(l),
                        )
                        .child(div().w(HAIRLINE).h(ICON_XS).bg(pill_border.opacity(0.6)))
                    })
                    .child(
                        Clipboard::new(copy_id)
                            .value(code_text)
                            .tooltip("Copy code"),
                    )
            })
            .when_some(on_cite_link, |view, cb| {
                let handler = cb;
                view.on_link_click(move |url, _, window, cx| {
                    if let Some(num) = parse_cite_uri(url.as_ref()) {
                        handler(num, window, cx);
                    }
                })
            });

        let show_footer = !self.streaming
            && (self.elapsed_ms.is_some()
                || self.first_token_ms.is_some()
                || (!citations.is_empty() && has_on_cite));

        v_flex()
            .w_full()
            .min_w_0()
            .gap(space(1.5))
            .typography(TypeRole::BodyLarge)
            .line_height(space(5.5))
            .text_color(fg)
            .child(md_view)
            .when(show_footer, |col| {
                let on_cite_chip = self.on_cite.clone();
                let id_prefix = self.id.clone();
                col.child(
                    h_flex()
                        .flex_wrap()
                        .pt(XS)
                        .gap(space(1.5))
                        .items_center()
                        .typography(TypeRole::ToolOutput)
                        .text_color(muted_fg)
                        .when_some(self.first_token_ms, |row, ttft| {
                            row.child(
                                div()
                                    .font_family(mono.clone())
                                    .child(format!("TTFT {}", format_duration_ms(ttft))),
                            )
                        })
                        .when(
                            self.first_token_ms.is_some() && self.elapsed_ms.is_some(),
                            |row| row.child("·"),
                        )
                        .when_some(self.elapsed_ms, |row, elapsed| {
                            row.child(
                                div()
                                    .font_family(mono.clone())
                                    .child(format_duration_ms(elapsed)),
                            )
                        })
                        .when(!citations.is_empty() && on_cite_chip.is_some(), |row| {
                            let cb = on_cite_chip.clone();
                            row.children(citations.into_iter().take(12).map(move |num| {
                                let handler = cb.clone();
                                div()
                                    .id(ElementId::from(format!("{id_prefix}-cite-{num}")))
                                    .px(space(1.5))
                                    .py(XS)
                                    .rounded(FULL)
                                    .border(HAIRLINE)
                                    .border_color(border)
                                    .bg(muted.opacity(0.6))
                                    .font_family(mono.clone())
                                    .typography(TypeRole::ToolOutput)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(info)
                                    .hover(move |s| s.bg(hover_bg).border_color(info.opacity(0.4)))
                                    .child(format!("[{num}]"))
                                    .on_click(move |_, window, cx| {
                                        if let Some(h) = &handler {
                                            h(num, window, cx);
                                        }
                                    })
                            }))
                        }),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_lists_immediately_after_labels() {
        let input = "**Tech stack**\n- Kotlin\n- Compose\n\n```md\nLabel\n- not a list\n```";
        let normalized = normalize_markdown_lists(input);
        assert!(normalized.contains("**Tech stack**\n\n- Kotlin\n- Compose"));
        assert!(normalized.contains("```md\nLabel\n- not a list\n```"));
    }

    #[test]
    fn normalizes_numbered_lists_without_splitting_existing_lists() {
        let input = "Steps:\n1. First\n2. Second\n- nested";
        let normalized = normalize_markdown_lists(input);
        assert_eq!(normalized, "Steps:\n\n1. First\n2. Second\n- nested");
    }

    #[test]
    fn keeps_mismatched_fence_closed_during_normalization() {
        let input = "```md\nLabel\n~~~\nStill inside\n- not a list\n```\nAfter\n- real item";
        let normalized = normalize_markdown_lists(input);
        assert!(normalized.contains("Still inside\n- not a list\n```"));
        assert!(normalized.contains("After\n\n- real item"));
    }

    #[test]
    fn preserves_blockquotes_and_tables_before_lists() {
        let input = "> Quoted note\n- item\n| a | b |\n| - | - |\n| 1 | 2 |\n- after";
        let normalized = normalize_markdown_lists(input);
        assert!(normalized.contains("> Quoted note\n- item"));
        assert!(normalized.contains("| 1 | 2 |\n- after"));
    }

    #[test]
    fn linkifies_plain_citations_and_ignores_code_and_links() {
        let input =
            "See [1] and [2], skip [1](https://example.com), `[3]`, and [TODO].\n```\n[4]\n```";
        let (rewritten, cites) = linkify_citations(input);
        assert_eq!(cites, vec![1, 2]);
        assert!(rewritten.contains("[1](cite:1)"));
        assert!(rewritten.contains("[2](cite:2)"));
        assert!(rewritten.contains("[1](https://example.com)"));
        assert!(rewritten.contains("`[3]`"));
        assert!(rewritten.contains("[TODO]"));
        assert!(rewritten.contains("\n[4]\n"));
    }

    #[test]
    fn linkify_respects_double_backticks_and_mismatched_fences() {
        let input = "Code ``[1]`` and real [2].\n```txt\n~~~\n[3]\n```\nOutside [4].";
        let (rewritten, cites) = linkify_citations(input);
        assert_eq!(cites, vec![2, 4]);
        assert!(rewritten.contains("``[1]``"));
        assert!(rewritten.contains("[2](cite:2)"));
        assert!(rewritten.contains("~~~\n[3]\n```"));
        assert!(rewritten.contains("[4](cite:4)"));
    }

    #[test]
    fn code_block_copy_ids_are_unique_and_deterministic() {
        let view_a = ElementId::from("md-msg-1");
        let view_b = ElementId::from("md-msg-2");

        let id1 = code_block_copy_id(&view_a, Some(10), "fn a() {}");
        let id2 = code_block_copy_id(&view_a, Some(48), "fn a() {}");
        let id3 = code_block_copy_id(&view_b, Some(10), "fn a() {}");
        assert_ne!(id1, id2);
        assert_ne!(id1, id3);
        assert_eq!(
            id1,
            code_block_copy_id(&view_a, Some(10), "fn a() { let x = 1; }")
        );

        let h1 = code_block_copy_id(&view_a, None, "let x = 1;");
        let h2 = code_block_copy_id(&view_a, None, "let x = 2;");
        assert_ne!(h1, h2);
        assert_eq!(h1, code_block_copy_id(&view_a, None, "let x = 1;"));
    }

    #[test]
    fn parses_cite_uri_scheme() {
        assert_eq!(parse_cite_uri("cite:12"), Some(12));
        assert_eq!(parse_cite_uri("https://example.com"), None);
        assert_eq!(parse_cite_uri("cite:abc"), None);
    }
}
