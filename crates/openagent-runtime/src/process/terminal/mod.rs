//! PTY terminal emulation and input encoding (refactor-plan Phase 7).
//!
//! [`TerminalEmulator`] wraps a safe `vt100` parser in an explicit-size screen
//! model with a bounded raw byte log for diagnostics. Rendering and assertions
//! should use [`TerminalEmulator::snapshot`], which produces a
//! [`TerminalSnapshot`] from emulator cells rather than raw output bytes.
//!
//! # Scope
//!
//! Output emulation delegated to `vt100` covers cursor addressing and
//! movement, erase operations, line wrap, tab stops at fixed eight-column
//! intervals, UTF-8 and wide cells (including sequences split across reads),
//! SGR 16-color, 256-color, and truecolor attributes, alternate screen
//! enter/restore (`CSI ?1049h` / `CSI ?1049l`), bracketed paste mode, cursor
//! visibility, application cursor/keypad flags, title capture, and a bounded
//! scrollback buffer.
//!
//! Implemented in this module:
//!
//! - Bounded raw byte log with dropped-byte accounting.
//! - Bounded diagnostics for unsupported escape sequences, controls, and
//!   characters, plus title, bell, and resize-request callbacks.
//! - Cell-coordinate selection and copy with wide-character and trailing
//!   continuation-cell handling.
//! - Input encoding in [`encode_key`], [`encode_key_with_mode`],
//!   [`encode_paste`], and the [`TerminalEmulator`] methods that consult the
//!   current application-cursor and bracketed-paste modes.
//!
//! # Known `vt100` limitations
//!
//! These limitations are recorded in [`TerminalEmulator::SUPPORT_NOTES`]:
//!
//! - `DECAWM` (`CSI ?7h` / `CSI ?7l`) is not implemented by `vt100`. Line
//!   wrapping stays enabled and attempts to toggle it are recorded in
//!   diagnostics.
//! - Tab stops are fixed at eight-column intervals; custom tab stops are not
//!   implemented and are recorded as unsupported sequences.
//! - Resizing does not reflow wrapped lines. Rows are padded or truncated by
//!   `vt100`, and height changes may move rows between the screen and
//!   scrollback.
//! - `OSC 52` clipboard read/write requests are recorded and ignored instead
//!   of touching a host clipboard.
//! - Double-width characters that would straddle the right margin follow
//!   `vt100`'s tmux-like wrapping rather than xterm's triple-width cells.

use std::collections::VecDeque;
use std::fmt;
use std::num::NonZeroU16;

use vt100::{Callbacks, Color as VtColor, Parser, Screen};

/// Default terminal height in rows.
pub const DEFAULT_ROWS: u16 = 24;
/// Default terminal width in columns.
pub const DEFAULT_COLS: u16 = 80;
/// Default number of rows retained in scrollback.
pub const DEFAULT_SCROLLBACK_ROWS: usize = 1_000;
/// Default capacity in bytes of the bounded raw output log.
pub const DEFAULT_RAW_LOG_BYTES: usize = 64 * 1024;
/// Default maximum number of retained diagnostic entries.
pub const DEFAULT_DIAGNOSTICS_CAP: usize = 64;
/// Maximum number of characters retained in a captured title or icon name.
const MAX_TITLE_CHARS: usize = 256;
/// Maximum number of characters retained in one diagnostic entry.
const MAX_DIAGNOSTIC_CHARS: usize = 256;

mod callbacks;
mod emulator;
mod input;
mod types;

pub use emulator::TerminalEmulator;
pub use input::{KeyModifiers, TerminalKey, encode_key, encode_key_with_mode, encode_paste};
pub use types::{
    CellCoordinate, Selection, TerminalCell, TerminalColor, TerminalConfig, TerminalError,
    TerminalSnapshot,
};

#[cfg(test)]
mod tests;
