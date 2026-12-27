use super::*;

#[test]
fn clean_apply_preserves_exact_bytes() -> TestResult {
    let base: &[u8] = b"first\r\nsecond\r\nthird\r\n";
    let observed: &[u8] = b"first\r\nSECOND\r\nthird\r\nfourth";
    let change = modified_change("src/crlf.txt", base, observed);
    assert_eq!(change.base_hash, Some(sha256_hex(base)));
    assert_eq!(change.observed_hash, Some(sha256_hex(observed)));
    assert_ne!(change.hunks, Vec::<Hunk>::new());

    let applied = change.apply_checked(Some(base))?;
    assert_eq!(applied.as_deref(), Some(observed));
    let reverted = change.revert_checked(applied.as_deref())?;
    assert_eq!(reverted.as_deref(), Some(base));
    Ok(())
}

#[test]
fn parses_git_style_diff_and_applies_exact_bytes() -> TestResult {
    let diff = b"diff --git a/src/a.txt b/src/a.txt\n\
--- a/src/a.txt\n\
+++ b/src/a.txt\n\
@@ -1,3 +1,3 @@\n\
\x20alpha\n\
-old\n\
+new\n\
\x20omega\n";
    let base: &[u8] = b"alpha\nold\nomega\n";
    let observed: &[u8] = b"alpha\nnew\nomega\n";
    let change = FileChange::from_git_diff(diff, Some(base), Some(observed), agent_origin())?;
    assert_eq!(change.path, "src/a.txt");
    assert_eq!(change.kind, FileChangeKind::Modified);
    assert_eq!(change.hunks.len(), 1);
    assert_eq!(change.apply_checked(Some(base))?.as_deref(), Some(observed));
    assert_eq!(
        change.revert_checked(Some(observed))?.as_deref(),
        Some(base)
    );
    Ok(())
}

#[test]
fn parses_no_newline_markers_and_headers() -> TestResult {
    let diff = b"--- a/notes.txt\n\
+++ b/notes.txt\n\
@@ -1,2 +1,2 @@\n\
\x20one\n\
-two\n\
\\ No newline at end of file\n\
+TWO\n\
\\ No newline at end of file\n";
    let base: &[u8] = b"one\ntwo";
    let observed: &[u8] = b"one\nTWO";
    let change = FileChange::from_unified_diff(
        "notes.txt",
        FileChangeKind::Modified,
        Some(base),
        Some(observed),
        agent_origin(),
        diff,
    )?;
    assert_eq!(change.hunks.len(), 1);
    let Some(hunk) = change.hunks.first() else {
        return Err(test_error("missing parsed hunk"));
    };
    let removed_tail = match hunk.lines.get(1) {
        Some(HunkLine::Removed(bytes)) => bytes.as_slice(),
        _ => return Err(test_error("expected removed line in hunk")),
    };
    assert_eq!(removed_tail, b"two");
    let added_tail = match hunk.lines.get(2) {
        Some(HunkLine::Added(bytes)) => bytes.as_slice(),
        _ => return Err(test_error("expected added line in hunk")),
    };
    assert_eq!(added_tail, b"TWO");
    assert_eq!(change.apply_checked(Some(base))?.as_deref(), Some(observed));
    Ok(())
}

#[test]
fn parses_added_deleted_and_renamed_git_entries() -> TestResult {
    let new_file = b"diff --git a/new.txt b/new.txt\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/new.txt\n\
@@ -0,0 +1 @@\n\
+hello\n";
    let files = parse_git_diff(new_file)?;
    let Some(entry) = files.first() else {
        return Err(test_error("missing added entry"));
    };
    assert_eq!(entry.path, "new.txt");
    assert_eq!(entry.kind, FileChangeKind::Added);
    assert_eq!(entry.old_path, None);
    assert_eq!(entry.new_path.as_deref(), Some("new.txt"));

    let deleted = b"diff --git a/old.txt b/old.txt\n\
deleted file mode 100644\n\
--- a/old.txt\n\
+++ /dev/null\n\
@@ -1 +0,0 @@\n\
-bye\n";
    let files = parse_git_diff(deleted)?;
    let Some(entry) = files.first() else {
        return Err(test_error("missing deleted entry"));
    };
    assert_eq!(entry.path, "old.txt");
    assert_eq!(entry.kind, FileChangeKind::Deleted);
    assert_eq!(entry.new_path, None);

    let renamed = b"diff --git a/from.txt b/to.txt\n\
similarity index 80%\n\
rename from from.txt\n\
rename to to.txt\n\
--- a/from.txt\n\
+++ b/to.txt\n\
@@ -1 +1 @@\n\
-old\n\
+new\n";
    let files = parse_git_diff(renamed)?;
    let Some(entry) = files.first() else {
        return Err(test_error("missing renamed entry"));
    };
    assert_eq!(entry.path, "to.txt");
    assert_eq!(
        entry.kind,
        FileChangeKind::Renamed {
            from: "from.txt".to_owned()
        }
    );
    Ok(())
}

#[test]
fn malformed_hunk_is_rejected() -> TestResult {
    let diff = b"--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n only-one\n";
    let result = parse_git_diff(diff);
    match result {
        Err(ReviewError::InvalidHunk(_)) => Ok(()),
        other => Err(test_error(&format!(
            "expected invalid hunk error, got {other:?}"
        ))),
    }
}
