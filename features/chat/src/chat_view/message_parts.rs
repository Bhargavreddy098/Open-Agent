//! Individual message row rendering dispatching user prompts to
//! [`super::user_message`], assistant Markdown to [`StreamingMarkdown`],
//! tool cards, reasoning blocks, notices, errors, and the layout-stable
//! streaming/action footer lane to [`super::streaming_presentation`].

use super::ChatWorkspaceView;
use super::streaming_presentation::{
    AssistantFooterInputs, FooterRenderParams, classify_notice, compute_assistant_footer_state,
    render_assistant_footer_slot, render_notice_callout, render_response_error,
    should_animate_row_reveal,
};
use super::user_message::{UserMessageProps, render_user_message};
use crate::reasoning_block::{ReasoningBlock, ReasoningStatus};
use crate::streaming_markdown::StreamingMarkdown;
use crate::tool_cards::render_tool_card;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, ElementId, IntoElement as _, ParentElement as _, Styled as _, Window,
};
use openagent_protocol::{AgentExecutionState, ChatMessage, MessageRole};
use openagent_theme::motion_fade_up;
use openagent_theme::tokens::SPACE_SM;
use std::rc::Rc;
use std::time::Instant;

impl ChatWorkspaceView {
    pub(super) fn render_message_row(
        &self,
        msg: &ChatMessage,
        message_index: usize,
        total_messages: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        if msg.role == MessageRole::User {
            return render_user_message(
                UserMessageProps {
                    id: msg.id.as_str(),
                    content: &msg.content,
                    current_column: self.current_column,
                    is_selected: false,
                    on_select: None,
                    focus_handle: None,
                },
                cx,
            );
        }

        let msg_id = msg.id.as_str().to_owned();
        let reason_key = format!("reason-{msg_id}");
        let reason_expanded = self.expanded_reasoning.contains(&reason_key);
        let weak_reason = cx.entity().downgrade();
        let weak_tool = cx.entity().downgrade();
        let on_retry_tool = self.on_retry_tool.clone();
        let notice_kind = classify_notice(msg);
        let is_notice = notice_kind.is_some();
        let has_content = !msg.content.trim().is_empty();
        let has_tools = !msg.tool_calls.is_empty();
        let footer_state = compute_assistant_footer_state(AssistantFooterInputs {
            is_notice,
            is_streaming: msg.is_streaming,
            has_content,
            has_model: msg.model.as_deref().is_some_and(|m| !m.trim().is_empty()),
            has_error: msg.error.is_some(),
        });
        let animate_reveal =
            should_animate_row_reveal(msg.is_streaming, message_index, total_messages);
        let on_toggle_tool = has_tools.then(|| {
            let wt = weak_tool;
            Rc::new(move |tid: &str, _: &mut Window, cx: &mut App| {
                if let Some(view) = wt.upgrade() {
                    let key = tid.to_owned();
                    view.update(cx, |this, cx| {
                        if !this.expanded_tools.remove(&key) {
                            this.expanded_tools.insert(key);
                        }
                        cx.notify();
                    });
                }
            })
        });

        let row = v_flex()
            .w_full()
            .min_w_0()
            .gap(SPACE_SM)
            .when_some(notice_kind.filter(|_| has_content), |col, kind| {
                col.child(render_notice_callout(&msg_id, &msg.content, kind, cx))
            })
            .when_some(msg.reasoning.clone(), |col, reasoning| {
                if reasoning.trim().is_empty() {
                    col
                } else {
                    let rk = reason_key.clone();
                    let is_thinking =
                        msg.is_streaming && self.execution_state == AgentExecutionState::Thinking;
                    let secs =
                        is_thinking.then(|| self.run_clock.elapsed(Instant::now()).as_secs());
                    let block =
                        ReasoningBlock::new(ElementId::from(format!("reason-{msg_id}")), reasoning)
                            .status(if is_thinking {
                                ReasoningStatus::Thinking
                            } else {
                                ReasoningStatus::Completed
                            })
                            .seconds(secs)
                            .expanded(reason_expanded)
                            .on_toggle(move |_, cx| {
                                if let Some(view) = weak_reason.upgrade() {
                                    view.update(cx, |this, cx| {
                                        if !this.expanded_reasoning.remove(&rk) {
                                            this.expanded_reasoning.insert(rk.clone());
                                        }
                                        cx.notify();
                                    });
                                }
                            });
                    col.child(block)
                }
            })
            .when_some(on_toggle_tool, |col, on_toggle_base| {
                col.child(
                    v_flex()
                        .w_full()
                        .gap_1p5()
                        .children(msg.tool_calls.iter().map(|tc| {
                            let expanded = self.expanded_tools.contains(tc.id.as_str());
                            render_tool_card(
                                tc,
                                expanded,
                                cx,
                                on_toggle_base.clone(),
                                on_retry_tool.clone(),
                            )
                        })),
                )
            })
            .when(!is_notice && has_content, |col| {
                let mut md = StreamingMarkdown::new(
                    ElementId::from(format!("md-{msg_id}")),
                    msg.content.clone(),
                )
                .streaming(msg.is_streaming);
                if let Some(cb) = self.on_cite.clone() {
                    md = md.on_cite(move |n, w, cx| cb(n, w, cx));
                }
                col.child(md)
            })
            .when_some(msg.error.as_deref(), |col, err| {
                col.child(render_response_error(
                    &msg_id,
                    err,
                    self.on_retry_tool.clone(),
                    cx,
                ))
            })
            .child(render_assistant_footer_slot(
                &FooterRenderParams {
                    msg_id: &msg_id,
                    content: &msg.content,
                    model: msg.model.as_deref(),
                    footer: footer_state,
                    execution_state: self.execution_state,
                    elapsed: self.run_clock.elapsed(Instant::now()),
                    run_seed: self.run_seed,
                },
                cx,
            ));

        if animate_reveal {
            motion_fade_up(format!("msg-reveal-{msg_id}"), 0, row).into_any_element()
        } else {
            row.into_any_element()
        }
    }
}
