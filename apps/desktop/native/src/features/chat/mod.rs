//! Conversation feature.
//!
//! Owns one conversation: the transcript, the draft input, the active run, and
//! the streaming state machine. A single source of truth manages session state,
//! cancellation, and terminal results.

pub mod actions;
pub mod activity;
pub mod chat_view;
pub mod events;
pub mod markdown;
pub mod presentation;
pub mod session;
pub mod sources;
pub mod turn;

pub use actions::ChatActions;
pub use chat_view::{ApprovalPrompt, ApprovalResolved, ChatTarget, ChatView, OpenProviders};
pub use session::StopReason;
