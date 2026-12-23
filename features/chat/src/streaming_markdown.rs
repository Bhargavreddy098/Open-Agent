//! Streaming Markdown renderer with native GPUI fade-in, TTFT/elapsed timing
//! metadata, and interactive inline `[n]` citation links.

use gpui_kit::component::text::TextView;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use openagent_theme::format_duration_ms;
use std::sync::Arc;

const CITE_SCHEME: &str = "cite:";

/// Rewrites inline numeric citations like `[1]` (outside fenced code blocks,
/// inline code spans, and existing Markdown links) into clickable `cite:n` links.
///
/// Returns `(rewritten_markdown, unique_citations_in_order)`.
pub fn linkify_citations(text: &str) -> (String, Vec<u32>) {
    let mut out = String::with_capacity(text.len());
    let mut citations = Vec::new();
    let mut in_fence = false;

    for (line_idx, line) in text.split('\n').enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            out.push_str(line);
            continue;
        }
        if in_fence {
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
    let mut in_code = false;

    while i < bytes.len() {
        let ch = bytes[i];
        if ch == b'`' {
            in_code = !in_code;
            out.push('`');
            i += 1;
            continue;
        }
        if !in_code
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

/// Rich Markdown view with streaming chunk fade, timing telemetry, and citation callbacks.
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
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let info = cx.theme().colors.info;
        let hover_bg = cx.theme().list_hover;
        let mono = cx.theme().mono_font_family.clone();

        let (processed, citations) = linkify_citations(self.text.as_ref());
        let has_on_cite = self.on_cite.is_some();
        let on_cite_link = self.on_cite.clone();
        let md_view = TextView::markdown(self.id.clone(), processed)
            .stream_fade(self.streaming)
            .when_some(on_cite_link, |view, cb| {
                let handler = cb;
                view.on_link_click(move |url, _, window, cx| {
                    if let Some(num) = parse_cite_uri(url.as_ref()) {
                        handler(num, window, cx);
                    }
                })
            });

        let show_footer = self.elapsed_ms.is_some()
            || self.first_token_ms.is_some()
            || (!citations.is_empty() && has_on_cite);

        v_flex()
            .w_full()
            .gap_1p5()
            .child(md_view)
            .when(show_footer, |col| {
                let on_cite_chip = self.on_cite.clone();
                let id_prefix = self.id.clone();
                col.child(
                    h_flex()
                        .flex_wrap()
                        .gap_1p5()
                        .items_center()
                        .text_size(px(10.5))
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
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(border)
                                    .bg(muted)
                                    .font_family(mono.clone())
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(info)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(hover_bg))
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
    fn parses_cite_uri_scheme() {
        assert_eq!(parse_cite_uri("cite:12"), Some(12));
        assert_eq!(parse_cite_uri("https://example.com"), None);
        assert_eq!(parse_cite_uri("cite:abc"), None);
    }
}
