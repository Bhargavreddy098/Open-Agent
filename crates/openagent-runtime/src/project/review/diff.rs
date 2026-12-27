use super::{
    BTreeSet, ChangeOrigin, DIFF_CONTEXT_LINES, FileChange, FileChangeKind, Hunk, HunkLine,
    RENAME_SIMILARITY_PERCENT, Snapshot, split_lines,
};

/// Compares two snapshots and attributes every difference to `origin`.
///
/// Added, modified, and deleted paths are detected directly from the maps.
/// Exact-content renames and high-similarity renames (line overlap of at least
/// [`RENAME_SIMILARITY_PERCENT`]) are emitted as
/// [`FileChangeKind::Renamed`] with hunks for any content edits. No git
/// metadata, repository root, or filesystem access is required.
pub fn diff_snapshots(
    before: &Snapshot,
    after: &Snapshot,
    origin: ChangeOrigin,
) -> Vec<FileChange> {
    let paths: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let mut changes = Vec::new();
    let mut added: Vec<(&str, &[u8])> = Vec::new();
    let mut deleted: Vec<(&str, &[u8])> = Vec::new();
    for path in paths {
        match (before.get(path), after.get(path)) {
            (None, Some(after_bytes)) => {
                added.push((path.as_str(), after_bytes.as_slice()));
            }
            (Some(before_bytes), None) => {
                deleted.push((path.as_str(), before_bytes.as_slice()));
            }
            (Some(before_bytes), Some(after_bytes)) if before_bytes != after_bytes => {
                changes.push(FileChange::from_bytes(
                    path.clone(),
                    FileChangeKind::Modified,
                    Some(before_bytes.as_slice()),
                    Some(after_bytes.as_slice()),
                    origin.clone(),
                ));
            }
            _ => {}
        }
    }

    let mut used_deleted = vec![false; deleted.len()];
    let mut unmatched_added: Vec<(&str, &[u8])> = Vec::new();

    for (add_path, add_bytes) in added {
        let exact = deleted
            .iter()
            .enumerate()
            .find(|(index, (_, del_bytes))| !used_deleted[*index] && *del_bytes == add_bytes);
        if let Some((index, (del_path, del_bytes))) = exact {
            used_deleted[index] = true;
            changes.push(FileChange::from_bytes(
                add_path.to_owned(),
                FileChangeKind::Renamed {
                    from: (*del_path).to_owned(),
                },
                Some(*del_bytes),
                Some(add_bytes),
                origin.clone(),
            ));
        } else {
            unmatched_added.push((add_path, add_bytes));
        }
    }

    for (add_path, add_bytes) in unmatched_added {
        let mut best: Option<(usize, usize)> = None;
        for (index, (_, del_bytes)) in deleted.iter().enumerate() {
            if used_deleted[index] {
                continue;
            }
            let score = similarity_percent(del_bytes, add_bytes);
            if score < RENAME_SIMILARITY_PERCENT {
                continue;
            }
            let improves = match best {
                Some((_, best_score)) => score > best_score,
                None => true,
            };
            if improves {
                best = Some((index, score));
            }
        }
        if let Some((index, _)) = best {
            used_deleted[index] = true;
            let (del_path, del_bytes) = deleted[index];
            changes.push(FileChange::from_bytes(
                add_path.to_owned(),
                FileChangeKind::Renamed {
                    from: del_path.to_owned(),
                },
                Some(del_bytes),
                Some(add_bytes),
                origin.clone(),
            ));
        } else {
            changes.push(FileChange::from_bytes(
                add_path.to_owned(),
                FileChangeKind::Added,
                None,
                Some(add_bytes),
                origin.clone(),
            ));
        }
    }

    for (index, (del_path, del_bytes)) in deleted.iter().enumerate() {
        if !used_deleted[index] {
            changes.push(FileChange::from_bytes(
                (*del_path).to_owned(),
                FileChangeKind::Deleted,
                Some(*del_bytes),
                None,
                origin.clone(),
            ));
        }
    }
    changes.sort_by(|left, right| left.path.cmp(&right.path));
    drop(origin);
    changes
}

/// Attributes every difference between an expected snapshot and the current
/// snapshot to [`ChangeOrigin::External`].
///
/// Use this after an agent run when the current workspace differs from the
/// workspace state the run was expected to leave behind: unknown differences
/// are external edits (or user edits made outside the tracked editor flow).
pub fn detect_external_changes(expected: &Snapshot, current: &Snapshot) -> Vec<FileChange> {
    diff_snapshots(expected, current, ChangeOrigin::External)
}

/// Parses a git-style unified diff into hunks only.
///
/// Accepts either a bare `---`/`+++`/`@@` diff or a full `diff --git` entry.
/// Returns an error when the input contains more than one file; use

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditOp {
    Equal { old: usize, new: usize },
    Delete { old: usize },
    Insert { new: usize },
}

fn to_isize(value: usize) -> isize {
    isize::try_from(value).unwrap_or(isize::MAX)
}

fn to_usize(value: isize) -> usize {
    usize::try_from(value).unwrap_or(0)
}

fn frontier_at(frontier: &[isize], diagonal: isize, offset: isize) -> isize {
    usize::try_from(diagonal.saturating_add(offset))
        .ok()
        .and_then(|index| frontier.get(index))
        .copied()
        .unwrap_or(0)
}

fn myers_edits(old: &[Vec<u8>], new: &[Vec<u8>]) -> Vec<EditOp> {
    let old_len = old.len();
    let new_len = new.len();
    let max = old_len.saturating_add(new_len);
    if max == 0 {
        return Vec::new();
    }
    let offset = to_isize(max);
    let frontier_len = max.saturating_mul(2).saturating_add(1);
    let mut frontier = vec![0isize; frontier_len];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    'outer: for distance in 0..=max {
        trace.push(frontier.clone());
        let distance_i = to_isize(distance);
        let mut diagonal = -distance_i;
        while diagonal <= distance_i {
            let index = usize::try_from(diagonal.saturating_add(offset)).unwrap_or(0);
            let left = frontier_at(&frontier, diagonal - 1, offset);
            let right = frontier_at(&frontier, diagonal + 1, offset);
            let mut old_pos = if diagonal == -distance_i || (diagonal != distance_i && left < right)
            {
                right
            } else {
                left + 1
            };
            let mut new_pos = old_pos - diagonal;
            while new_pos >= 0
                && to_usize(old_pos) < old_len
                && to_usize(new_pos) < new_len
                && old[to_usize(old_pos)] == new[to_usize(new_pos)]
            {
                old_pos += 1;
                new_pos += 1;
            }
            if let Some(slot) = frontier.get_mut(index) {
                *slot = old_pos;
            }
            if to_usize(old_pos) >= old_len && to_usize(new_pos) >= new_len {
                break 'outer;
            }
            diagonal += 2;
        }
    }
    let mut old_pos = to_isize(old_len);
    let mut new_pos = to_isize(new_len);
    let mut reversed = Vec::new();
    let mut distance = to_isize(trace.len().saturating_sub(1));
    while distance >= 0 {
        let Some(frontier_row) = trace.get(to_usize(distance)) else {
            break;
        };
        let diagonal = old_pos - new_pos;
        let go_down = diagonal == -distance
            || (diagonal != distance
                && frontier_at(frontier_row, diagonal - 1, offset)
                    < frontier_at(frontier_row, diagonal + 1, offset));
        let prev_diagonal = if go_down { diagonal + 1 } else { diagonal - 1 };
        let prev_old = frontier_at(frontier_row, prev_diagonal, offset);
        let prev_new = prev_old - prev_diagonal;
        while old_pos > prev_old && new_pos > prev_new {
            old_pos -= 1;
            new_pos -= 1;
            reversed.push(EditOp::Equal {
                old: to_usize(old_pos),
                new: to_usize(new_pos),
            });
        }
        if distance > 0 {
            if old_pos == prev_old {
                new_pos -= 1;
                reversed.push(EditOp::Insert {
                    new: to_usize(new_pos),
                });
            } else {
                old_pos -= 1;
                reversed.push(EditOp::Delete {
                    old: to_usize(old_pos),
                });
            }
        }
        distance -= 1;
    }
    reversed.reverse();
    reversed
}

struct DiffRecord {
    old_at: usize,
    new_at: usize,
    line: HunkLine,
}

/// Computes line-level unified-diff hunks transforming `base` into `observed`.
///
/// Line endings are preserved byte-for-byte, including CRLF and files without
/// a trailing newline. Context lines are emitted on both sides of each change
/// and nearby changes are merged into one hunk.
pub fn diff_hunks(base: &[u8], observed: &[u8]) -> Vec<Hunk> {
    let old_lines: Vec<Vec<u8>> = split_lines(base).into_iter().map(Vec::from).collect();
    let new_lines: Vec<Vec<u8>> = split_lines(observed).into_iter().map(Vec::from).collect();
    let edits = myers_edits(&old_lines, &new_lines);
    let mut records: Vec<DiffRecord> = Vec::with_capacity(edits.len());
    let mut old_pos = 0usize;
    let mut new_pos = 0usize;
    for edit in &edits {
        match *edit {
            EditOp::Equal { old: old_index, .. } => {
                let line = old_lines.get(old_index).cloned().unwrap_or_default();
                records.push(DiffRecord {
                    old_at: old_pos,
                    new_at: new_pos,
                    line: HunkLine::Context(line),
                });
                old_pos = old_pos.saturating_add(1);
                new_pos = new_pos.saturating_add(1);
            }
            EditOp::Delete { old: old_index } => {
                let line = old_lines.get(old_index).cloned().unwrap_or_default();
                records.push(DiffRecord {
                    old_at: old_pos,
                    new_at: new_pos,
                    line: HunkLine::Removed(line),
                });
                old_pos = old_pos.saturating_add(1);
            }
            EditOp::Insert { new: new_index } => {
                let line = new_lines.get(new_index).cloned().unwrap_or_default();
                records.push(DiffRecord {
                    old_at: old_pos,
                    new_at: new_pos,
                    line: HunkLine::Added(line),
                });
                new_pos = new_pos.saturating_add(1);
            }
        }
    }
    let mut change_indices = Vec::new();
    for (record_index, record) in records.iter().enumerate() {
        if !matches!(record.line, HunkLine::Context(_)) {
            change_indices.push(record_index);
        }
    }
    if change_indices.is_empty() {
        return Vec::new();
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let last_record = records.len().saturating_sub(1);
    for change in change_indices {
        let start = change.saturating_sub(DIFF_CONTEXT_LINES);
        let end = change.saturating_add(DIFF_CONTEXT_LINES).min(last_record);
        if let Some(last) = ranges.last_mut() {
            if start <= last.1.saturating_add(1) {
                if end > last.1 {
                    last.1 = end;
                }
                continue;
            }
        }
        ranges.push((start, end));
    }
    let mut hunks = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        let mut old_len = 0usize;
        let mut new_len = 0usize;
        let mut lines = Vec::with_capacity(end.saturating_sub(start).saturating_add(1));
        for record in &records[start..=end] {
            match &record.line {
                HunkLine::Context(_) => {
                    old_len = old_len.saturating_add(1);
                    new_len = new_len.saturating_add(1);
                }
                HunkLine::Added(_) => new_len = new_len.saturating_add(1),
                HunkLine::Removed(_) => old_len = old_len.saturating_add(1),
            }
            lines.push(record.line.clone());
        }
        let old_start = records[start].old_at + usize::from(old_len > 0);
        let new_start = records[start].new_at + usize::from(new_len > 0);
        hunks.push(Hunk {
            old_start,
            old_len,
            new_start,
            new_len,
            lines,
        });
    }
    hunks
}

fn similarity_percent(old: &[u8], new: &[u8]) -> usize {
    let old_lines: Vec<Vec<u8>> = split_lines(old).into_iter().map(Vec::from).collect();
    let new_lines: Vec<Vec<u8>> = split_lines(new).into_iter().map(Vec::from).collect();
    let max_lines = old_lines.len().max(new_lines.len());
    if max_lines == 0 {
        return 100;
    }
    let edits = myers_edits(&old_lines, &new_lines);
    let equal = edits
        .iter()
        .filter(|edit| matches!(edit, EditOp::Equal { .. }))
        .count();
    equal.saturating_mul(100) / max_lines
}
