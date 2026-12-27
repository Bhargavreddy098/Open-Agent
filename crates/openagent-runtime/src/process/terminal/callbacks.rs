use super::{Callbacks, MAX_DIAGNOSTIC_CHARS, MAX_TITLE_CHARS, Screen};

#[derive(Debug)]
pub(super) struct HostCallbacks {
    pub(super) title: Option<String>,
    pub(super) icon_name: Option<String>,
    pub(super) bell_count: u32,
    pub(super) visual_bell_count: u32,
    pub(super) pending_resize: Option<(u16, u16)>,
    pub(super) diagnostics: Vec<String>,
    pub(super) dropped_diagnostics: u64,
    pub(super) unsupported_count: u64,
    diagnostics_cap: usize,
}

impl HostCallbacks {
    pub(super) const fn new(diagnostics_cap: usize) -> Self {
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
