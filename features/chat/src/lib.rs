//! Chat canvas, centered welcome view, prompt composers, model picker,
//! approval cards, streaming Markdown, reasoning blocks, and dedicated
//! expandable tool execution cards.

mod approval_card;
mod chat_view;
mod composer;
mod composer_bar;
mod model_picker;
mod reasoning_block;
mod streaming_markdown;
mod tool_cards;

pub use approval_card::{ApprovalCard, ApprovalCardState, ApprovalRequest, Decision, Risk};
pub use chat_view::ChatWorkspaceView;
pub use composer::{AttachedFile, AttachmentKind, ChatComposer, Composer, Submission};
pub use model_picker::{ModelPicker, ModelPickerState, ModelSelection};
pub use reasoning_block::{ReasoningBlock, ReasoningStatus};
pub use streaming_markdown::{StreamingMarkdown, linkify_citations};
