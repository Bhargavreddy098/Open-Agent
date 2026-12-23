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

/// Invalid terminal configuration or resize request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalError {
    /// Rows or columns were zero. `vt100` requires non-zero dimensions.
    ZeroDimension {
        /// Requested row count.
        rows: u16,
        /// Requested column count.
        cols: u16,
    },
}

impl fmt::Display for TerminalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroDimension { rows, cols } => {
                write!(
                    f,
                    "terminal dimensions must be non-zero (got {rows} rows x {cols} cols)"
                )
            }
        }
    }
}

impl std::error::Error for TerminalError {}

/// Configuration for a [`TerminalEmulator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalConfig {
    /// Visible screen height in rows. Must be non-zero.
    pub rows: u16,
    /// Visible screen width in columns. Must be non-zero.
    pub cols: u16,
    /// Maximum scrollback rows retained by the emulator.
    pub scrollback_rows: usize,
    /// Maximum raw bytes retained in the diagnostic log. `0` disables it.
    pub raw_log_cap: usize,
    /// Maximum diagnostic entries retained. `0` disables storage while still
    /// counting dropped diagnostics.
    pub diagnostics_cap: usize,
}

impl TerminalConfig {
    /// Creates a configuration with the given explicit screen size and
    /// default scrollback and diagnostic bounds.
    #[must_use]
    pub const fn new(rows: u16, cols: u16) -> Self {
        Self {
            rows,
            cols,
            scrollback_rows: DEFAULT_SCROLLBACK_ROWS,
            raw_log_cap: DEFAULT_RAW_LOG_BYTES,
            diagnostics_cap: DEFAULT_DIAGNOSTICS_CAP,
        }
    }
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self::new(DEFAULT_ROWS, DEFAULT_COLS)
    }
}

/// Terminal color in a cell snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminalColor {
    /// The terminal's default foreground or background color.
    #[default]
    Default,
    /// An indexed palette color (0..=15 for SGR 16-color, 0..=255 for
    /// 256-color SGR).
    Indexed(u8),
    /// A 24-bit truecolor value.
    Rgb {
        /// Red channel.
        red: u8,
        /// Green channel.
        green: u8,
        /// Blue channel.
        blue: u8,
    },
}

/// Snapshot of a single terminal cell rendered from emulator state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalCell {
    /// Cell text. Blank cells contain a single space; trailing cells of a wide
    /// character contain an empty string and set [`Self::wide_continuation`].
    pub symbol: String,
    /// Foreground color.
    pub fg: TerminalColor,
    /// Background color.
    pub bg: TerminalColor,
    /// Bold intensity attribute.
    pub bold: bool,
    /// Dim intensity attribute.
    pub dim: bool,
    /// Italic attribute.
    pub italic: bool,
    /// Underline attribute.
    pub underline: bool,
    /// Inverse video attribute.
    pub inverse: bool,
    /// True when this cell starts a double-width character.
    pub wide: bool,
    /// True when this cell is the trailing half of a wide character.
    pub wide_continuation: bool,
}

impl TerminalCell {
    fn blank() -> Self {
        Self {
            symbol: String::from(" "),
            fg: TerminalColor::Default,
            bg: TerminalColor::Default,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            inverse: false,
            wide: false,
            wide_continuation: false,
        }
    }
}

/// Zero-based cursor or cell coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellCoordinate {
    /// Row index from the top of the visible screen.
    pub row: u16,
    /// Column index from the left of the visible screen.
    pub col: u16,
}

impl CellCoordinate {
    /// Creates a zero-based cell coordinate.
    #[must_use]
    pub const fn new(row: u16, col: u16) -> Self {
        Self { row, col }
    }
}

/// Inclusive cell-coordinate selection. `anchor` and `focus` may be in any
/// order; [`Self::normalized`] orders them in reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    /// Fixed end of the selection.
    pub anchor: CellCoordinate,
    /// Moving end of the selection.
    pub focus: CellCoordinate,
}

impl Selection {
    /// Creates a selection between two cell coordinates.
    #[must_use]
    pub const fn new(anchor: CellCoordinate, focus: CellCoordinate) -> Self {
        Self { anchor, focus }
    }

    /// Returns `(start, end)` ordered from top-left to bottom-right.
    #[must_use]
    pub const fn normalized(self) -> (CellCoordinate, CellCoordinate) {
        let anchor_before_focus = self.anchor.row < self.focus.row
            || (self.anchor.row == self.focus.row && self.anchor.col <= self.focus.col);
        if anchor_before_focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }
}

/// Immutable render-ready snapshot of the visible terminal screen.
///
/// `lines` contains one full-width text line per row (wide continuation cells
/// contribute no character), and `cells` contains the styled cell grid used to
/// render colors and attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSnapshot {
    /// Visible row count.
    pub rows: u16,
    /// Visible column count.
    pub cols: u16,
    /// Cursor position. `col` may equal `cols` while a wrap is pending, which
    /// matches `vt100`'s deferred-wrap representation.
    pub cursor: CellCoordinate,
    /// Whether the cursor should be drawn (`false` after `CSI ?25l`).
    pub cursor_visible: bool,
    /// Whether the alternate screen is active.
    pub alternate_screen: bool,
    /// Whether application cursor key encoding is active (`CSI ?1h`).
    pub application_cursor: bool,
    /// Whether application keypad mode is active (`ESC =`).
    pub application_keypad: bool,
    /// Whether bracketed paste mode is active (`CSI ?2004h`).
    pub bracketed_paste: bool,
    /// Current window title captured from `OSC 0` / `OSC 2`, if any.
    pub title: Option<String>,
    /// Styled cell grid indexed as `cells[row][col]`.
    pub cells: Vec<Vec<TerminalCell>>,
    /// Full-width plain text for each visible row.
    pub lines: Vec<String>,
    /// Number of rows currently retained in scrollback.
    pub scrollback_len: usize,
    /// Configured scrollback capacity in rows.
    pub scrollback_capacity: usize,
    /// Raw bytes dropped from the bounded log since creation.
    pub raw_bytes_dropped: u64,
    /// Unsupported sequences or controls observed since creation.
    pub unsupported_sequences: u64,
}

impl TerminalSnapshot {
    /// Returns the styled cell at `(row, col)`, or `None` when out of bounds.
    #[must_use]
    pub fn cell(&self, row: u16, col: u16) -> Option<&TerminalCell> {
        self.cells
            .get(usize::from(row))
            .and_then(|cells| cells.get(usize::from(col)))
    }

    /// Returns the full-width text line at `row`, or `None` when out of
    /// bounds.
    #[must_use]
    pub fn line(&self, row: u16) -> Option<&str> {
        self.lines.get(usize::from(row)).map(String::as_str)
    }

    /// Returns the visible grid as newline-separated full-width lines.
    #[must_use]
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

/// Keyboard key for input encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalKey {
    /// Printable or control character. With [`KeyModifiers::ctrl`], ASCII
    /// letters map to their control bytes (`Ctrl-C` becomes `0x03`).
    Char(char),
    /// Enter / Return (`\r`).
    Enter,
    /// Backspace (`0x7f`, or `0x08` with Ctrl).
    Backspace,
    /// Tab (`\t`, or `CSI Z` with Shift).
    Tab,
    /// Reverse tab (`CSI Z`, what Shift+Tab sends).
    BackTab,
    /// Escape (`0x1b`).
    Escape,
    /// Up arrow.
    ArrowUp,
    /// Down arrow.
    ArrowDown,
    /// Left arrow.
    ArrowLeft,
    /// Right arrow.
    ArrowRight,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Up key.
    PageUp,
    /// Page Down key.
    PageDown,
    /// Insert key.
    Insert,
    /// Delete key.
    Delete,
    /// Function key F1 through F12. Values outside `1..=12` encode to no
    /// bytes.
    Function(u8),
}

/// Keyboard modifier state for [`encode_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyModifiers {
    /// Shift modifier.
    pub shift: bool,
    /// Alt/Meta modifier.
    pub alt: bool,
    /// Ctrl/Control modifier.
    pub ctrl: bool,
}

impl KeyModifiers {
    /// No modifiers.
    pub const NONE: Self = Self {
        shift: false,
        alt: false,
        ctrl: false,
    };
    /// Shift only.
    pub const SHIFT: Self = Self {
        shift: true,
        alt: false,
        ctrl: false,
    };
    /// Alt only.
    pub const ALT: Self = Self {
        shift: false,
        alt: true,
        ctrl: false,
    };
    /// Ctrl only.
    pub const CTRL: Self = Self {
        shift: false,
        alt: false,
        ctrl: true,
    };

    /// Returns the xterm CSI modifier parameter in `1..=8`.
    const fn parameter(self) -> u8 {
        let mut value = 1_u8;
        if self.shift {
            value += 1;
        }
        if self.alt {
            value += 2;
        }
        if self.ctrl {
            value += 4;
        }
        value
    }
}

/// Encodes a key using normal cursor-key mode and no active terminal modes.
///
/// Arrow, Home, and End keys use `CSI` (`ESC [`); with modifiers they use the
/// xterm `CSI 1 ; modifier final` form. F1-F4 use `SS3` (`ESC O`) when
/// unmodified and `CSI 1 ; modifier final` with modifiers. F5-F12 and tilde
/// keys use `CSI code ~` or `CSI code ; modifier ~`.
#[must_use]
pub fn encode_key(key: TerminalKey, modifiers: KeyModifiers) -> Vec<u8> {
    encode_key_with_mode(key, modifiers, false)
}

/// Encodes a key, choosing `CSI` or `SS3` cursor sequences from
/// `application_cursor` (the terminal's `DECCKM` / `CSI ?1` mode).
#[must_use]
pub fn encode_key_with_mode(
    key: TerminalKey,
    modifiers: KeyModifiers,
    application_cursor: bool,
) -> Vec<u8> {
    match key {
        TerminalKey::Char(character) => encode_char(character, modifiers),
        TerminalKey::Enter
        | TerminalKey::Backspace
        | TerminalKey::Tab
        | TerminalKey::BackTab
        | TerminalKey::Escape => encode_editing_key(key, modifiers),
        TerminalKey::ArrowUp
        | TerminalKey::ArrowDown
        | TerminalKey::ArrowLeft
        | TerminalKey::ArrowRight
        | TerminalKey::Home
        | TerminalKey::End => encode_cursor_key(key, modifiers, application_cursor),
        TerminalKey::PageUp | TerminalKey::PageDown | TerminalKey::Insert | TerminalKey::Delete => {
            encode_tilde_key(key, modifiers)
        }
        TerminalKey::Function(number) => encode_function_key(number, modifiers),
    }
}

/// Encodes pasted text according to bracketed paste mode.
///
/// When `bracketed` is true, the text is wrapped in `CSI 200 ~` and
/// `CSI 201 ~` markers; otherwise the UTF-8 text is returned unchanged.
#[must_use]
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    if bracketed {
        let mut bytes = Vec::with_capacity(text.len() + 12);
        bytes.extend_from_slice(b"\x1b[200~");
        bytes.extend_from_slice(text.as_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
        bytes
    } else {
        text.as_bytes().to_vec()
    }
}

fn encode_editing_key(key: TerminalKey, modifiers: KeyModifiers) -> Vec<u8> {
    match key {
        TerminalKey::Enter => with_alt_prefix(b"\r", modifiers),
        TerminalKey::Backspace => {
            if modifiers.ctrl {
                with_alt_prefix(&[0x08], modifiers)
            } else {
                with_alt_prefix(&[0x7f], modifiers)
            }
        }
        TerminalKey::Tab => {
            if modifiers.shift {
                b"\x1b[Z".to_vec()
            } else {
                with_alt_prefix(b"\t", modifiers)
            }
        }
        TerminalKey::BackTab => b"\x1b[Z".to_vec(),
        TerminalKey::Escape => with_alt_prefix(b"\x1b", modifiers),
        _ => Vec::new(),
    }
}

fn with_alt_prefix(bytes: &[u8], modifiers: KeyModifiers) -> Vec<u8> {
    if modifiers.alt {
        let mut output = Vec::with_capacity(bytes.len() + 1);
        output.push(0x1b);
        output.extend_from_slice(bytes);
        output
    } else {
        bytes.to_vec()
    }
}

fn encode_char(character: char, modifiers: KeyModifiers) -> Vec<u8> {
    let mut output = Vec::new();
    if modifiers.alt {
        output.push(0x1b);
    }
    if modifiers.ctrl {
        if let Some(control) = control_byte(character) {
            output.push(control);
            return output;
        }
    }
    let mut buffer = [0_u8; 4];
    output.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
    output
}

fn control_byte(character: char) -> Option<u8> {
    let code = u32::from(character);
    if character.is_ascii_lowercase() {
        return u8::try_from(code - u32::from(b'a') + 1).ok();
    }
    if character.is_ascii_uppercase() {
        return u8::try_from(code - u32::from(b'A') + 1).ok();
    }
    match character {
        '@' | ' ' => Some(0x00),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}

fn encode_cursor_key(
    key: TerminalKey,
    modifiers: KeyModifiers,
    application_cursor: bool,
) -> Vec<u8> {
    let final_byte = match key {
        TerminalKey::ArrowUp => b'A',
        TerminalKey::ArrowDown => b'B',
        TerminalKey::ArrowRight => b'C',
        TerminalKey::ArrowLeft => b'D',
        TerminalKey::Home => b'H',
        TerminalKey::End => b'F',
        _ => return Vec::new(),
    };
    let modifier = modifiers.parameter();
    if modifier == 1 {
        let prefix = if application_cursor { b'O' } else { b'[' };
        vec![0x1b, prefix, final_byte]
    } else {
        vec![0x1b, b'[', b'1', b';', b'0' + modifier, final_byte]
    }
}

fn encode_tilde_key(key: TerminalKey, modifiers: KeyModifiers) -> Vec<u8> {
    let code: u16 = match key {
        TerminalKey::Insert => 2,
        TerminalKey::Delete => 3,
        TerminalKey::PageUp => 5,
        TerminalKey::PageDown => 6,
        _ => return Vec::new(),
    };
    tilde_sequence(code, modifiers)
}

fn encode_function_key(number: u8, modifiers: KeyModifiers) -> Vec<u8> {
    let modifier = modifiers.parameter();
    match number {
        1..=4 => {
            let final_byte = b'P' + (number - 1);
            if modifier == 1 {
                vec![0x1b, b'O', final_byte]
            } else {
                vec![0x1b, b'[', b'1', b';', b'0' + modifier, final_byte]
            }
        }
        5 => tilde_sequence(15, modifiers),
        6 => tilde_sequence(17, modifiers),
        7 => tilde_sequence(18, modifiers),
        8 => tilde_sequence(19, modifiers),
        9 => tilde_sequence(20, modifiers),
        10 => tilde_sequence(21, modifiers),
        11 => tilde_sequence(23, modifiers),
        12 => tilde_sequence(24, modifiers),
        _ => Vec::new(),
    }
}

fn tilde_sequence(code: u16, modifiers: KeyModifiers) -> Vec<u8> {
    let modifier = modifiers.parameter();
    let mut output = Vec::with_capacity(8);
    output.extend_from_slice(b"\x1b[");
    output.extend_from_slice(code.to_string().as_bytes());
    if modifier > 1 {
        output.push(b';');
        output.push(b'0' + modifier);
    }
    output.push(b'~');
    output
}

/// A bounded terminal emulator with render snapshots, selection/copy, and
/// input encoding.
pub struct TerminalEmulator {
    parser: Parser<HostCallbacks>,
    raw_log: VecDeque<u8>,
    raw_log_cap: usize,
    dropped_raw_bytes: u64,
}

impl TerminalEmulator {
    /// Known emulation limitations of the underlying `vt100` parser and this
    /// wrapper.
    pub const SUPPORT_NOTES: &[&str] = &[
        "DECAWM (CSI ?7h / CSI ?7l) is not implemented by vt100; lines always wrap at the right margin and toggle attempts are recorded in diagnostics.",
        "Tab stops are fixed at eight-column intervals; custom tab stops are unsupported and recorded.",
        "Resize does not reflow wrapped lines; vt100 pads or truncates rows and may move rows between the screen and scrollback.",
        "OSC 52 clipboard requests are recorded and ignored rather than touching a host clipboard.",
        "Double-width characters at the right margin follow vt100 wrapping instead of xterm triple-width cells.",
        "Synchronized output, hyperlinks, and decorative underline styles are unsupported and recorded when encountered.",
    ];

    /// Returns [`Self::SUPPORT_NOTES`].
    #[must_use]
    pub const fn support_notes() -> &'static [&'static str] {
        Self::SUPPORT_NOTES
    }

    /// Creates an emulator with the given explicit dimensions and default
    /// scrollback and diagnostic bounds.
    pub fn new(rows: u16, cols: u16) -> Result<Self, TerminalError> {
        Self::with_config(TerminalConfig::new(rows, cols))
    }

    /// Creates an emulator from an explicit configuration.
    pub fn with_config(config: TerminalConfig) -> Result<Self, TerminalError> {
        let rows = NonZeroU16::new(config.rows);
        let cols = NonZeroU16::new(config.cols);
        let (Some(rows), Some(cols)) = (rows, cols) else {
            return Err(TerminalError::ZeroDimension {
                rows: config.rows,
                cols: config.cols,
            });
        };
        let parser = Parser::new_with_callbacks(
            rows,
            cols,
            config.scrollback_rows,
            HostCallbacks::new(config.diagnostics_cap),
        );
        Ok(Self {
            parser,
            raw_log: VecDeque::new(),
            raw_log_cap: config.raw_log_cap,
            dropped_raw_bytes: 0,
        })
    }

    /// Feeds arbitrary output bytes into the emulator.
    ///
    /// The raw bytes are appended to the bounded log before parsing. Parsing
    /// state persists across calls, so UTF-8 code points and escape sequences
    /// may be split across reads.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.record_raw(bytes);
        self.parser.process(bytes);
    }

    /// Resizes the visible screen. Zero dimensions are rejected.
    pub fn resize(&mut self, rows: u16, cols: u16) -> Result<(), TerminalError> {
        let rows_nz = NonZeroU16::new(rows);
        let cols_nz = NonZeroU16::new(cols);
        let (Some(rows_nz), Some(cols_nz)) = (rows_nz, cols_nz) else {
            return Err(TerminalError::ZeroDimension { rows, cols });
        };
        self.parser.set_size(rows_nz, cols_nz);
        Ok(())
    }

    fn record_raw(&mut self, bytes: &[u8]) {
        if self.raw_log_cap == 0 {
            self.dropped_raw_bytes = self
                .dropped_raw_bytes
                .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
            return;
        }
        for &byte in bytes {
            if self.raw_log.len() == self.raw_log_cap {
                self.raw_log.pop_front();
                self.dropped_raw_bytes = self.dropped_raw_bytes.saturating_add(1);
            }
            self.raw_log.push_back(byte);
        }
    }

    /// Returns the visible screen size as `(rows, cols)`.
    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.parser.screen().size();
        (rows.get(), cols.get())
    }

    /// Returns the visible row count.
    #[must_use]
    pub fn rows(&self) -> u16 {
        self.size().0
    }

    /// Returns the visible column count.
    #[must_use]
    pub fn cols(&self) -> u16 {
        self.size().1
    }

    /// Returns the number of retained scrollback rows.
    #[must_use]
    pub fn scrollback_len(&self) -> usize {
        self.parser.screen().scrollback_len()
    }

    /// Returns the configured scrollback capacity.
    #[must_use]
    pub fn scrollback_capacity(&self) -> usize {
        self.parser.screen().scrollback_capacity()
    }

    /// Returns whether the alternate screen is active.
    #[must_use]
    pub fn alternate_screen(&self) -> bool {
        self.parser.screen().alternate_screen()
    }

    /// Returns the captured window title, if any.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.parser.callbacks().title.as_deref()
    }

    /// Returns the captured icon name, if any.
    #[must_use]
    pub fn icon_name(&self) -> Option<&str> {
        self.parser.callbacks().icon_name.as_deref()
    }

    /// Returns the number of audible bell requests (`BEL`).
    #[must_use]
    pub fn bell_count(&self) -> u32 {
        self.parser.callbacks().bell_count
    }

    /// Returns the number of visual bell requests (`ESC g`).
    #[must_use]
    pub fn visual_bell_count(&self) -> u32 {
        self.parser.callbacks().visual_bell_count
    }

    /// Takes the most recent pending window-size request from `CSI 8 ; rows ;
    /// cols t`, if any.
    pub fn take_resize_request(&mut self) -> Option<(u16, u16)> {
        self.parser.callbacks_mut().pending_resize.take()
    }

    /// Returns the retained tail of the raw output log.
    #[must_use]
    pub fn raw_log(&self) -> Vec<u8> {
        self.raw_log.iter().copied().collect()
    }

    /// Returns the number of raw log bytes currently retained.
    #[must_use]
    pub fn raw_log_len(&self) -> usize {
        self.raw_log.len()
    }

    /// Returns the maximum raw log capacity in bytes.
    #[must_use]
    pub fn raw_log_capacity(&self) -> usize {
        self.raw_log_cap
    }

    /// Returns the number of raw bytes discarded from the bounded log.
    #[must_use]
    pub fn dropped_raw_bytes(&self) -> u64 {
        self.dropped_raw_bytes
    }

    /// Returns retained diagnostics for unsupported sequences and controls.
    #[must_use]
    pub fn diagnostics(&self) -> &[String] {
        &self.parser.callbacks().diagnostics
    }

    /// Returns the number of diagnostics discarded due to the diagnostic cap.
    #[must_use]
    pub fn dropped_diagnostics(&self) -> u64 {
        self.parser.callbacks().dropped_diagnostics
    }

    /// Returns the total number of unsupported sequences, controls, or
    /// characters observed, including those whose diagnostics were dropped.
    #[must_use]
    pub fn unsupported_sequence_count(&self) -> u64 {
        self.parser.callbacks().unsupported_count
    }

    /// Encodes a key using the emulator's current application-cursor mode.
    #[must_use]
    pub fn encode_key(&self, key: TerminalKey, modifiers: KeyModifiers) -> Vec<u8> {
        encode_key_with_mode(key, modifiers, self.parser.screen().application_cursor())
    }

    /// Encodes pasted text using the emulator's current bracketed-paste mode.
    #[must_use]
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        encode_paste(text, self.parser.screen().bracketed_paste())
    }

    /// Copies the inclusive selection from the visible screen as text.
    ///
    /// Coordinates beyond the screen are clamped to the visible grid.
    /// Selection is ordered from the top-left to the bottom-right corner.
    /// Trailing spaces are trimmed from each selected row. Soft-wrapped rows
    /// are joined without an inserted newline. Wide characters are emitted
    /// once from their leading cell, and trailing continuation cells are
    /// skipped.
    #[must_use]
    pub fn selection_text(&self, selection: Selection) -> String {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let max_row = rows.get().saturating_sub(1);
        let max_col = cols.get().saturating_sub(1);
        let (start, end) = selection.normalized();
        let start_row = start.row.min(max_row);
        let end_row = end.row.min(max_row);
        let mut output = String::new();
        for row_index in start_row..=end_row {
            let row_start_col = if row_index == start_row {
                start.col.min(max_col)
            } else {
                0
            };
            let row_end_col = if row_index == end_row {
                end.col.min(max_col)
            } else {
                max_col
            };
            let mut line = String::new();
            if row_start_col <= row_end_col {
                let mut col_index = row_start_col;
                while col_index <= row_end_col {
                    let Some(cell) = screen.cell(row_index, col_index) else {
                        break;
                    };
                    if !cell.is_wide_continuation() {
                        if cell.has_contents() {
                            line.push_str(cell.contents());
                        } else {
                            line.push(' ');
                        }
                    }
                    let step = if cell.is_wide() && col_index < row_end_col {
                        2
                    } else {
                        1
                    };
                    col_index = col_index.saturating_add(step);
                }
            }
            output.push_str(line.trim_end_matches(' '));
            if row_index < end_row && !screen.row_wrapped(row_index) {
                output.push('\n');
            }
        }
        output
    }

    /// Builds a render-ready snapshot of the visible screen from emulator
    /// cells. Raw output bytes are never returned as a rendering source.
    #[must_use]
    pub fn snapshot(&self) -> TerminalSnapshot {
        let screen = self.parser.screen();
        let callbacks = self.parser.callbacks();
        let (rows_nz, cols_nz) = screen.size();
        let rows = rows_nz.get();
        let cols = cols_nz.get();
        let mut cells = Vec::with_capacity(usize::from(rows));
        let mut lines = Vec::with_capacity(usize::from(rows));
        for row_index in 0..rows {
            let mut row_cells = Vec::with_capacity(usize::from(cols));
            let mut line = String::new();
            for col_index in 0..cols {
                let cell = screen
                    .cell(row_index, col_index)
                    .map_or_else(TerminalCell::blank, snapshot_cell);
                if !cell.wide_continuation {
                    if cell.symbol.is_empty() {
                        line.push(' ');
                    } else {
                        line.push_str(&cell.symbol);
                    }
                }
                row_cells.push(cell);
            }
            cells.push(row_cells);
            lines.push(line);
        }
        let (cursor_row, cursor_col) = screen.cursor_position();
        TerminalSnapshot {
            rows,
            cols,
            cursor: CellCoordinate::new(cursor_row, cursor_col),
            cursor_visible: !screen.hide_cursor(),
            alternate_screen: screen.alternate_screen(),
            application_cursor: screen.application_cursor(),
            application_keypad: screen.application_keypad(),
            bracketed_paste: screen.bracketed_paste(),
            title: callbacks.title.clone(),
            cells,
            lines,
            scrollback_len: screen.scrollback_len(),
            scrollback_capacity: screen.scrollback_capacity(),
            raw_bytes_dropped: self.dropped_raw_bytes,
            unsupported_sequences: callbacks.unsupported_count,
        }
    }
}

fn snapshot_cell(cell: &vt100::Cell) -> TerminalCell {
    let wide_continuation = cell.is_wide_continuation();
    let symbol = if wide_continuation {
        String::new()
    } else if cell.contents().is_empty() {
        String::from(" ")
    } else {
        cell.contents().to_owned()
    };
    TerminalCell {
        symbol,
        fg: convert_color(cell.fgcolor()),
        bg: convert_color(cell.bgcolor()),
        bold: cell.bold(),
        dim: cell.dim(),
        italic: cell.italic(),
        underline: cell.underline(),
        inverse: cell.inverse(),
        wide: cell.is_wide(),
        wide_continuation,
    }
}

const fn convert_color(color: VtColor) -> TerminalColor {
    match color {
        VtColor::Default => TerminalColor::Default,
        VtColor::Idx(index) => TerminalColor::Indexed(index),
        VtColor::Rgb(red, green, blue) => TerminalColor::Rgb { red, green, blue },
    }
}

#[derive(Debug)]
struct HostCallbacks {
    title: Option<String>,
    icon_name: Option<String>,
    bell_count: u32,
    visual_bell_count: u32,
    pending_resize: Option<(u16, u16)>,
    diagnostics: Vec<String>,
    dropped_diagnostics: u64,
    unsupported_count: u64,
    diagnostics_cap: usize,
}

impl HostCallbacks {
    const fn new(diagnostics_cap: usize) -> Self {
        Self {
            title: None,
            icon_name: None,
            bell_count: 0,
            visual_bell_count: 0,
            pending_resize: None,
            diagnostics: Vec::new(),
            dropped_diagnostics: 0,
            unsupported_count: 0,
            diagnostics_cap,
        }
    }

    fn record_unsupported(&mut self, message: &str) {
        self.unsupported_count = self.unsupported_count.saturating_add(1);
        self.push_diagnostic(message);
    }

    fn push_diagnostic(&mut self, message: &str) {
        if self.diagnostics_cap == 0 {
            self.dropped_diagnostics = self.dropped_diagnostics.saturating_add(1);
            return;
        }
        if self.diagnostics.len() >= self.diagnostics_cap {
            self.diagnostics.remove(0);
            self.dropped_diagnostics = self.dropped_diagnostics.saturating_add(1);
        }
        self.diagnostics
            .push(truncate_chars(message, MAX_DIAGNOSTIC_CHARS));
    }
}

impl Callbacks for HostCallbacks {
    fn audible_bell(&mut self, _screen: &mut Screen) {
        self.bell_count = self.bell_count.saturating_add(1);
    }

    fn visual_bell(&mut self, _screen: &mut Screen) {
        self.visual_bell_count = self.visual_bell_count.saturating_add(1);
    }

    fn resize(&mut self, _screen: &mut Screen, request: (u16, u16)) {
        self.pending_resize = Some(request);
    }

    fn set_window_icon_name(&mut self, _screen: &mut Screen, icon_name: &[u8]) {
        self.icon_name = Some(bounded_lossy(icon_name, MAX_TITLE_CHARS));
    }

    fn set_window_title(&mut self, _screen: &mut Screen, title: &[u8]) {
        self.title = Some(bounded_lossy(title, MAX_TITLE_CHARS));
    }

    fn copy_to_clipboard(&mut self, _screen: &mut Screen, selector: &[u8], _data: &[u8]) {
        self.push_diagnostic(&format!(
            "ignored OSC 52 clipboard write request (selector {})",
            bounded_lossy(selector, 16)
        ));
    }

    fn paste_from_clipboard(&mut self, _screen: &mut Screen, selector: &[u8]) {
        self.push_diagnostic(&format!(
            "ignored OSC 52 clipboard read request (selector {})",
            bounded_lossy(selector, 16)
        ));
    }

    fn unhandled_char(&mut self, _screen: &mut Screen, character: char) {
        self.record_unsupported(&format!("unhandled char U+{:04X}", u32::from(character)));
    }

    fn unhandled_control(&mut self, _screen: &mut Screen, byte: u8) {
        self.record_unsupported(&format!("unhandled control 0x{byte:02X}"));
    }

    fn unhandled_escape(
        &mut self,
        _screen: &mut Screen,
        intermediate1: Option<u8>,
        intermediate2: Option<u8>,
        final_byte: u8,
    ) {
        self.record_unsupported(&format_escape_sequence(
            intermediate1,
            intermediate2,
            final_byte,
        ));
    }

    fn unhandled_csi(
        &mut self,
        _screen: &mut Screen,
        intermediate1: Option<u8>,
        intermediate2: Option<u8>,
        params: &[&[u16]],
        final_char: char,
    ) {
        self.record_unsupported(&format_csi_sequence(
            intermediate1,
            intermediate2,
            params,
            final_char,
        ));
    }

    fn unhandled_osc(&mut self, _screen: &mut Screen, params: &[&[u8]]) {
        let joined = params
            .iter()
            .map(|param| String::from_utf8_lossy(param).into_owned())
            .collect::<Vec<_>>()
            .join(";");
        self.record_unsupported(&format!(
            "OSC {}",
            truncate_chars(&joined, MAX_DIAGNOSTIC_CHARS)
        ));
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn bounded_lossy(bytes: &[u8], max_chars: usize) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .take(max_chars)
        .collect()
}

fn format_escape_sequence(
    intermediate1: Option<u8>,
    intermediate2: Option<u8>,
    final_byte: u8,
) -> String {
    let mut output = String::from("ESC ");
    for intermediate in [intermediate1, intermediate2].into_iter().flatten() {
        output.push(char::from(intermediate));
    }
    output.push(char::from(final_byte));
    truncate_chars(&output, MAX_DIAGNOSTIC_CHARS)
}

fn format_csi_sequence(
    intermediate1: Option<u8>,
    intermediate2: Option<u8>,
    params: &[&[u16]],
    final_char: char,
) -> String {
    let mut output = String::from("CSI ");
    for intermediate in [intermediate1, intermediate2].into_iter().flatten() {
        output.push(char::from(intermediate));
    }
    for (param_index, param) in params.iter().enumerate() {
        if param_index > 0 {
            output.push(';');
        }
        for (sub_index, value) in param.iter().enumerate() {
            if sub_index > 0 {
                output.push(':');
            }
            output.push_str(&value.to_string());
        }
    }
    output.push(final_char);
    truncate_chars(&output, MAX_DIAGNOSTIC_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_bytes(actual: &[u8], expected: &[u8]) {
        assert_eq!(actual, expected);
    }

    #[test]
    fn renders_cursor_addressing_and_cursor_visibility() -> Result<(), TerminalError> {
        let mut term = TerminalEmulator::new(6, 12)?;
        term.feed(b"\x1b[2;4HHELLO");
        let snapshot = term.snapshot();
        assert_eq!(snapshot.cursor, CellCoordinate::new(1, 8));
        assert_eq!(snapshot.line(0), Some("            "));
        assert_eq!(snapshot.line(1), Some("   HELLO    "));
        assert_eq!(
            snapshot.cell(1, 3).map(|cell| cell.symbol.as_str()),
            Some("H")
        );
        assert!(snapshot.cursor_visible);

        term.feed(b"\x1b[3;1H\x1b[?25l");
        let hidden = term.snapshot();
        assert_eq!(hidden.cursor, CellCoordinate::new(2, 0));
        assert!(!hidden.cursor_visible);

        term.feed(b"\x1b[?25h");
        assert!(term.snapshot().cursor_visible);
        Ok(())
    }

    #[test]
    fn handles_line_wrap_erase_and_tabs() -> Result<(), TerminalError> {
        let mut wrapped = TerminalEmulator::new(4, 5)?;
        wrapped.feed(b"abcdef");
        let snapshot = wrapped.snapshot();
        assert_eq!(snapshot.line(0), Some("abcde"));
        assert_eq!(snapshot.line(1), Some("f    "));
        assert_eq!(snapshot.cursor, CellCoordinate::new(1, 1));

        let mut erase = TerminalEmulator::new(2, 8)?;
        erase.feed(b"abcdefgh\x1b[1;4H\x1b[K");
        assert_eq!(erase.snapshot().line(0), Some("abc     "));
        erase.feed(b"\x1b[2J");
        assert_eq!(erase.snapshot().line(0), Some("        "));

        let mut tabbed = TerminalEmulator::new(2, 20)?;
        tabbed.feed(b"a\tb");
        let tab_snapshot = tabbed.snapshot();
        assert_eq!(
            tab_snapshot.cell(0, 0).map(|cell| cell.symbol.as_str()),
            Some("a")
        );
        assert_eq!(
            tab_snapshot.cell(0, 8).map(|cell| cell.symbol.as_str()),
            Some("b")
        );
        Ok(())
    }

    #[test]
    fn maps_sgr_16_256_and_truecolor_cells() -> Result<(), TerminalError> {
        let mut term = TerminalEmulator::new(2, 20)?;
        term.feed(
            b"\x1b[31;44mA\x1b[0m\x1b[91mB\x1b[0m\x1b[38;5;196;48;5;21mC\x1b[0m\x1b[38;2;12;34;56;48;2;200;100;50mD\x1b[0m\x1b[1;3;4;7mE",
        );
        let snapshot = term.snapshot();
        assert_eq!(
            snapshot.cell(0, 0).map(|cell| cell.fg),
            Some(TerminalColor::Indexed(1))
        );
        assert_eq!(
            snapshot.cell(0, 0).map(|cell| cell.bg),
            Some(TerminalColor::Indexed(4))
        );
        assert_eq!(
            snapshot.cell(0, 1).map(|cell| cell.fg),
            Some(TerminalColor::Indexed(9))
        );
        assert_eq!(
            snapshot.cell(0, 2).map(|cell| cell.fg),
            Some(TerminalColor::Indexed(196))
        );
        assert_eq!(
            snapshot.cell(0, 2).map(|cell| cell.bg),
            Some(TerminalColor::Indexed(21))
        );
        assert_eq!(
            snapshot.cell(0, 3).map(|cell| cell.fg),
            Some(TerminalColor::Rgb {
                red: 12,
                green: 34,
                blue: 56,
            })
        );
        assert_eq!(
            snapshot.cell(0, 3).map(|cell| cell.bg),
            Some(TerminalColor::Rgb {
                red: 200,
                green: 100,
                blue: 50,
            })
        );
        assert_eq!(snapshot.cell(0, 4).map(|cell| cell.bold), Some(true));
        assert_eq!(snapshot.cell(0, 4).map(|cell| cell.italic), Some(true));
        assert_eq!(snapshot.cell(0, 4).map(|cell| cell.underline), Some(true));
        assert_eq!(snapshot.cell(0, 4).map(|cell| cell.inverse), Some(true));
        assert_eq!(
            snapshot.cell(0, 4).map(|cell| cell.fg),
            Some(TerminalColor::Default)
        );
        assert_eq!(snapshot.line(0).map(str::trim_end), Some("ABCDE"));
        Ok(())
    }

    #[test]
    fn enters_and_restores_alternate_screen() -> Result<(), TerminalError> {
        let mut term = TerminalEmulator::new(3, 10)?;
        term.feed(b"main");
        assert_eq!(term.snapshot().line(0), Some("main      "));

        term.feed(b"\x1b[?1049h");
        term.feed(b"alt");
        {
            let snapshot = term.snapshot();
            assert!(snapshot.alternate_screen);
            assert_eq!(snapshot.line(0), Some("alt       "));
        }

        term.feed(b"\x1b[?1049l");
        let restored = term.snapshot();
        assert!(!restored.alternate_screen);
        assert_eq!(restored.line(0), Some("main      "));
        assert_eq!(restored.cursor, CellCoordinate::new(0, 4));
        Ok(())
    }

    #[test]
    fn decodes_utf8_and_wide_cells_split_across_feeds() -> Result<(), TerminalError> {
        let mut term = TerminalEmulator::new(2, 20)?;
        let bytes = "héllo 世界".as_bytes();
        // Split inside the two-byte 'é' and inside the three-byte '世'.
        let part1 = bytes.get(..2).unwrap_or(b"");
        let part2 = bytes.get(2..9).unwrap_or(b"");
        let part3 = bytes.get(9..).unwrap_or(b"");
        term.feed(part1);
        assert_eq!(term.snapshot().line(0).map(str::trim_end), Some("h"));
        term.feed(part2);
        term.feed(part3);
        let snapshot = term.snapshot();
        assert_eq!(snapshot.line(0).map(str::trim_end), Some("héllo 世界"));
        assert_eq!(
            snapshot.cell(0, 1).map(|cell| cell.symbol.as_str()),
            Some("é")
        );
        assert_eq!(
            snapshot.cell(0, 6).map(|cell| cell.symbol.as_str()),
            Some("世")
        );
        assert_eq!(snapshot.cell(0, 6).map(|cell| cell.wide), Some(true));
        assert_eq!(
            snapshot.cell(0, 7).map(|cell| cell.wide_continuation),
            Some(true)
        );
        assert_eq!(
            snapshot.cell(0, 7).map(|cell| cell.symbol.as_str()),
            Some("")
        );
        assert_eq!(
            snapshot.cell(0, 8).map(|cell| cell.symbol.as_str()),
            Some("界")
        );
        assert_eq!(
            snapshot.cell(0, 9).map(|cell| cell.wide_continuation),
            Some(true)
        );
        Ok(())
    }

    #[test]
    fn resizes_rejects_zero_dimensions_and_keeps_content() -> Result<(), TerminalError> {
        let mut term = TerminalEmulator::new(4, 10)?;
        term.feed(b"hello");
        assert_eq!(term.size(), (4, 10));

        term.resize(6, 12)?;
        let snapshot = term.snapshot();
        assert_eq!((snapshot.rows, snapshot.cols), (6, 12));
        assert_eq!(snapshot.lines.len(), 6);
        assert_eq!(snapshot.lines.first().map(String::len), Some(12));
        assert_eq!(snapshot.line(0).map(str::trim_end), Some("hello"));
        assert_eq!(snapshot.cursor, CellCoordinate::new(0, 5));

        assert!(TerminalEmulator::new(0, 80).is_err());
        assert!(TerminalEmulator::new(24, 0).is_err());
        assert!(term.resize(0, 12).is_err());
        assert!(term.resize(4, 0).is_err());
        assert_eq!(term.size(), (6, 12));

        term.feed(b"\x1b[6;12HZ");
        assert_eq!(
            term.snapshot().cell(5, 11).map(|cell| cell.symbol.as_str()),
            Some("Z")
        );
        Ok(())
    }

    #[test]
    fn bounds_scrollback_capacity() -> Result<(), TerminalError> {
        let config = TerminalConfig {
            rows: 2,
            cols: 10,
            scrollback_rows: 3,
            ..TerminalConfig::default()
        };
        let mut term = TerminalEmulator::with_config(config)?;
        term.feed(b"0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8");
        let snapshot = term.snapshot();
        assert_eq!(snapshot.scrollback_capacity, 3);
        assert_eq!(snapshot.scrollback_len, 3);
        assert_eq!(term.scrollback_len(), 3);
        assert_eq!(term.scrollback_capacity(), 3);
        assert_eq!(snapshot.line(0), Some("7         "));
        assert_eq!(snapshot.line(1), Some("8         "));
        Ok(())
    }

    #[test]
    fn selects_text_with_wide_cells_and_wrapped_rows() -> Result<(), TerminalError> {
        let mut term = TerminalEmulator::new(3, 10)?;
        term.feed(b"hello\r\nworld");
        let selection = Selection::new(CellCoordinate::new(0, 1), CellCoordinate::new(1, 2));
        assert_eq!(term.selection_text(selection), "ello\nwor");
        let reversed = Selection::new(CellCoordinate::new(1, 2), CellCoordinate::new(0, 1));
        assert_eq!(term.selection_text(reversed), "ello\nwor");

        let mut wide = TerminalEmulator::new(2, 10)?;
        wide.feed("a世界b".as_bytes());
        let full = Selection::new(CellCoordinate::new(0, 0), CellCoordinate::new(0, 9));
        assert_eq!(wide.selection_text(full), "a世界b");
        let middle = Selection::new(CellCoordinate::new(0, 1), CellCoordinate::new(0, 4));
        assert_eq!(wide.selection_text(middle), "世界");
        let from_continuation =
            Selection::new(CellCoordinate::new(0, 2), CellCoordinate::new(0, 4));
        assert_eq!(wide.selection_text(from_continuation), "界");
        let trailing_wide = Selection::new(CellCoordinate::new(0, 3), CellCoordinate::new(0, 4));
        assert_eq!(wide.selection_text(trailing_wide), "界");

        let mut wrapped = TerminalEmulator::new(2, 5)?;
        wrapped.feed(b"abcdef");
        let wrapped_selection =
            Selection::new(CellCoordinate::new(0, 0), CellCoordinate::new(1, 0));
        assert_eq!(wrapped.selection_text(wrapped_selection), "abcdef");
        Ok(())
    }

    #[test]
    fn encodes_cursor_navigation_function_keys_and_modifiers() {
        assert_bytes(
            &encode_key(TerminalKey::ArrowUp, KeyModifiers::NONE),
            b"\x1b[A",
        );
        assert_bytes(
            &encode_key(TerminalKey::ArrowUp, KeyModifiers::CTRL),
            b"\x1b[1;5A",
        );
        assert_bytes(
            &encode_key(TerminalKey::ArrowRight, KeyModifiers::SHIFT),
            b"\x1b[1;2C",
        );
        assert_bytes(
            &encode_key(TerminalKey::ArrowDown, KeyModifiers::ALT),
            b"\x1b[1;3B",
        );
        assert_bytes(
            &encode_key_with_mode(TerminalKey::ArrowLeft, KeyModifiers::NONE, true),
            b"\x1bOD",
        );
        assert_bytes(
            &encode_key_with_mode(TerminalKey::ArrowUp, KeyModifiers::CTRL, true),
            b"\x1b[1;5A",
        );
        assert_bytes(
            &encode_key(TerminalKey::Home, KeyModifiers::NONE),
            b"\x1b[H",
        );
        assert_bytes(&encode_key(TerminalKey::End, KeyModifiers::NONE), b"\x1b[F");
        assert_bytes(
            &encode_key_with_mode(TerminalKey::Home, KeyModifiers::NONE, true),
            b"\x1bOH",
        );
        assert_bytes(
            &encode_key(TerminalKey::PageUp, KeyModifiers::NONE),
            b"\x1b[5~",
        );
        assert_bytes(
            &encode_key(TerminalKey::PageDown, KeyModifiers::CTRL),
            b"\x1b[6;5~",
        );
        assert_bytes(
            &encode_key(TerminalKey::Insert, KeyModifiers::NONE),
            b"\x1b[2~",
        );
        assert_bytes(
            &encode_key(TerminalKey::Delete, KeyModifiers::SHIFT),
            b"\x1b[3;2~",
        );
        assert_bytes(
            &encode_key(TerminalKey::Function(1), KeyModifiers::NONE),
            b"\x1bOP",
        );
        assert_bytes(
            &encode_key(TerminalKey::Function(1), KeyModifiers::SHIFT),
            b"\x1b[1;2P",
        );
        assert_bytes(
            &encode_key(TerminalKey::Function(4), KeyModifiers::NONE),
            b"\x1bOS",
        );
        assert_bytes(
            &encode_key(TerminalKey::Function(5), KeyModifiers::NONE),
            b"\x1b[15~",
        );
        assert_bytes(
            &encode_key(TerminalKey::Function(6), KeyModifiers::NONE),
            b"\x1b[17~",
        );
        assert_bytes(
            &encode_key(TerminalKey::Function(12), KeyModifiers::CTRL),
            b"\x1b[24;5~",
        );
        assert_bytes(
            &encode_key(TerminalKey::Function(0), KeyModifiers::NONE),
            b"",
        );
        assert_bytes(
            &encode_key(TerminalKey::Function(13), KeyModifiers::NONE),
            b"",
        );
        assert_bytes(&encode_key(TerminalKey::Enter, KeyModifiers::NONE), b"\r");
        assert_bytes(
            &encode_key(TerminalKey::Backspace, KeyModifiers::NONE),
            &[0x7f],
        );
        assert_bytes(
            &encode_key(TerminalKey::Backspace, KeyModifiers::CTRL),
            &[0x08],
        );
        assert_bytes(&encode_key(TerminalKey::Tab, KeyModifiers::NONE), b"\t");
        assert_bytes(
            &encode_key(TerminalKey::Tab, KeyModifiers::SHIFT),
            b"\x1b[Z",
        );
        assert_bytes(
            &encode_key(TerminalKey::BackTab, KeyModifiers::NONE),
            b"\x1b[Z",
        );
        assert_bytes(
            &encode_key(TerminalKey::Escape, KeyModifiers::NONE),
            b"\x1b",
        );
    }

    #[test]
    fn encodes_ctrl_c_chars_and_bracketed_paste_modes() -> Result<(), TerminalError> {
        assert_bytes(
            &encode_key(TerminalKey::Char('c'), KeyModifiers::CTRL),
            &[0x03],
        );
        assert_bytes(
            &encode_key(TerminalKey::Char('C'), KeyModifiers::CTRL),
            &[0x03],
        );
        assert_bytes(
            &encode_key(
                TerminalKey::Char('c'),
                KeyModifiers {
                    shift: false,
                    alt: true,
                    ctrl: true,
                },
            ),
            b"\x1b\x03",
        );
        assert_bytes(
            &encode_key(TerminalKey::Char('x'), KeyModifiers::ALT),
            b"\x1bx",
        );
        assert_bytes(
            &encode_key(TerminalKey::Char('é'), KeyModifiers::NONE),
            "é".as_bytes(),
        );
        assert_bytes(&encode_paste("hi", false), b"hi");
        assert_bytes(&encode_paste("hi", true), b"\x1b[200~hi\x1b[201~");

        let mut term = TerminalEmulator::new(3, 10)?;
        assert_bytes(&term.encode_paste("raw"), b"raw");
        term.feed(b"\x1b[?2004h");
        assert!(term.snapshot().bracketed_paste);
        assert_bytes(&term.encode_paste("pasted"), b"\x1b[200~pasted\x1b[201~");
        term.feed(b"\x1b[?2004l");
        assert!(!term.snapshot().bracketed_paste);

        assert_bytes(
            &term.encode_key(TerminalKey::ArrowUp, KeyModifiers::NONE),
            b"\x1b[A",
        );
        term.feed(b"\x1b[?1h");
        assert!(term.snapshot().application_cursor);
        assert_bytes(
            &term.encode_key(TerminalKey::ArrowUp, KeyModifiers::NONE),
            b"\x1bOA",
        );
        Ok(())
    }

    #[test]
    fn bounds_raw_log_and_records_unsupported_diagnostics() -> Result<(), TerminalError> {
        let config = TerminalConfig {
            rows: 4,
            cols: 20,
            scrollback_rows: 0,
            raw_log_cap: 8,
            diagnostics_cap: 4,
        };
        let mut term = TerminalEmulator::with_config(config)?;
        term.feed(b"0123456789abcdefghij");
        assert_eq!(term.raw_log_len(), 8);
        assert_eq!(term.raw_log(), b"cdefghij".to_vec());
        assert_eq!(term.dropped_raw_bytes(), 12);
        assert_eq!(term.raw_log_capacity(), 8);

        term.feed(b"\x1b[?7l");
        assert_eq!(term.unsupported_sequence_count(), 1);
        let diagnostics = term.diagnostics();
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics.iter().any(|entry| entry.contains("?7l")));
        assert!(
            TerminalEmulator::support_notes()
                .iter()
                .any(|note| note.contains("DECAWM"))
        );

        term.feed(b"\x1b]2;my-title\x07\x07\x1b[8;30;100t");
        assert_eq!(term.title(), Some("my-title"));
        assert_eq!(term.bell_count(), 1);
        assert_eq!(term.take_resize_request(), Some((30, 100)));
        assert_eq!(term.take_resize_request(), None);

        for _ in 0..6 {
            term.feed(b"\x1b[?7h");
        }
        assert_eq!(term.unsupported_sequence_count(), 7);
        assert_eq!(term.diagnostics().len(), 4);
        assert_eq!(term.dropped_diagnostics(), 3);
        Ok(())
    }
}
