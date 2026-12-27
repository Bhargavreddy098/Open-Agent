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
