//! Chat and Agent feature.
//!
//! Owns one conversation: the transcript, the draft input, the active run, and
//! the streaming state machine. Chat and Agent share the same owner so a single
//! source of truth manages session state, cancellation, and terminal results.

pub mod actions;
pub mod chat_view;
pub mod events;
pub mod session;

pub use actions::ChatActions;
pub use chat_view::{ChatTarget, ChatView, OpenProviders};
pub use session::StopReason;
