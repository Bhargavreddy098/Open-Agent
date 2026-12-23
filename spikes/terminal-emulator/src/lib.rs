//! Feasibility spike: `vt100` 0.18.1 against the refactor-plan terminal scope.
//!
//! Each requirement is exercised with golden byte sequences and the observed
//! screen model/attributes are reported as SUPPORTED / PARTIAL / MISSING.
//! Unsupported sequences must be recorded (callbacks) and must not corrupt the
//! rendered grid.

use std::cell::RefCell;
use std::num::NonZeroU16;
use std::rc::Rc;
use vt100::{Callbacks, Color, Parser, Screen};

fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v).unwrap_or(NonZeroU16::MIN)
}

/// Recorder attached to the parser via `Parser::new_with_callbacks`.
#[derive(Clone, Default)]
pub struct Recorder {
    pub unhandled_csi: Rc<RefCell<Vec<String>>>,
    pub unhandled_esc: Rc<RefCell<Vec<String>>>,
    pub unhandled_osc: Rc<RefCell<Vec<String>>>,
    pub titles: Rc<RefCell<Vec<String>>>,
    pub clipboard: Rc<RefCell<Vec<String>>>,
}

impl Callbacks for Recorder {
    fn unhandled_csi(
        &mut self,
        _: &mut Screen,
        i1: Option<u8>,
        i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        self.unhandled_csi
            .borrow_mut()
            .push(format!("i1={i1:?} i2={i2:?} params={params:?} final={c:?}"));
    }
    fn unhandled_escape(&mut self, _: &mut Screen, i1: Option<u8>, i2: Option<u8>, b: u8) {
        self.unhandled_esc
            .borrow_mut()
            .push(format!("i1={i1:?} i2={i2:?} final={}", b as char));
    }
    fn unhandled_osc(&mut self, _: &mut Screen, params: &[&[u8]]) {
        self.unhandled_osc
            .borrow_mut()
            .push(format!("{params:?}"));
    }
    fn set_window_title(&mut self, _: &mut Screen, title: &[u8]) {
        self.titles
            .borrow_mut()
            .push(String::from_utf8_lossy(title).to_string());
    }
    fn copy_to_clipboard(&mut self, _: &mut Screen, ty: &[u8], data: &[u8]) {
        self.clipboard.borrow_mut().push(format!(
            "{}:{}",
            String::from_utf8_lossy(ty),
            String::from_utf8_lossy(data)
        ));
    }
}

type Term = Parser<Recorder>;

fn term(rows: u16, cols: u16, scrollback: usize) -> Term {
    Parser::new_with_callbacks(nz(rows), nz(cols), scrollback, Recorder::default())
}

fn cell_str(s: &Screen, r: u16, c: u16) -> String {
    s.cell(r, c).map(|c| c.contents().to_string()).unwrap_or_default()
}

fn row_text(s: &Screen, r: u16) -> String {
    let (_, cols) = s.size();
    (0..cols.get()).map(|c| cell_str(s, r, c)).collect()
}

fn trim_end(s: &str) -> &str {
    s.trim_end()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Supported,
    Partial,
    Missing,
}

impl Support {
    pub fn label(self) -> &'static str {
        match self {
            Support::Supported => "SUPPORTED",
            Support::Partial => "PARTIAL",
            Support::Missing => "MISSING",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    pub req: &'static str,
    pub support: Support,
    pub evidence: String,
}

fn check(req: &'static str, support: Support, evidence: impl Into<String>) -> Check {
    Check { req, support, evidence: evidence.into() }
}

fn req_grid_cursor() -> Check {
    let mut p = term(4, 10, 0);
    p.process(b"abc\r\ndef");
    let s = p.screen();
    let ok = cell_str(s, 0, 0) == "a"
        && cell_str(s, 0, 2) == "c"
        && cell_str(s, 1, 0) == "d"
        && s.cursor_position() == (1, 3)
        && s.size() == (nz(4), nz(10));
    check(
        "grid rows/cols + cursor",
        if ok { Support::Supported } else { Support::Missing },
        format!(
            "cell(0,0)={:?} cell(1,0)={:?} cursor={:?} size={:?}",
            cell_str(s, 0, 0),
            cell_str(s, 1, 0),
            s.cursor_position(),
            s.size()
        ),
    )
}

fn req_scrollback_cap() -> Check {
    let mut p = term(2, 10, 3);
    for i in 0..10 {
        if i > 0 {
            p.process(b"\r\n");
        }
        p.process(format!("L{i}").as_bytes());
    }
    let s = p.screen();
    let stored = s.scrollback_len();
    let cap = s.scrollback_capacity();
    let top = trim_end(&row_text(s, 0)).to_string();
    let second = trim_end(&row_text(s, 1)).to_string();
    let support = if stored == 3 && cap == 3 && top == "L8" && second == "L9" {
        Support::Supported
    } else if stored > 0 && stored <= 3 {
        Support::Partial
    } else {
        Support::Missing
    };
    check(
        "scrollback with cap",
        support,
        format!("cap={cap} stored={stored} visible=[{top:?},{second:?}]"),
    )
}

fn req_utf8() -> Check {
    let mut p = term(2, 12, 0);
    p.process("héllo→".as_bytes());
    let s = p.screen();
    let row = row_text(s, 0);
    let ok = row.starts_with("héllo→") && s.cursor_position() == (0, 6);
    check(
        "UTF-8 decoding",
        if ok { Support::Supported } else { Support::Partial },
        format!("row0={:?} cursor={:?}", trim_end(&row), s.cursor_position()),
    )
}

fn req_wide_cjk() -> Check {
    let mut p = term(2, 10, 0);
    p.process("日本語x".as_bytes());
    let s = p.screen();
    let c0 = cell_str(s, 0, 0);
    let c1 = cell_str(s, 0, 1);
    let w0 = s.cell(0, 0).map(|c| c.is_wide()).unwrap_or(false);
    let cont1 = s.cell(0, 1).map(|c| c.is_wide_continuation()).unwrap_or(false);
    let c2 = cell_str(s, 0, 2);
    let c4 = cell_str(s, 0, 4);
    let c6 = cell_str(s, 0, 6);
    let cur = s.cursor_position();
    let ideal = c0 == "日"
        && c1.is_empty()
        && w0
        && cont1
        && c2 == "本"
        && c4 == "語"
        && c6 == "x"
        && cur == (0, 7);
    let support = if ideal {
        Support::Supported
    } else if c0 == "日" && (c2 == "本" || c6 == "x") {
        Support::Partial
    } else {
        Support::Missing
    };
    check(
        "wide CJK cells",
        support,
        format!(
            "cell0={c0:?} wide={w0} cont1={cont1} cell1={c1:?} cell2={c2:?} cell4={c4:?} cell6={c6:?} cursor={cur:?}"
        ),
    )
}

fn req_combining() -> Check {
    let mut p = term(2, 8, 0);
    p.process("e\u{301}X".as_bytes());
    let s = p.screen();
    let c0 = cell_str(s, 0, 0);
    let c1 = cell_str(s, 0, 1);
    let cur = s.cursor_position();
    let support = if c0 == "e\u{301}" || c0 == "é" {
        if c1 == "X" && cur == (0, 2) {
            Support::Supported
        } else {
            Support::Partial
        }
    } else if c1 == "\u{301}" {
        Support::Partial
    } else {
        Support::Missing
    };
    check(
        "combining characters",
        support,
        format!("cell0={c0:?} cell1={c1:?} cursor={cur:?} (expected combined cell0 then X)"),
    )
}

fn req_sgr_16() -> Check {
    let mut p = term(2, 12, 0);
    // A: red, B: bold red, C: bright green (92), D: bright blue (94), E: reset.
    p.process(b"\x1b[31mA\x1b[1;31mB\x1b[0m\x1b[92mC\x1b[94mD\x1b[0mE");
    let s = p.screen();
    let fa = s.cell(0, 0).map(|c| c.fgcolor());
    let fb = s.cell(0, 1).map(|c| (c.fgcolor(), c.bold()));
    let fc = s.cell(0, 2).map(|c| c.fgcolor());
    let fd = s.cell(0, 3).map(|c| c.fgcolor());
    let fe = s.cell(0, 4).map(|c| c.fgcolor());
    let basic = fa == Some(Color::Idx(1)) && fb == Some((Color::Idx(1), true));
    let bright = fc == Some(Color::Idx(10)) && fd == Some(Color::Idx(12));
    let reset = fe == Some(Color::Default);
    let support = if basic && bright && reset {
        Support::Supported
    } else if basic {
        Support::Partial
    } else {
        Support::Missing
    };
    check(
        "SGR 16-color + bold/reset",
        support,
        format!("fgA={fa:?} boldB={fb:?} fgC(92)={fc:?} fgD(94)={fd:?} fgE(reset)={fe:?}"),
    )
}

fn req_sgr_256() -> Check {
    let mut p = term(2, 8, 0);
    p.process(b"\x1b[38;5;196mX\x1b[48;5;21mY\x1b[0m");
    let s = p.screen();
    let fg = s.cell(0, 0).map(|c| c.fgcolor());
    let bg = s.cell(0, 1).map(|c| c.bgcolor());
    let ok = fg == Some(Color::Idx(196)) && bg == Some(Color::Idx(21));
    check(
        "SGR 256-color",
        if ok { Support::Supported } else { Support::Missing },
        format!("fg(X)={fg:?} bg(Y)={bg:?}"),
    )
}

fn req_sgr_truecolor() -> Check {
    let mut p = term(2, 8, 0);
    p.process(b"\x1b[38;2;12;34;56mX\x1b[48;2;200;100;50mY\x1b[0m");
    let s = p.screen();
    let fg = s.cell(0, 0).map(|c| c.fgcolor());
    let bg = s.cell(0, 1).map(|c| c.bgcolor());
    let ok = fg == Some(Color::Rgb(12, 34, 56)) && bg == Some(Color::Rgb(200, 100, 50));
    check(
        "SGR truecolor",
        if ok { Support::Supported } else { Support::Missing },
        format!("fg(X)={fg:?} bg(Y)={bg:?}"),
    )
}

fn req_cursor_erase() -> Check {
    let mut p = term(3, 10, 0);
    p.process(b"\x1b[2;3HX");
    let s1 = p.screen();
    let pos1 = s1.cursor_position();
    let x_at = cell_str(s1, 1, 2);
    p.process(b"\x1b[2K");
    let row1_after_el = trim_end(&row_text(p.screen(), 1)).to_string();
    p.process(b"\x1b[1;1Habc\x1b[2D\x1b[K");
    let s3 = p.screen();
    let row0_after = trim_end(&row_text(s3, 0)).to_string();
    let pos3 = s3.cursor_position();
    p.process(b"\x1b[2J");
    let row0_after_ed = trim_end(&row_text(p.screen(), 0)).to_string();
    let ok = pos1 == (1, 3)
        && x_at == "X"
        && row1_after_el.is_empty()
        && row0_after == "a"
        && pos3 == (0, 1)
        && row0_after_ed.is_empty();
    check(
        "cursor movement + erase (CUP/CUU/CUB/EL/ED)",
        if ok { Support::Supported } else { Support::Partial },
        format!(
            "CUP pos={pos1:?} cell={x_at:?}; EL2 row1={row1_after_el:?}; CUB+EL0 row0={row0_after:?} pos={pos3:?}; ED2 row0={row0_after_ed:?}"
        ),
    )
}

fn req_alt_screen() -> Check {
    let mut p = term(3, 10, 0);
    p.process(b"MAIN\x1b[?1049hALT");
    let s = p.screen();
    let entered = s.alternate_screen();
    let alt_row = trim_end(&row_text(s, 0)).to_string();
    p.process(b"\x1b[?1049l");
    let s2 = p.screen();
    let exited = !s2.alternate_screen();
    let main_row = trim_end(&row_text(s2, 0)).to_string();
    let ok = entered && alt_row == "ALT" && exited && main_row == "MAIN";
    check(
        "alternate screen + restore",
        if ok { Support::Supported } else { Support::Partial },
        format!("entered={entered} alt_row={alt_row:?} restored={exited} main_row={main_row:?}"),
    )
}

fn req_line_wrap() -> Check {
    let mut p = term(2, 5, 0);
    p.process(b"abcdef");
    let s = p.screen();
    let r0 = trim_end(&row_text(s, 0)).to_string();
    let r1 = trim_end(&row_text(s, 1)).to_string();
    let cur = s.cursor_position();
    let wrap_ok = r0 == "abcde" && r1 == "f" && cur == (1, 1);

    let mut p2 = term(2, 5, 0);
    p2.process(b"\x1b[?7labcdef");
    let s2 = p2.screen();
    let off_r0 = trim_end(&row_text(s2, 0)).to_string();
    let off_r1 = trim_end(&row_text(s2, 1)).to_string();
    let off_unhandled = p2.callbacks().unhandled_csi.borrow().clone();
    let wrap_off_recorded = off_r0 == "abcdf" && off_r1.is_empty();

    let support = if wrap_ok && wrap_off_recorded {
        Support::Supported
    } else if wrap_ok {
        Support::Partial
    } else {
        Support::Missing
    };
    check(
        "line wrap (DECAWM on/off)",
        support,
        format!(
            "on: row0={r0:?} row1={r1:?} cursor={cur:?}; off(?7l): row0={off_r0:?} row1={off_r1:?} unhandled_csi={off_unhandled:?}"
        ),
    )
}

fn req_tab_stops() -> Check {
    let mut p = term(1, 30, 0);
    p.process(b"\tX");
    let s = p.screen();
    let x_col = (0..30).find(|&c| cell_str(s, 0, c) == "X");
    let default_ok = x_col == Some(8);
    let mut p2 = term(2, 20, 0);
    // Clear all tab stops, set one at column 4 (0-based), CR, TAB, Y.
    p2.process(b"\x1b[3g\x1b[1;5H\x1bH\r\tY");
    let s2 = p2.screen();
    let y_col = (0..20).find(|&c| cell_str(s2, 0, c) == "Y");
    let custom_ok = y_col == Some(4);
    let support = if default_ok && custom_ok {
        Support::Supported
    } else if default_ok {
        Support::Partial
    } else {
        Support::Missing
    };
    check(
        "tab stops (default + HTS/TBC)",
        support,
        format!("default TAB->X col={x_col:?} (expected 8); custom HTS@4 + CSI 3 g -> Y col={y_col:?} (expected 4)"),
    )
}

fn req_key_encoding() -> Check {
    // vt100 has no key encoder module: inspect mode getters it does expose.
    let mut p = term(2, 10, 0);
    p.process(b"\x1b[?1h\x1b=\x1b[?2004h");
    let s = p.screen();
    check(
        "key encoding (arrows/F-keys/modifiers)",
        Support::Missing,
        format!(
            "no encoder API in vt100 0.18.1; only mode state is exposed: application_cursor={} application_keypad={} bracketed_paste={}",
            s.application_cursor(),
            s.application_keypad(),
            s.bracketed_paste()
        ),
    )
}

fn req_resize() -> Check {
    let mut p = term(2, 5, 0);
    p.process(b"abcde");
    p.set_size(nz(4), nz(8));
    let s = p.screen();
    let grown_size = s.size();
    let grown_row = trim_end(&row_text(s, 0)).to_string();

    // Width shrink then re-grow: a reflowing terminal would restore the
    // wrapped text; vt100 truncates/extends cells only.
    let mut q = term(2, 10, 0);
    q.process(b"0123456789ABC");
    let before_narrow = (
        trim_end(&row_text(q.screen(), 0)).to_string(),
        trim_end(&row_text(q.screen(), 1)).to_string(),
    );
    q.set_size(nz(2), nz(5));
    let narrow = (
        trim_end(&row_text(q.screen(), 0)).to_string(),
        trim_end(&row_text(q.screen(), 1)).to_string(),
    );
    q.set_size(nz(2), nz(10));
    let regrown_row = trim_end(&row_text(q.screen(), 0)).to_string();
    let reflowed = narrow.0 == "01234" && narrow.1 == "ABC" && regrown_row == "01234ABC";
    let row_note = format!(
        "width shrink 10->5: rows {:?} -> {:?} -> regrow row0 {:?} (reflow={reflowed})",
        before_narrow, narrow, regrown_row
    );

    // Height shrink pushes rows into scrollback.
    let mut r = term(3, 5, 10);
    r.process(b"R0\r\nR1\r\nR2");
    r.set_size(nz(1), nz(5));
    let visible = trim_end(&row_text(r.screen(), 0)).to_string();
    let sb = r.screen().scrollback_len();
    let height_ok = visible == "R2" && sb >= 2;

    let size_ok = grown_size == (nz(4), nz(8)) && grown_row == "abcde";
    let support = if size_ok && height_ok && reflowed {
        Support::Supported
    } else if size_ok && height_ok {
        Support::Partial
    } else {
        Support::Missing
    };
    check(
        "resize (rows/cols + reflow)",
        support,
        format!(
            "grow size={grown_size:?} row0={grown_row:?}; height shrink visible={visible:?} scrollback_stored={sb}; {row_note}"
        ),
    )
}

fn req_selection_copy() -> Check {
    // OSC 52 (application-requested clipboard set) is callback-driven, but
    // there is no user selection model or copy API on Screen.
    let mut p = term(2, 10, 0);
    p.process(b"\x1b]52;c;SGVsbG8=\x07");
    let cb = p.callbacks().clipboard.borrow().clone();
    check(
        "selection + copy",
        Support::Missing,
        format!(
            "no selection range/copy API in vt100 0.18.1; OSC 52 app->clipboard callback observed={cb:?} (selection/copy must be built in-house over Screen::cell)"
        ),
    )
}

fn req_bracketed_paste() -> Check {
    let mut p = term(2, 10, 0);
    p.process(b"\x1b[?2004h");
    let on = p.screen().bracketed_paste();
    p.process(b"\x1b[?2004l");
    let off = !p.screen().bracketed_paste();
    let mode_ok = on && off;
    check(
        "bracketed paste (mode + encoder)",
        if mode_ok { Support::Partial } else { Support::Missing },
        format!(
            "parser tracks DECSET/DECRST ?2004 (on={on}, off={off}); pasting encoder must wrap input in ESC[200~ / ESC[201~ in-house"
        ),
    )
}

fn req_unsupported_recorded() -> Check {
    let mut p = term(2, 12, 0);
    // Unknown private mode, unknown CSI final, window-title OSC, then text.
    p.process(b"\x1b[?9999h\x1b[99z\x1b]0;My Title\x07OK");
    let s = p.screen();
    let row = trim_end(&row_text(s, 0)).to_string();
    let rec = p.callbacks();
    let csi = rec.unhandled_csi.borrow().clone();
    let titles = rec.titles.borrow().clone();
    let osc = rec.unhandled_osc.borrow().clone();
    let screen_clean = row == "OK";
    let recorded = !csi.is_empty() || !titles.is_empty() || !osc.is_empty();
    let support = if screen_clean && recorded {
        Support::Supported
    } else if screen_clean {
        Support::Partial
    } else {
        Support::Missing
    };
    check(
        "unsupported sequences recorded, no corruption",
        support,
        format!("row0={row:?} unhandled_csi={csi:?} titles={titles:?} unhandled_osc={osc:?}"),
    )
}

/// Run the full requirement matrix with golden byte fixtures.
pub fn run_matrix() -> Vec<Check> {
    vec![
        req_grid_cursor(),
        req_scrollback_cap(),
        req_utf8(),
        req_wide_cjk(),
        req_combining(),
        req_sgr_16(),
        req_sgr_256(),
        req_sgr_truecolor(),
        req_cursor_erase(),
        req_alt_screen(),
        req_line_wrap(),
        req_tab_stops(),
        req_key_encoding(),
        req_resize(),
        req_selection_copy(),
        req_bracketed_paste(),
        req_unsupported_recorded(),
    ]
}

pub fn counts(checks: &[Check]) -> (usize, usize, usize) {
    let mut s = 0;
    let mut p = 0;
    let mut m = 0;
    for c in checks {
        match c.support {
            Support::Supported => s += 1,
            Support::Partial => p += 1,
            Support::Missing => m += 1,
        }
    }
    (s, p, m)
}

pub fn format_check(c: &Check) -> String {
    format!("{:<10} {:<38} {}", c.support.label(), c.req, c.evidence)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requirement_matrix() {
        let start = std::time::Instant::now();
        let checks = run_matrix();
        for c in &checks {
            println!("{}", format_check(c));
        }
        let (s, p, m) = counts(&checks);
        println!(
            "SUMMARY supported={s} partial={p} missing={m} total={} elapsed_ms={}",
            checks.len(),
            start.elapsed().as_millis()
        );
        // Core emulation must be fully supported; regression here is a failure.
        for c in &checks {
            if matches!(c.req, "grid rows/cols + cursor" | "alternate screen + restore" | "SGR truecolor" | "SGR 256-color") {
                assert_eq!(c.support, Support::Supported, "{} regressed: {}", c.req, c.evidence);
            }
        }
        assert_eq!(checks.len(), 17, "all 17 requirement rows must be reported");
    }
}
