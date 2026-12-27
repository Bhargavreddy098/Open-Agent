use super::callbacks::HostCallbacks;
use super::{
    CellCoordinate, KeyModifiers, NonZeroU16, Parser, Selection, TerminalCell, TerminalColor,
    TerminalConfig, TerminalError, TerminalKey, TerminalSnapshot, VecDeque, VtColor,
    encode_key_with_mode, encode_paste,
};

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
