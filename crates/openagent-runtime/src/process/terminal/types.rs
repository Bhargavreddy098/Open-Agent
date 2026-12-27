use super::{
    DEFAULT_COLS, DEFAULT_DIAGNOSTICS_CAP, DEFAULT_RAW_LOG_BYTES, DEFAULT_ROWS,
    DEFAULT_SCROLLBACK_ROWS, fmt,
};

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
    pub(super) fn blank() -> Self {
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
