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
    let from_continuation = Selection::new(CellCoordinate::new(0, 2), CellCoordinate::new(0, 4));
    assert_eq!(wide.selection_text(from_continuation), "界");
    let trailing_wide = Selection::new(CellCoordinate::new(0, 3), CellCoordinate::new(0, 4));
    assert_eq!(wide.selection_text(trailing_wide), "界");

    let mut wrapped = TerminalEmulator::new(2, 5)?;
    wrapped.feed(b"abcdef");
    let wrapped_selection = Selection::new(CellCoordinate::new(0, 0), CellCoordinate::new(1, 0));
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
