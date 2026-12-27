//! Compact, OpenCode-inspired user message row with display-only attachment
//! chip extraction, responsive column clamping, selectable plain text, and
//! real clipboard copy actions.
//!
//! Adapted from the pinned `OpenCode` references:
//! - `session-view/src/user_parts.rs` (whisper chips, extension-preserving
//!   filename truncation, full-path tooltips)
//! - `session-view/src/user_quotes.rs` (compact 14 px file icon + gap layout)
//! - `cli-rs/crates/tui/src/routes/session/messages/user.rs` (compact raised
//!   body, separate attachment row, hover shift, selection-safe click guard)

use gpui_kit::base::{SelectableText, TextSelection};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::tokens::{
    HAIRLINE, ICON_XS, LG, SESSION_DEFAULT, SM, SPACE_MD, SPACE_SM, SPACE_XS, space,
};
use openagent_theme::{
    TypeRole, TypographyExt, file_icon_for, focus_ring, is_dark, user_bubble_surface,
};
use std::rc::Rc;

/// Prefix emitted by `ChatWorkspaceView::submit_draft` for attached file paths.
const ATTACHMENT_PREFIX: &str = "[Attached: ";
/// Separator used by `submit_draft` when joining multiple attachment paths.
const ATTACHMENT_SEPARATOR: &str = ", ";
/// Maximum width (logical px) a user bubble may occupy on wide monitors.
const USER_BUBBLE_MAX_CAP: f32 = 600.0;
/// Share of the resolved reading column allocated to the user bubble.
const USER_BUBBLE_RATIO: f32 = 0.85;
/// Narrowest column width below which the bubble uses the full column.
const USER_BUBBLE_MIN_FULL: f32 = 280.0;
/// Maximum displayed characters for an attachment chip filename before middle/stem truncation.
const ATTACHMENT_LABEL_MAX_CHARS: usize = 28;
/// Default resting opacity for the quiet copy action row beneath the bubble.
const ACTION_IDLE_OPACITY: f32 = 0.6;
/// Resting border opacity for unselected user bubbles.
const BUBBLE_BORDER_OPACITY: f32 = 0.5;
/// Chip background opacity against the bubble surface.
const CHIP_BG_OPACITY: f32 = 0.65;
/// Chip border opacity against the bubble surface.
const CHIP_BORDER_OPACITY: f32 = 0.7;

/// Callback invoked when the user clicks a message bubble to toggle selection.
pub type SelectMessageCallback = Rc<dyn Fn(&str, &mut gpui_kit::Window, &mut App)>;

/// Display properties for rendering a single user message row.
pub struct UserMessageProps<'a> {
    /// Stable message identifier used for `ElementId` keys.
    pub id: &'a str,
    /// Raw submitted message text (may end with a `[Attached: ...]` suffix).
    pub content: &'a str,
    /// Resolved reading column width in logical pixels.
    pub current_column: f32,
    /// Whether this message row is currently selected.
    pub is_selected: bool,
    /// Optional click handler to toggle selection on this row.
    pub on_select: Option<SelectMessageCallback>,
    /// Optional focus handle enabling keyboard `:focus-visible` styling on the bubble.
    pub focus_handle: Option<FocusHandle>,
}

/// Result of splitting a submitted user prompt into prose body and display-only attachments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUserMessage<'a> {
    /// Prompt prose with any valid trailing `[Attached: ...]` suffix removed.
    pub body: &'a str,
    /// Attachment paths extracted from the trailing `[Attached: ...]` suffix, if present.
    pub attachments: Vec<&'a str>,
}

/// Parses a trailing `[Attached: path1, path2]` suffix emitted by `submit_draft`
/// strictly for display without mutating stored message content.
///
/// Prose-internal brackets, single-newline mentions, text following the suffix,
/// and empty attachment lists are left untouched inside `body`.
#[must_use]
pub fn parse_user_message(raw: &str) -> ParsedUserMessage<'_> {
    let trimmed_end = raw.trim_end();
    if let Some(paths) = parse_standalone_attachments(trimmed_end) {
        return ParsedUserMessage {
            body: "",
            attachments: paths,
        };
    }

    for marker in ["\n\n[Attached: ", "\r\n\r\n[Attached: "] {
        if let Some((before, after)) = trimmed_end.rsplit_once(marker)
            && let Some(paths) = parse_attachment_inner(after)
        {
            return ParsedUserMessage {
                body: before,
                attachments: paths,
            };
        }
    }

    ParsedUserMessage {
        body: raw,
        attachments: Vec::new(),
    }
}

fn parse_standalone_attachments(trimmed_end: &str) -> Option<Vec<&str>> {
    let trimmed = trimmed_end.trim_start();
    let after = trimmed.strip_prefix(ATTACHMENT_PREFIX)?;
    parse_attachment_inner(after)
}

fn parse_attachment_inner(after_prefix: &str) -> Option<Vec<&str>> {
    let inner = after_prefix.strip_suffix(']')?;
    if inner.contains(']') || inner.contains('\n') || inner.contains('\r') {
        return None;
    }
    let paths: Vec<&str> = inner
        .split(ATTACHMENT_SEPARATOR)
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    if paths.is_empty() {
        return None;
    }
    Some(paths)
}

/// Computes the responsive maximum width for a user bubble inside `current_column`.
///
/// Stays compact for right-aligned asymmetry on `Focused` (488 px), caps at
/// 600 px on `Default` (744 px) and `Wide` (1000 px), and uses the full width on
/// ultra-narrow panes so text never clips or overflows.
#[must_use]
pub fn user_bubble_max_width(current_column: f32) -> f32 {
    if !current_column.is_finite() || current_column <= 0.0 {
        return (SESSION_DEFAULT * USER_BUBBLE_RATIO).min(USER_BUBBLE_MAX_CAP);
    }
    if current_column <= USER_BUBBLE_MIN_FULL {
        return current_column;
    }
    (current_column * USER_BUBBLE_RATIO)
        .min(USER_BUBBLE_MAX_CAP)
        .min(current_column)
}

/// Returns the display filename for an attachment path, truncating the stem with
/// an ellipsis while preserving the file extension when space permits.
///
/// Adapted from `OpenCode`'s `filename_truncated` in `session-view/src/user_parts.rs`.
#[must_use]
pub fn attachment_display_name(path: &str, max_chars: usize) -> String {
    let name = path
        .rsplit(['/', '\\'])
        .find(|segment| !segment.is_empty())
        .unwrap_or(path);
    if max_chars == 0 {
        return String::new();
    }
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        return name.to_owned();
    }
    if max_chars == 1 {
        return "…".to_owned();
    }

    let ext_start = chars
        .iter()
        .rposition(|&ch| ch == '.')
        .filter(|&idx| idx > 0);
    let ext_len = ext_start.map_or(0, |idx| chars.len() - idx);
    if ext_len > 0 && max_chars >= ext_len + 2 {
        let keep = max_chars - ext_len - 1;
        let mut out = String::with_capacity(name.len());
        out.extend(&chars[..keep]);
        out.push('…');
        out.extend(&chars[chars.len() - ext_len..]);
        out
    } else {
        let mut out = String::with_capacity(name.len());
        out.extend(&chars[..max_chars - 1]);
        out.push('…');
        out
    }
}

/// Renders a single right-aligned user message row with optional attachment chips,
/// selectable plain text, hover/focus-visible/selected states, and a clipboard copy action.
#[must_use]
pub fn render_user_message(props: UserMessageProps<'_>, cx: &App) -> AnyElement {
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let border_strong = cx.theme().colors.list_active_border;
    let ring = cx.theme().colors.ring;
    let selection_bg = cx.theme().colors.selection;
    let bubble_bg = user_bubble_surface(cx);
    let hover_bg = if is_dark(cx) {
        cx.theme().list_hover
    } else {
        bubble_bg
    };
    let chip_bg = cx.theme().background.opacity(CHIP_BG_OPACITY);
    let chip_border = border.opacity(CHIP_BORDER_OPACITY);
    let ring_shadows = focus_ring(cx);
    let bubble_border = if props.is_selected {
        ring
    } else {
        border.opacity(BUBBLE_BORDER_OPACITY)
    };
    let max_w = user_bubble_max_width(props.current_column);

    let msg_id = props.id.to_owned();
    let copy_value = props.content.to_owned();
    let parsed = parse_user_message(props.content);
    let has_body = !parsed.body.is_empty();
    let body_text = parsed.body.to_owned();
    let attachments: Vec<String> = parsed.attachments.into_iter().map(str::to_owned).collect();
    let has_attachments = !attachments.is_empty();
    let has_select = props.on_select.is_some();
    let select_id = msg_id.clone();

    let bubble = v_flex()
        .id(ElementId::from(format!("user-msg-card-{msg_id}")))
        .max_w(px(max_w))
        .min_w_0()
        .px(SPACE_MD)
        .py(SPACE_SM)
        .gap(SPACE_SM)
        .rounded(LG)
        .border(HAIRLINE)
        .border_color(bubble_border)
        .bg(bubble_bg)
        .when_some(props.focus_handle, |el, handle| el.track_focus(&handle))
        .hover(move |style| {
            let next_border = if props.is_selected {
                ring
            } else {
                border_strong
            };
            style.bg(hover_bg).border_color(next_border)
        })
        .focus_visible(move |style| style.border_color(ring).shadow(ring_shadows))
        .when(has_select, gpui_kit::Styled::cursor_pointer)
        .when_some(props.on_select, |el, on_select| {
            el.on_click(move |_, window, cx| {
                // Match OpenCode's TUI guard: finishing a text selection drag must not toggle row selection.
                if TextSelection::selected_text(window, cx).is_empty() {
                    on_select(&select_id, window, cx);
                }
            })
        })
        .when(has_body, |col| {
            col.child(
                div()
                    .min_w_0()
                    .typography(TypeRole::BodyLarge)
                    .text_color(fg)
                    .child(
                        SelectableText::new(
                            ElementId::from(format!("user-msg-text-{msg_id}")),
                            body_text,
                        )
                        .selection_color(selection_bg),
                    ),
            )
        })
        .when(has_attachments, |col| {
            col.child(render_attachment_chips(
                &msg_id,
                attachments,
                chip_bg,
                chip_border,
                muted_fg,
                cx,
            ))
        });

    let action_opacity = if props.is_selected {
        1.0
    } else {
        ACTION_IDLE_OPACITY
    };

    let actions = h_flex()
        .pr(SPACE_XS)
        .opacity(action_opacity)
        .hover(|style| style.opacity(1.0))
        .child(
            Clipboard::new(ElementId::from(format!("copy-user-{msg_id}")))
                .value(copy_value)
                .tooltip("Copy prompt"),
        );

    v_flex()
        .w_full()
        .min_w_0()
        .items_end()
        .gap(SPACE_XS)
        .child(bubble)
        .child(actions)
        .into_any_element()
}

fn render_attachment_chips(
    msg_id: &str,
    attachments: Vec<String>,
    chip_bg: gpui_kit::Hsla,
    chip_border: gpui_kit::Hsla,
    muted_fg: gpui_kit::Hsla,
    cx: &App,
) -> impl IntoElement {
    let chip_pad_y = space(0.5);
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .gap(SPACE_XS)
        .children(attachments.into_iter().enumerate().map(|(idx, path)| {
            let (icon_name, tone) = file_icon_for(&path);
            let icon_color = tone.color(cx);
            let display_name = attachment_display_name(&path, ATTACHMENT_LABEL_MAX_CHARS);
            let full_path: SharedString = path.into();
            h_flex()
                .id(ElementId::from(format!("user-attach-{msg_id}-{idx}")))
                .max_w_full()
                .min_w_0()
                .items_center()
                .gap(SPACE_XS)
                .px(SPACE_SM)
                .py(chip_pad_y)
                .rounded(SM)
                .border(HAIRLINE)
                .border_color(chip_border)
                .bg(chip_bg)
                .tooltip(move |window, cx| Tooltip::new(full_path.clone()).build(window, cx))
                .child(Icon::new(icon_name).size(ICON_XS).text_color(icon_color))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .typography(TypeRole::Metadata)
                        .text_color(muted_fg)
                        .child(display_name),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_theme::tokens::{SESSION_DEFAULT, SESSION_FOCUSED, SESSION_WIDE};

    #[test]
    fn parses_prose_only_without_attachments() {
        let parsed = parse_user_message("Fix the clippy warning in chat_view");
        assert_eq!(parsed.body, "Fix the clippy warning in chat_view");
        assert_eq!(parsed.attachments, [] as [&str; 0]);
    }

    #[test]
    fn parses_attachment_only_prompt() {
        let parsed = parse_user_message("[Attached: src/main.rs, Cargo.toml]");
        assert_eq!(parsed.body, "");
        assert_eq!(parsed.attachments, vec!["src/main.rs", "Cargo.toml"]);

        let padded = parse_user_message("  \n\n[Attached: README.md]  ");
        assert_eq!(padded.body, "");
        assert_eq!(padded.attachments, vec!["README.md"]);
    }

    #[test]
    fn parses_prose_plus_multiple_attachments() {
        let raw =
            "Review these changes\n\n[Attached: features/chat/src/lib.rs, C:\\My Files\\notes.md]";
        let parsed = parse_user_message(raw);
        assert_eq!(parsed.body, "Review these changes");
        assert_eq!(
            parsed.attachments,
            vec!["features/chat/src/lib.rs", "C:\\My Files\\notes.md"]
        );
    }

    #[test]
    fn preserves_multiline_prose_with_trailing_attachments() {
        let raw =
            "First paragraph\n\nSecond paragraph\n- bullet one\n- bullet two\n\n[Attached: a.rs]";
        let parsed = parse_user_message(raw);
        assert_eq!(
            parsed.body,
            "First paragraph\n\nSecond paragraph\n- bullet one\n- bullet two"
        );
        assert_eq!(parsed.attachments, vec!["a.rs"]);
    }

    #[test]
    fn handles_crlf_attachment_separator() {
        let raw = "Line 1\r\nLine 2\r\n\r\n[Attached: src/app.rs]";
        let parsed = parse_user_message(raw);
        assert_eq!(parsed.body, "Line 1\r\nLine 2");
        assert_eq!(parsed.attachments, vec!["src/app.rs"]);
    }

    #[test]
    fn ignores_bracket_text_that_is_not_a_trailing_attachment_suffix() {
        let mid = "[Attached: fake.rs] is mentioned first";
        assert_eq!(parse_user_message(mid).body, mid);
        assert_eq!(parse_user_message(mid).attachments, [] as [&str; 0]);

        let inline = "See [Attached: example.rs] for the format";
        assert_eq!(parse_user_message(inline).body, inline);
        assert_eq!(parse_user_message(inline).attachments, [] as [&str; 0]);

        let single_nl = "Example:\n[Attached: not_suffix.rs]";
        assert_eq!(parse_user_message(single_nl).body, single_nl);
        assert_eq!(parse_user_message(single_nl).attachments, [] as [&str; 0]);

        let followed = "Header\n\n[Attached: a.rs]\nMore text afterwards";
        assert_eq!(parse_user_message(followed).body, followed);
        assert_eq!(parse_user_message(followed).attachments, [] as [&str; 0]);

        let trailing_brackets = "Header\n\n[Attached: a.rs] and [other]";
        assert_eq!(
            parse_user_message(trailing_brackets).body,
            trailing_brackets
        );
        assert_eq!(
            parse_user_message(trailing_brackets).attachments,
            [] as [&str; 0]
        );

        let other_tag = "Header\n\n[note: keep me]";
        assert_eq!(parse_user_message(other_tag).body, other_tag);
        assert_eq!(parse_user_message(other_tag).attachments, [] as [&str; 0]);

        let empty_list = "Header\n\n[Attached:  ,  ]";
        assert_eq!(parse_user_message(empty_list).body, empty_list);
        assert_eq!(parse_user_message(empty_list).attachments, [] as [&str; 0]);
    }

    #[test]
    fn clamps_bubble_width_across_session_modes_and_narrow_panes() {
        let focused = user_bubble_max_width(SESSION_FOCUSED);
        assert!(focused < SESSION_FOCUSED);
        assert!((focused - 414.8).abs() < 0.01);

        let default = user_bubble_max_width(SESSION_DEFAULT);
        assert!((default - 600.0).abs() < 0.01);
        assert!(default <= SESSION_DEFAULT);

        let wide = user_bubble_max_width(SESSION_WIDE);
        assert!((wide - 600.0).abs() < 0.01);
        assert!(wide < SESSION_WIDE);

        let narrow = user_bubble_max_width(240.0);
        assert!((narrow - 240.0).abs() < 0.01);

        let invalid = user_bubble_max_width(f32::NAN);
        assert!((invalid - 600.0).abs() < 0.01);

        let zero = user_bubble_max_width(0.0);
        assert!((zero - 600.0).abs() < 0.01);
    }

    #[test]
    fn truncates_filenames_while_preserving_extensions() {
        assert_eq!(
            attachment_display_name("features/chat/src/mod.rs", 28),
            "mod.rs"
        );
        assert_eq!(
            attachment_display_name("C:\\repo\\crates\\protocol\\src\\settings.rs", 28),
            "settings.rs"
        );
        assert_eq!(attachment_display_name("src/components/", 28), "components");

        let truncated = attachment_display_name("src/very_long_component_filename_example.tsx", 20);
        assert_eq!(truncated.chars().count(), 20);
        assert!(
            std::path::Path::new(&truncated)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("tsx"))
        );
        assert!(truncated.contains('…'));

        assert_eq!(attachment_display_name(".gitignore", 6), ".giti…");
        assert_eq!(attachment_display_name("abcdef.rs", 1), "…");
        assert_eq!(attachment_display_name("abcdef.rs", 0), "");
    }
}
