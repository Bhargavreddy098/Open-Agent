# Spike: terminal emulator (`vt100` 0.18.1) (Phase 0.3)

**Decision: PARTIAL GO for `vt100` 0.18.1.** It is a complete safe *output* screen model for the plan's scope (grid, cursor, capped scrollback, UTF-8, wide CJK, combining marks, SGR 16/256/truecolor, cursor movement/erase, alternate screen, autowrap). It has no input encoder, no selection/copy model, and no resize reflow; those must be built in-house. `alacritty_terminal` is not required for this scope.

17 requirement rows from golden byte fixtures: **11 SUPPORTED, 4 PARTIAL, 2 MISSING** (measured run `elapsed_ms=1`).

## Requirement x support matrix (measured)

Run `cargo run -j 1` or `cargo test -j 1 -- --nocapture` in this directory. Observed output:

| Requirement | Support | Measured evidence |
| --- | --- | --- |
| grid rows/cols + cursor | SUPPORTED | `abc\r\ndef` on 4x10: `cell(0,0)="a"`, `cell(1,0)="d"`, cursor `(1,3)`, `size=(4,10)` |
| scrollback with cap | SUPPORTED | 2x10 screen, cap 3, lines `L0..L9`: `scrollback_capacity()=3`, `scrollback_len()=3` (capped), visible `["L8","L9"]` |
| UTF-8 decoding | SUPPORTED | `héllo→` decoded, cursor col 6 |
| wide CJK cells | SUPPORTED | `日本語x`: `日` wide at cell 0, cell 1 empty + `is_wide_continuation()`, `本` at 2, `語` at 4, `x` at 6, cursor `(0,7)` |
| combining characters | SUPPORTED | `e\u{301}X`: cell 0 contents `"e\u{301}"`, `X` at cell 1, cursor `(0,2)` |
| SGR 16-color + bold/reset | SUPPORTED | `31` -> `Idx(1)`, bold+`31` -> `(Idx(1), true)`, `92` -> `Idx(10)`, `94` -> `Idx(12)`, reset -> `Default` |
| SGR 256-color | SUPPORTED | `38;5;196` -> `Idx(196)`, `48;5;21` bg -> `Idx(21)` |
| SGR truecolor | SUPPORTED | `38;2;12;34;56` -> `Rgb(12,34,56)`, `48;2;200;100;50` -> `Rgb(200,100,50)` |
| cursor movement + erase | SUPPORTED | CUP `2;3H` -> `(1,3)`; `2K`/`K`/`2J` and CUB `2D` produced expected cells |
| alternate screen + restore | SUPPORTED | `CSI ?1049h` shows `ALT`, `?1049l` restores `MAIN` |
| line wrap (DECAWM on/off) | PARTIAL | autowrap works (`abcdef` on 5 cols -> `abcde` / `f`); `CSI ?7l` is ignored (still wraps) and is reported via `unhandled_csi` callback (recorded, no corruption) |
| tab stops (default + HTS/TBC) | PARTIAL | default TAB -> col 8 works; `CSI 3 g` + `ESC H` custom stop at col 4 not honored (TAB still goes to col 8) |
| key encoding (arrows/F-keys/modifiers) | MISSING | no encoder API; only mode state exposed (`application_cursor`, `application_keypad`, `bracketed_paste`, mouse protocol mode/encoding) |
| resize (rows/cols + reflow) | PARTIAL | `set_size` works: grow 2x5 -> 4x8 preserves `abcde`; height shrink pushes rows to scrollback (`scrollback_len=2`, visible `R2`); width 10 -> 5 truncates `("0123456789","ABC")` to `("01234","ABC")` and regrow does not restore text (`reflow=false`) |
| selection + copy | MISSING | no selection range or copy API; only OSC 52 app-to-clipboard callback (`ESC ]52;c;SGVsbG8= BEL` -> `["c:SGVsbG8="]`) |
| bracketed paste (mode + encoder) | PARTIAL | parser tracks `DECSET/DECRST ?2004` (`on=true`, `off=true`); encoder must wrap input in `ESC[200~`/`ESC[201~` in-house |
| unsupported sequences recorded | SUPPORTED | unknown `?9999h`, CSI `99z`, OSC title: grid stays `OK`; `unhandled_csi` and `titles` callbacks capture them |

## What must be implemented in-house

1. **Key encoder** (MISSING): arrows, function keys, modifiers, application-cursor keypad mode (`ESC [ A` vs `ESC O A`), Ctrl/Alt combos, bracketed paste framing. `vt100` gives the mode flags; the encoder is pure input translation and belongs in the PTY/input layer.
2. **Selection + copy** (MISSING): selection range model over `Screen::cell(row, col)` (handle wide-char continuation cells, scrollback offset via `Screen::scrollback`/`set_scrollback`, wrapping rows via `row_wrapped`). OSC 52 clipboard callbacks can be wired to the same clipboard port.
3. **Resize reflow** (PARTIAL): width changes truncate/extend cells instead of re-wrapping wrapped rows. Acceptable for a fixed-size PTY pane if the UI refits the PTY to the same rows/cols; if the window is freely resizable, implement reflow or keep a stable PTY column count. `alacritty_terminal` would be the alternative only if reflow/DECAWM-off become hard requirements; it is heavier and has a less stable internal API.
4. **DECAWM off and custom tab stops** (PARTIAL): recorded as unhandled CSI, so the screen is never corrupted; add handling only if a target shell/TUI depends on them.

## Failure modes / notes

- Unknown sequences are surfaced through `Callbacks::unhandled_*` rather than written to the grid; attach a recorder (as this spike does) for diagnostics.
- `Screen::scrollback()` is the viewport scroll *offset*; stored scrollback rows are `scrollback_len()` and the cap is `scrollback_capacity()`.
- `vt100` 0.18.1 requires Rust 1.85; `Parser::new` takes `NonZeroU16` rows/cols. It is pure safe Rust (no `unsafe`).
- No clipboard, PTY, or font/glyph layer is included; rendering must use `unicode-width` semantics consistent with the crate's wide-cell layout.

## Reproduce

```powershell
cd spikes/terminal-emulator
cargo test -j 1 -- --nocapture
cargo run -j 1
```

## Versions and environment

- `vt100 = "0.18.1"` (resolved `0.18.1`, pulls `vte 0.15.0`, `unicode-width 0.2.3`), Rust 1.100.1, Windows.
- Standalone workspace (`[workspace]` in `Cargo.toml`); never joined to the root workspace.
