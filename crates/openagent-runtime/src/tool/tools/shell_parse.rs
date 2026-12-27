pub(super) fn has_unsafe_redirection(command: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut chars = command.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '\'' if !in_double => in_single = true,
            '"' => in_double = !in_double,
            '>' if !in_double => {
                let mut target_start = idx + ch.len_utf8();
                if let Some(&(_, next_ch)) = chars.peek().filter(|&&(_, c)| c == '>' || c == '|') {
                    chars.next();
                    target_start += next_ch.len_utf8();
                }
                let rest = command.get(target_start..).unwrap_or("");
                if !is_safe_redirect_target(rest) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn is_safe_redirect_target(rest: &str) -> bool {
    let trimmed = rest.trim_start();
    if let Some(after_fd) = trimmed
        .strip_prefix("&1")
        .or_else(|| trimmed.strip_prefix("&2"))
        .or_else(|| trimmed.strip_prefix("&-"))
    {
        return after_fd.chars().next().is_none_or(is_redirect_delimiter);
    }
    let token_end = trimmed.find(is_redirect_delimiter).unwrap_or(trimmed.len());
    let raw_token = trimmed.get(..token_end).unwrap_or("");
    let unquoted = strip_outer_quotes(raw_token).to_ascii_lowercase();
    matches!(unquoted.as_str(), "/dev/null" | "nul" | "$null")
}

fn is_redirect_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, ';' | '|' | '&' | ')')
}

fn strip_outer_quotes(s: &str) -> &str {
    if let Some(inner) = s.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        return inner;
    }
    if let Some(inner) = s.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        return inner;
    }
    s
}

pub(super) fn split_unquoted_segments(command: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut seg_start = 0;
    let mut chars = command.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '\'' if !in_double => in_single = true,
            '"' => in_double = !in_double,
            ';' | '|' | '&' | '\n' | '\r' | '(' | ')' | '`' if !in_double => {
                push_trimmed_segment(command, seg_start, idx, &mut segments);
                let double_op = (ch == '|' || ch == '&')
                    && chars.peek().is_some_and(|&(_, next_ch)| next_ch == ch);
                if double_op {
                    chars.next();
                    seg_start = idx + ch.len_utf8() * 2;
                } else {
                    seg_start = idx + ch.len_utf8();
                }
            }
            '$' if !in_double && chars.peek().is_some_and(|&(_, next_ch)| next_ch == '(') => {
                push_trimmed_segment(command, seg_start, idx, &mut segments);
                chars.next();
                seg_start = idx + ch.len_utf8() + '('.len_utf8();
            }
            _ => {}
        }
    }
    if let Some(tail) = command.get(seg_start..) {
        let trimmed = tail.trim();
        if !trimmed.is_empty() {
            segments.push(trimmed);
        }
    }
    segments
}

fn push_trimmed_segment<'a>(command: &'a str, start: usize, end: usize, out: &mut Vec<&'a str>) {
    if let Some(slice) = command.get(start..end) {
        let trimmed = slice.trim();
        if !trimmed.is_empty() {
            out.push(trimmed);
        }
    }
}

pub(super) fn tokenize_segment(segment: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut in_token = false;

    for ch in segment.chars() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
            continue;
        }
        if escaped {
            current.push(ch);
            escaped = false;
            in_token = true;
            continue;
        }
        match ch {
            '\\' => {
                escaped = true;
                in_token = true;
            }
            '\'' if !in_double => {
                in_single = true;
                in_token = true;
            }
            '"' => {
                in_double = !in_double;
                in_token = true;
            }
            c if c.is_whitespace() && !in_double => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            c => {
                current.push(c);
                in_token = true;
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    tokens
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn command_basename(token: &str) -> String {
    let base = token
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(token)
        .to_ascii_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_owned()
}

pub(super) fn skip_command_wrappers(tokens: &[String]) -> &[String] {
    let mut idx = 0;
    while let Some(tok) = tokens.get(idx) {
        if is_env_assignment(tok) {
            idx += 1;
            continue;
        }
        let base = command_basename(tok);
        if matches!(
            base.as_str(),
            "env" | "command" | "exec" | "sudo" | "nohup" | "time"
        ) {
            idx += 1;
            continue;
        }
        break;
    }
    tokens.get(idx..).unwrap_or(&[])
}
