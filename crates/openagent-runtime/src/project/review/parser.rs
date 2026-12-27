use super::{FileChangeKind, Hunk, HunkLine, ReviewError, UnifiedDiffFile, split_lines};

/// [`parse_git_diff`] to inspect multi-file diffs.
pub fn parse_hunks(diff: &[u8]) -> Result<Vec<Hunk>, ReviewError> {
    let mut files = parse_git_diff(diff)?;
    if files.len() > 1 {
        return Err(ReviewError::InvalidDiff(format!(
            "expected a single-file diff, found {} files",
            files.len()
        )));
    }
    Ok(files.pop().map(|file| file.hunks).unwrap_or_default())
}

struct ActiveHunk {
    hunk: Hunk,
    old_seen: usize,
    new_seen: usize,
}

impl ActiveHunk {
    fn new(hunk: Hunk) -> Self {
        Self {
            hunk,
            old_seen: 0,
            new_seen: 0,
        }
    }

    fn complete(&self) -> bool {
        self.old_seen == self.hunk.old_len && self.new_seen == self.hunk.new_len
    }

    fn mark_no_newline(&mut self) -> Result<(), ReviewError> {
        let Some(line) = self.hunk.lines.last_mut() else {
            return Err(ReviewError::InvalidHunk(
                "'\\ No newline at end of file' marker has no preceding line".to_owned(),
            ));
        };
        let bytes = line.bytes_mut();
        if bytes.last() == Some(&b'\n') {
            let _ = bytes.pop();
            Ok(())
        } else {
            Err(ReviewError::InvalidHunk(
                "'\\ No newline at end of file' marker follows a line without a terminator"
                    .to_owned(),
            ))
        }
    }
}

struct FileBuilder {
    old_path: Option<String>,
    new_path: Option<String>,
    old_seen: bool,
    new_seen: bool,
    old_null: bool,
    new_null: bool,
    rename_from: Option<String>,
    rename_to: Option<String>,
    is_new: bool,
    is_deleted: bool,
    binary: bool,
    hunks: Vec<Hunk>,
}

impl FileBuilder {
    fn new() -> Self {
        Self {
            old_path: None,
            new_path: None,
            old_seen: false,
            new_seen: false,
            old_null: false,
            new_null: false,
            rename_from: None,
            rename_to: None,
            is_new: false,
            is_deleted: false,
            binary: false,
            hunks: Vec::new(),
        }
    }
}

fn ensure_builder(builder: &mut Option<FileBuilder>) -> &mut FileBuilder {
    builder.get_or_insert_with(FileBuilder::new)
}

fn finalize_file(
    builder: &mut Option<FileBuilder>,
    files: &mut Vec<UnifiedDiffFile>,
) -> Result<(), ReviewError> {
    let Some(mut current) = builder.take() else {
        return Ok(());
    };
    let has_any = current.old_seen
        || current.new_seen
        || current.rename_from.is_some()
        || current.rename_to.is_some()
        || current.is_new
        || current.is_deleted
        || current.binary
        || !current.hunks.is_empty();
    if !has_any {
        return Ok(());
    }
    let kind = if let Some(from) = current.rename_from.take() {
        if current.rename_to.is_none() {
            return Err(ReviewError::InvalidDiff(
                "rename header is missing its destination".to_owned(),
            ));
        }
        FileChangeKind::Renamed { from }
    } else if current.is_new || current.old_null {
        FileChangeKind::Added
    } else if current.is_deleted || current.new_null {
        FileChangeKind::Deleted
    } else {
        FileChangeKind::Modified
    };
    let old_path = if current.old_null {
        None
    } else {
        current.old_path.take()
    };
    let new_path = if current.new_null {
        None
    } else {
        current.new_path.take()
    };
    let path = match &kind {
        FileChangeKind::Added => new_path.clone().or_else(|| old_path.clone()),
        FileChangeKind::Deleted => old_path.clone().or_else(|| new_path.clone()),
        FileChangeKind::Renamed { .. } => current
            .rename_to
            .take()
            .or_else(|| new_path.clone())
            .or_else(|| old_path.clone()),
        FileChangeKind::Modified => new_path.clone().or_else(|| old_path.clone()),
    };
    let Some(path) = path else {
        return Err(ReviewError::InvalidDiff(
            "diff entry does not name a file path".to_owned(),
        ));
    };
    files.push(UnifiedDiffFile {
        old_path,
        new_path,
        path,
        kind,
        hunks: current.hunks,
        binary: current.binary,
    });
    Ok(())
}

fn strip_line_ending(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

fn parse_range(spec: &str) -> Result<(usize, usize), ReviewError> {
    if let Some((start, len)) = spec.split_once(',') {
        let start = start
            .parse::<usize>()
            .map_err(|_| ReviewError::InvalidHunk(format!("invalid hunk start {start:?}")))?;
        let len = len
            .parse::<usize>()
            .map_err(|_| ReviewError::InvalidHunk(format!("invalid hunk length {len:?}")))?;
        Ok((start, len))
    } else {
        let start = spec
            .parse::<usize>()
            .map_err(|_| ReviewError::InvalidHunk(format!("invalid hunk start {spec:?}")))?;
        Ok((start, 1))
    }
}

fn parse_hunk_header(line: &[u8]) -> Result<Hunk, ReviewError> {
    let text = std::str::from_utf8(line)
        .map_err(|_| ReviewError::InvalidHunk("hunk header is not UTF-8".to_owned()))?;
    let rest = text
        .strip_prefix("@@ ")
        .ok_or_else(|| ReviewError::InvalidHunk(format!("malformed hunk header {text:?}")))?;
    let (ranges, _section) = rest
        .split_once(" @@")
        .ok_or_else(|| ReviewError::InvalidHunk(format!("malformed hunk header {text:?}")))?;
    let mut parts = ranges.split(' ');
    let old = parts
        .next()
        .ok_or_else(|| ReviewError::InvalidHunk("hunk header is missing old range".to_owned()))?;
    let new = parts
        .next()
        .ok_or_else(|| ReviewError::InvalidHunk("hunk header is missing new range".to_owned()))?;
    if parts.next().is_some() {
        return Err(ReviewError::InvalidHunk(format!(
            "unexpected trailing tokens in hunk ranges {ranges:?}"
        )));
    }
    let old = old
        .strip_prefix('-')
        .ok_or_else(|| ReviewError::InvalidHunk(format!("old range {old:?} lacks '-'")))?;
    let new = new
        .strip_prefix('+')
        .ok_or_else(|| ReviewError::InvalidHunk(format!("new range {new:?} lacks '+'")))?;
    let (old_start, old_len) = parse_range(old)?;
    let (new_start, new_len) = parse_range(new)?;
    Ok(Hunk {
        old_start,
        old_len,
        new_start,
        new_len,
        lines: Vec::new(),
    })
}

fn unquote_git_path(raw: &str) -> Result<String, ReviewError> {
    if !raw.starts_with('"') {
        return Ok(raw.to_owned());
    }
    if !raw.ends_with('"') || raw.len() < 2 {
        return Err(ReviewError::InvalidDiff(format!(
            "unterminated quoted diff path {raw:?}"
        )));
    }
    let inner = &raw[1..raw.len() - 1];
    let mut decoded = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            decoded.push(ch);
            continue;
        }
        let Some(escaped) = chars.next() else {
            return Err(ReviewError::InvalidDiff(format!(
                "dangling escape in quoted diff path {raw:?}"
            )));
        };
        match escaped {
            'n' => decoded.push('\n'),
            'r' => decoded.push('\r'),
            't' => decoded.push('\t'),
            '"' => decoded.push('"'),
            '\\' => decoded.push('\\'),
            '0'..='7' => {
                let mut value = escaped.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    let next = chars.peek().copied();
                    if let Some(digit) = next.filter(|candidate| matches!(*candidate, '0'..='7')) {
                        let _ = chars.next();
                        value = value * 8 + digit.to_digit(8).unwrap_or(0);
                    } else {
                        break;
                    }
                }
                if let Some(decoded_char) = char::from_u32(value) {
                    decoded.push(decoded_char);
                }
            }
            other => decoded.push(other),
        }
    }
    Ok(decoded)
}

fn parse_diff_header_path(raw: &str, kind_prefix: char) -> Result<Option<String>, ReviewError> {
    let trimmed = raw.split('\t').next().unwrap_or(raw).trim_end_matches('\r');
    if trimmed == "/dev/null" {
        return Ok(None);
    }
    let unquoted = unquote_git_path(trimmed)?;
    let prefix = if kind_prefix == 'a' { "a/" } else { "b/" };
    let stripped = unquoted.strip_prefix(prefix).unwrap_or(&unquoted);
    if stripped.trim().is_empty() {
        return Err(ReviewError::InvalidDiff(
            "diff header contains an empty path".to_owned(),
        ));
    }
    Ok(Some(stripped.to_owned()))
}

/// Parses a git-style unified diff into per-file entries with inferred paths,
/// kinds, and line-level hunks. Binary entries carry no hunks and set
/// [`UnifiedDiffFile::binary`].
pub fn parse_git_diff(diff: &[u8]) -> Result<Vec<UnifiedDiffFile>, ReviewError> {
    let raw_lines = split_lines(diff);
    let mut files = Vec::new();
    let mut builder: Option<FileBuilder> = None;
    let mut active: Option<ActiveHunk> = None;
    let mut index = 0usize;
    while index < raw_lines.len() {
        let raw = raw_lines[index];
        if let Some(mut hunk) = active.take() {
            if !hunk.complete() {
                match raw.first().copied() {
                    Some(b' ') => {
                        hunk.hunk.lines.push(HunkLine::Context(raw[1..].to_vec()));
                        hunk.old_seen = hunk.old_seen.saturating_add(1);
                        hunk.new_seen = hunk.new_seen.saturating_add(1);
                    }
                    Some(b'+') => {
                        hunk.hunk.lines.push(HunkLine::Added(raw[1..].to_vec()));
                        hunk.new_seen = hunk.new_seen.saturating_add(1);
                    }
                    Some(b'-') => {
                        hunk.hunk.lines.push(HunkLine::Removed(raw[1..].to_vec()));
                        hunk.old_seen = hunk.old_seen.saturating_add(1);
                    }
                    Some(b'\\') => hunk.mark_no_newline()?,
                    _ => {
                        return Err(ReviewError::InvalidHunk(format!(
                            "unexpected line inside hunk before line {}",
                            index + 1
                        )));
                    }
                }
                active = Some(hunk);
                index += 1;
                continue;
            }
            if raw.first().copied() == Some(b'\\') {
                hunk.mark_no_newline()?;
                active = Some(hunk);
                index += 1;
                continue;
            }
            hunk.hunk.validate()?;
            let Some(current_builder) = builder.as_mut() else {
                return Err(ReviewError::InvalidHunk(
                    "hunk appeared before any diff file header".to_owned(),
                ));
            };
            current_builder.hunks.push(hunk.hunk);
            continue;
        }

        let header_bytes = strip_line_ending(raw);
        let header = String::from_utf8_lossy(header_bytes);
        if header.starts_with("diff --git ") {
            finalize_file(&mut builder, &mut files)?;
            builder = Some(FileBuilder::new());
        } else if let Some(rest) = header.strip_prefix("--- ") {
            if builder
                .as_ref()
                .is_some_and(|entry| entry.old_seen || entry.new_seen || !entry.hunks.is_empty())
            {
                finalize_file(&mut builder, &mut files)?;
            }
            let entry = ensure_builder(&mut builder);
            entry.old_seen = true;
            match parse_diff_header_path(rest, 'a')? {
                Some(path) => entry.old_path = Some(path),
                None => entry.old_null = true,
            }
        } else if let Some(rest) = header.strip_prefix("+++ ") {
            let entry = ensure_builder(&mut builder);
            entry.new_seen = true;
            match parse_diff_header_path(rest, 'b')? {
                Some(path) => entry.new_path = Some(path),
                None => entry.new_null = true,
            }
        } else if header.starts_with("new file mode") {
            ensure_builder(&mut builder).is_new = true;
        } else if header.starts_with("deleted file mode") {
            ensure_builder(&mut builder).is_deleted = true;
        } else if let Some(rest) = header.strip_prefix("rename from ") {
            ensure_builder(&mut builder).rename_from = Some(rest.trim_end().to_owned());
        } else if let Some(rest) = header.strip_prefix("rename to ") {
            ensure_builder(&mut builder).rename_to = Some(rest.trim_end().to_owned());
        } else if header.starts_with("Binary files ") || header.as_ref() == "GIT binary patch" {
            ensure_builder(&mut builder).binary = true;
        } else if header.starts_with("@@ ") {
            let hunk = parse_hunk_header(header_bytes)?;
            active = Some(ActiveHunk::new(hunk));
        }
        index += 1;
    }
    if let Some(hunk) = active {
        if !hunk.complete() {
            return Err(ReviewError::InvalidHunk(format!(
                "hunk at end of diff is incomplete: expected -{},{} +{},{} lines, saw -{} +{}",
                hunk.hunk.old_start,
                hunk.hunk.old_len,
                hunk.hunk.new_start,
                hunk.hunk.new_len,
                hunk.old_seen,
                hunk.new_seen
            )));
        }
        hunk.hunk.validate()?;
        let Some(current_builder) = builder.as_mut() else {
            return Err(ReviewError::InvalidHunk(
                "hunk appeared before any diff file header".to_owned(),
            ));
        };
        current_builder.hunks.push(hunk.hunk);
    }
    finalize_file(&mut builder, &mut files)?;
    Ok(files)
}
