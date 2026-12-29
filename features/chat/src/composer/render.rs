//! `RenderOnce` implementation and context usage meter for [`Composer`].
//!
//! Redesigned composer surface with mention chips, attachment chips with
//! previews, responsive wrapping, and search-result highlighting.

use super::{
    AttachmentKind, Composer, MentionResult, Submission,
    attachment_preview::attachment_chip,
    mention_chip::{mention_chip, render_mention_text},
};
use crate::model_picker::ModelPicker;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use openagent_protocol::ContextMetrics;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{
    ElapsedTimer, VerbCycler, VerbPack, composer_surface, elevated_shadow, format_tokens,
    tokens::{
        COMPOSER_MAX_HEIGHT, COMPOSER_MIN_HEIGHT, COMPOSER_PAD_BOTTOM, COMPOSER_PAD_LEFT,
        COMPOSER_PAD_RIGHT, COMPOSER_PAD_TOP, COMPOSER_RADIUS, MD as TokenMD,
    },
};

impl RenderOnce for Composer {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let surface = composer_surface(cx);
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let primary_hover = cx.theme().primary_hover;
        let danger = cx.theme().colors.danger;

        let is_active = self.agent.is_active();
        let can_send =
            !self.draft_text.trim().is_empty() || !self.attachments.is_empty() || is_active;
        let picker_open = self.picker.is_open();

        let picker_widget = ModelPicker::new(self.catalog, self.model.clone(), self.picker)
            .favorites(self.favorites)
            .now(self.now)
            .show_popover(false);
        let picker_widget = match self.on_toggle_picker {
            Some(cb) => picker_widget.on_toggle(move |w, cx| cb(w, cx)),
            None => picker_widget,
        };
        let picker_widget = match self.on_choose_model {
            Some(cb) => picker_widget.on_choose(move |sel, w, cx| cb(sel, w, cx)),
            None => picker_widget,
        };

        let on_submit = self.on_submit;
        let on_stop = self.on_stop;
        let on_attach = self.on_attach;
        let on_remove = self.on_remove_attachment;
        let on_remove_mention = self.on_remove_mention;
        let prompt_max_h = COMPOSER_MAX_HEIGHT - COMPOSER_PAD_TOP - COMPOSER_PAD_BOTTOM;
        let submission = Submission::new(
            self.draft_text.clone(),
            self.model,
            self.attachments.clone(),
        );

        v_flex()
            .w_full()
            .gap_2()
            .when(is_active || self.usage.is_some(), |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .px_0p5()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(h_flex().gap_2().items_center().when(is_active, |row| {
                            row.child(
                                VerbCycler::new(self.agent, self.elapsed)
                                    .pack(VerbPack::Coder)
                                    .seed(self.run_seed)
                                    .size(13.5),
                            )
                            .child(ElapsedTimer::new(self.agent, self.elapsed).size(12.0))
                        }))
                        .when_some(self.usage, |row, metrics| {
                            row.child(render_usage_pill(&metrics, cx))
                        }),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .rounded(COMPOSER_RADIUS)
                    .border_1()
                    .border_color(border)
                    .bg(surface)
                    .shadow(elevated_shadow(cx))
                    .overflow_hidden()
                    // Attachment chips row: responsive wrapping, overflow-safe.
                    .when(!self.attachments.is_empty(), |card| {
                        card.child(
                            h_flex()
                                .flex_wrap()
                                .gap_1p5()
                                .px(COMPOSER_PAD_LEFT)
                                .pt(COMPOSER_PAD_TOP)
                                .children(self.attachments.iter().map(|att| {
                                    let remove_cb = on_remove.clone();
                                    let id = ElementId::from(format!(
                                        "comp-att-{}",
                                        att.path().display()
                                    ));
                                    attachment_chip(id, att, cx, move |path, window, cx| {
                                        if let Some(cb) = &remove_cb {
                                            cb(path, window, cx);
                                        }
                                    })
                                })),
                        )
                    })
                    // Mention chips row: rendered beneath attachments when mentions exist.
                    .when(!self.mentions.is_empty(), |card| {
                        card.child(
                            h_flex()
                                .flex_wrap()
                                .gap_1p5()
                                .px(COMPOSER_PAD_LEFT)
                                .pb(px(4.))
                                .children(self.mentions.iter().map(|m| {
                                    let id = ElementId::from(format!("comp-mention-{}", m.id));
                                    let mention_id = m.id.clone();
                                    let cb = on_remove_mention.clone();
                                    mention_chip(id, m, cx, move |window, cx| {
                                        if let Some(handler) = &cb {
                                            handler(&mention_id, window, cx);
                                        }
                                    })
                                })),
                        )
                    })
                    .child(
                        div()
                            .id("composer-prompt-scroll")
                            .w_full()
                            .overflow_y_scroll()
                            .pl(COMPOSER_PAD_LEFT)
                            .pr(COMPOSER_PAD_RIGHT)
                            .pt(COMPOSER_PAD_TOP)
                            .pb(COMPOSER_PAD_BOTTOM)
                            .min_h(COMPOSER_MIN_HEIGHT)
                            .max_h(COMPOSER_MAX_HEIGHT)
                            .child(if let Some(input) = self.input {
                                Textarea::new(&input)
                                    .appearance(false)
                                    .w_full()
                                    // Bound the editor itself so it scrolls its own
                                    // content and keeps the caret in view instead
                                    // of growing past the composer and clipping.
                                    .max_h(prompt_max_h)
                                    .into_any_element()
                            } else {
                                div()
                                    .typography(TypeRole::Composer)
                                    .text_color(if self.draft_text.is_empty() {
                                        muted_fg
                                    } else {
                                        fg
                                    })
                                    .child(if self.draft_text.is_empty() {
                                        div()
                                            .typography(TypeRole::Composer)
                                            .text_color(muted_fg)
                                            .child("Ask anything about this codebase…".to_owned())
                                            .into_any_element()
                                    } else {
                                        render_draft_with_mentions(
                                            &self.draft_text,
                                            &self.mentions,
                                            cx,
                                        )
                                    })
                                    .into_any_element()
                            }),
                    )
                    .child(
                        h_flex()
                            .px(COMPOSER_PAD_RIGHT)
                            .pb(COMPOSER_PAD_BOTTOM)
                            .pt(px(4.))
                            .justify_between()
                            .items_center()
                            .child(h_flex().gap_1().items_center().when_some(
                                on_attach,
                                |row, cb| {
                                    row.child(
                                        div()
                                            .id("standalone-composer-attach")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(28.))
                                            .rounded(TokenMD)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(Icon::new(IconName::Plus).size(px(15.)))
                                            .on_click(move |_, window, cx| {
                                                cb(AttachmentKind::File, window, cx);
                                            }),
                                    )
                                },
                            ))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(picker_widget.render_trigger(cx))
                                    .child(
                                        div()
                                            .id("standalone-composer-submit")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(28.))
                                            .rounded(TokenMD)
                                            .bg(if is_active {
                                                danger
                                            } else if can_send {
                                                primary
                                            } else {
                                                muted
                                            })
                                            .text_color(if can_send {
                                                primary_fg
                                            } else {
                                                muted_fg
                                            })
                                            .when(can_send, |el| {
                                                el.hover(move |s| {
                                                    if is_active {
                                                        s.opacity(0.88)
                                                    } else {
                                                        s.bg(primary_hover)
                                                    }
                                                })
                                            })
                                            .child(
                                                Icon::new(if is_active {
                                                    IconName::SquareStop
                                                } else {
                                                    IconName::ArrowUp
                                                })
                                                .size(px(14.5)),
                                            )
                                            .on_click(move |_, window, cx| {
                                                if is_active {
                                                    if let Some(cb) = &on_stop {
                                                        cb(window, cx);
                                                    }
                                                } else if !submission.is_empty()
                                                    && let Some(cb) = &on_submit
                                                {
                                                    cb(submission.clone(), window, cx);
                                                }
                                            }),
                                    ),
                            ),
                    ),
            )
            .when(picker_open, |col| {
                col.child(picker_widget.render_popover(cx))
            })
    }
}

/// Renders draft text with inline `@` mention highlighting applied to matched
/// ranges of each mention result. Falls back to plain draft text when there
/// are no mentions.
fn render_draft_with_mentions(
    draft: &str,
    mentions: &[MentionResult],
    cx: &App,
) -> gpui_kit::AnyElement {
    if mentions.is_empty() {
        return div().child(draft.to_owned()).into_any_element();
    }

    let mut parts: Vec<gpui_kit::AnyElement> = Vec::new();
    let mut remaining: String = draft.to_owned();

    for mention in mentions {
        let name = mention.name.as_ref();
        if let Some(pos) = remaining.find(name) {
            let before = &remaining[..pos];
            if !before.is_empty() {
                parts.push(
                    div()
                        .typography(TypeRole::Composer)
                        .text_color(cx.theme().foreground)
                        .child(before.to_owned())
                        .into_any_element(),
                );
            }
            parts.push(render_mention_text(name, &mention.matched_ranges, cx).into_any_element());
            remaining.drain(..pos + name.len());
        } else {
            parts.push(
                div()
                    .typography(TypeRole::Composer)
                    .text_color(cx.theme().foreground)
                    .child(remaining.clone())
                    .into_any_element(),
            );
            remaining.clear();
            break;
        }
    }
    if !remaining.is_empty() {
        parts.push(
            div()
                .typography(TypeRole::Composer)
                .text_color(cx.theme().foreground)
                .child(remaining)
                .into_any_element(),
        );
    }

    h_flex()
        .gap_1()
        .items_center()
        .flex_wrap()
        .children(parts)
        .into_any_element()
}

fn render_usage_pill(metrics: &ContextMetrics, cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted;
    let muted_fg = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let info = cx.theme().colors.info;
    let warning = cx.theme().colors.warning;
    let danger = cx.theme().colors.danger;
    let mono = cx.theme().mono_font_family.clone();
    let util = metrics.utilization();
    let pct = (metrics.total_tokens().saturating_mul(100) / metrics.limit_tokens.max(1)).min(100);
    let accent = if pct >= 90 {
        danger
    } else if pct >= 65 {
        warning
    } else {
        info
    };

    h_flex()
        .px_2()
        .py_0p5()
        .gap_1p5()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(if pct >= 65 {
            accent.opacity(0.35)
        } else {
            border.opacity(0.75)
        })
        .bg(muted.opacity(0.45))
        .font_family(mono)
        .typography(TypeRole::ToolOutput)
        .text_color(if pct >= 65 { accent } else { muted_fg })
        .child(
            div()
                .w(px(36.))
                .h(px(3.5))
                .rounded_full()
                .bg(muted)
                .overflow_hidden()
                .child(div().h_full().rounded_full().bg(accent).w(relative(util))),
        )
        .child(format!(
            "{} / {} · {pct}%",
            format_tokens(metrics.total_tokens()),
            format_tokens(metrics.limit_tokens.max(1))
        ))
}
