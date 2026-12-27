//! Mention chip and inline mention rendering for composer draft text.
//!
//! Displays `@` mention results as removable chips inside the composer prompt
//! area, with search-result highlighting applied to match ranges.

use super::{MentionCategory, MentionResult};
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::tokens::SM;

/// Renders a single removable mention chip inside the composer.
///
/// The chip shows the mention's icon, name, and category badge, with an `X`
/// remove action. Callers attach `.on_click` at the call site to wire removal.
pub fn mention_chip<T: Into<ElementId>, U: Fn(&mut Window, &mut App) + 'static>(
    id: T,
    result: &MentionResult,
    cx: &App,
    on_remove: U,
) -> impl IntoElement + use<T, U> {
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let danger = cx.theme().colors.danger;
    let hover_bg = cx.theme().list_hover;

    let icon_name = result.category.icon();
    let tone_color = match result.category {
        MentionCategory::File => cx.theme().colors.info,
        MentionCategory::Folder => cx.theme().colors.warning,
    };

    h_flex()
        .id(id)
        .gap(px(8.))
        .items_center()
        .px(px(8.))
        .py(px(6.))
        .rounded(SM)
        .border_1()
        .border_color(border)
        .bg(cx.theme().muted.opacity(0.5))
        .typography(TypeRole::Compact)
        .text_color(fg)
        .hover(move |s| s.bg(hover_bg))
        .child(Icon::new(icon_name).size(px(13.)).text_color(tone_color))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .font_weight(FontWeight::MEDIUM)
                .child(result.name.clone()),
        )
        .child(
            div()
                .px_0p5()
                .py_0p5()
                .rounded_full()
                .bg(border.opacity(0.5))
                .typography(TypeRole::Metadata)
                .text_color(muted_fg)
                .child(result.category.label()),
        )
        .child(
            div()
                .p_0p5()
                .rounded(px(4.))
                .text_color(muted_fg)
                .hover(move |s| s.text_color(danger).bg(danger.opacity(0.1)))
                .child(Icon::new(IconName::X).size(px(11.)))
                .id(ElementId::from(format!(
                    "comp-mention-remove-{}",
                    result.id
                )))
                .on_click(move |_, window, cx| {
                    on_remove(window, cx);
                }),
        )
}

/// Renders inline `@mention` text with search-result highlighting applied to
/// matched ranges within a mention name.
///
/// Used when a mention is inserted into the draft body as plain text; each
/// matched character range is rendered in a bold accent color while the rest
/// of the name uses the standard foreground color.
/// Splits `name` into `(is_matched, slice)` segments using character-index ranges.
/// Out-of-bounds, reversed, or overlapping ranges are clamped and merged safely.
fn split_mention_ranges<'a>(
    name: &'a str,
    matched_ranges: &[(usize, usize)],
) -> Vec<(bool, &'a str)> {
    let char_offsets: Vec<usize> = name
        .char_indices()
        .map(|(byte_idx, _)| byte_idx)
        .chain(std::iter::once(name.len()))
        .collect();
    let max_char = char_offsets.len().saturating_sub(1);

    let mut normalized: Vec<(usize, usize)> = matched_ranges
        .iter()
        .filter_map(|&(start, end)| {
            let s = start.min(max_char);
            let e = end.min(max_char);
            (s < e).then_some((s, e))
        })
        .collect();
    normalized.sort_unstable();

    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in normalized {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }

    let mut segments = Vec::new();
    let mut cursor = 0usize;
    for (start, end) in merged {
        if start > cursor {
            segments.push((false, &name[char_offsets[cursor]..char_offsets[start]]));
        }
        segments.push((true, &name[char_offsets[start]..char_offsets[end]]));
        cursor = end;
    }
    if cursor < max_char {
        segments.push((false, &name[char_offsets[cursor]..]));
    }
    segments
}

pub fn render_mention_text(
    name: &str,
    matched_ranges: &[(usize, usize)],
    cx: &App,
) -> impl IntoElement {
    let fg = cx.theme().foreground;
    let accent = cx.theme().colors.info;

    let parts: Vec<gpui_kit::AnyElement> = split_mention_ranges(name, matched_ranges)
        .into_iter()
        .map(|(matched, segment)| {
            if matched {
                div()
                    .typography(TypeRole::Compact)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(accent)
                    .child(segment.to_owned())
                    .into_any_element()
            } else {
                div()
                    .typography(TypeRole::Compact)
                    .text_color(fg)
                    .child(segment.to_owned())
                    .into_any_element()
            }
        })
        .collect();

    h_flex().gap(px(4.)).items_center().children(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_mention_ranges_handles_utf8_and_bad_bounds() {
        assert_eq!(
            split_mention_ranges("héllo.rs", &[(1, 3)]),
            vec![(false, "h"), (true, "él"), (false, "lo.rs")]
        );
        assert_eq!(
            split_mention_ranges("abcdef", &[(3, 5), (0, 2), (1, 4), (10, 20), (4, 2)]),
            vec![(true, "abcde"), (false, "f")]
        );
        assert_eq!(
            split_mention_ranges("", &[(0, 5)]),
            Vec::<(bool, &str)>::new()
        );
    }
}
