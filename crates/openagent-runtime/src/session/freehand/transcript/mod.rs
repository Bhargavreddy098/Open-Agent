//! Editable transcript storage, validation, repair, and initialization.

mod init;
mod io;
mod repair;
mod validate;

pub(crate) use init::{append_tool_message_with_outcome, initial_transcript};
#[cfg(test)]
pub(crate) use io::load_transcript;
pub(crate) use io::*;
#[cfg(test)]
pub(crate) use repair::RepairReport;
pub use repair::repair_dangling_tool_calls;
pub(crate) use repair::{repair_transcript_with_store, repair_untrusted_system_messages};
pub use validate::validate_transcript;
