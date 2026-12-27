use super::{Hunk, HunkConflict, HunkConflictReason, HunkLine};

pub(super) fn split_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            lines.push(&bytes[start..=index]);
            start = index + 1;
        }
    }
    if start < bytes.len() {
        lines.push(&bytes[start..]);
    }
    lines
}

pub(super) fn lines_to_bytes(lines: &[Vec<u8>]) -> Vec<u8> {
    let total = lines.iter().map(Vec::len).sum::<usize>();
    let mut bytes = Vec::with_capacity(total);
    for line in lines {
        bytes.extend_from_slice(line);
    }
    bytes
}

pub(super) fn hunk_old_block(hunk: &Hunk) -> Vec<&[u8]> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(bytes) | HunkLine::Removed(bytes) => Some(bytes.as_slice()),
            HunkLine::Added(_) => None,
        })
        .collect()
}

pub(super) fn hunk_new_block(hunk: &Hunk) -> Vec<&[u8]> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(bytes) | HunkLine::Added(bytes) => Some(bytes.as_slice()),
            HunkLine::Removed(_) => None,
        })
        .collect()
}

pub(super) fn hunk_old_block_owned(hunk: &Hunk) -> Vec<Vec<u8>> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(bytes) | HunkLine::Removed(bytes) => Some(bytes.clone()),
            HunkLine::Added(_) => None,
        })
        .collect()
}

pub(super) fn hunk_new_block_owned(hunk: &Hunk) -> Vec<Vec<u8>> {
    hunk.lines
        .iter()
        .filter_map(|line| match line {
            HunkLine::Context(bytes) | HunkLine::Added(bytes) => Some(bytes.clone()),
            HunkLine::Removed(_) => None,
        })
        .collect()
}

pub(super) fn hunk_old_start_index(hunk: &Hunk) -> usize {
    if hunk.old_len == 0 {
        hunk.old_start
    } else {
        hunk.old_start.saturating_sub(1)
    }
}

pub(super) fn hunk_new_start_index(hunk: &Hunk) -> usize {
    if hunk.new_len == 0 {
        hunk.new_start
    } else {
        hunk.new_start.saturating_sub(1)
    }
}

pub(super) fn block_matches(lines: &[Vec<u8>], block: &[&[u8]], start: usize) -> bool {
    if start.saturating_add(block.len()) > lines.len() {
        return false;
    }
    block
        .iter()
        .enumerate()
        .all(|(offset, line)| lines[start + offset].as_slice() == *line)
}

pub(super) fn find_block(
    lines: &[Vec<u8>],
    block: &[&[u8]],
    expected: usize,
) -> Result<usize, HunkConflictReason> {
    if block.is_empty() {
        return if expected <= lines.len() {
            Ok(expected.min(lines.len()))
        } else {
            Err(HunkConflictReason::ContextMismatch)
        };
    }
    if block.len() > lines.len() {
        return Err(HunkConflictReason::ContextMismatch);
    }
    let max_start = lines.len() - block.len();
    let expected = expected.min(max_start);
    if block_matches(lines, block, expected) {
        return Ok(expected);
    }
    let mut best: Option<(usize, usize)> = None;
    let mut ambiguous = false;
    for start in 0..=max_start {
        if !block_matches(lines, block, start) {
            continue;
        }
        let distance = start.abs_diff(expected);
        match best {
            None => {
                best = Some((distance, start));
                ambiguous = false;
            }
            Some((best_distance, _)) if distance < best_distance => {
                best = Some((distance, start));
                ambiguous = false;
            }
            Some((best_distance, _)) if distance == best_distance => ambiguous = true,
            Some(_) => {}
        }
    }
    match best {
        Some(_) if ambiguous => Err(HunkConflictReason::AmbiguousContext),
        Some((_, start)) => Ok(start),
        None => Err(HunkConflictReason::ContextMismatch),
    }
}

pub(super) fn forward_hunks(
    lines: &mut Vec<Vec<u8>>,
    hunks: &[Hunk],
    applied: &mut Vec<usize>,
    conflicts: &mut Vec<HunkConflict>,
) {
    let mut shift_add = 0usize;
    let mut shift_sub = 0usize;
    for (index, hunk) in hunks.iter().enumerate() {
        let base = hunk_old_start_index(hunk);
        let expected = base
            .saturating_add(shift_add)
            .saturating_sub(shift_sub)
            .min(lines.len());
        let old_block = hunk_old_block(hunk);
        let new_block = hunk_new_block_owned(hunk);
        match find_block(lines, &old_block, expected) {
            Ok(start) => {
                let old_count = old_block.len();
                let new_count = new_block.len();
                lines.splice(start..start + old_count, new_block);
                applied.push(index);
                if new_count > old_count {
                    shift_add = shift_add.saturating_add(new_count - old_count);
                } else {
                    shift_sub = shift_sub.saturating_add(old_count - new_count);
                }
            }
            Err(reason) => conflicts.push(HunkConflict {
                hunk_index: index,
                reason,
            }),
        }
    }
}

pub(super) fn reverse_hunks(
    lines: &mut Vec<Vec<u8>>,
    hunks: &[Hunk],
    applied: &mut Vec<usize>,
    conflicts: &mut Vec<HunkConflict>,
) {
    for index in (0..hunks.len()).rev() {
        let hunk = &hunks[index];
        let expected = hunk_new_start_index(hunk).min(lines.len());
        let new_block = hunk_new_block(hunk);
        let old_block = hunk_old_block_owned(hunk);
        match find_block(lines, &new_block, expected) {
            Ok(start) => {
                let new_count = new_block.len();
                lines.splice(start..start + new_count, old_block);
                applied.push(index);
            }
            Err(reason) => conflicts.push(HunkConflict {
                hunk_index: index,
                reason,
            }),
        }
    }
    applied.sort_unstable();
    conflicts.sort_by_key(|conflict| conflict.hunk_index);
}
