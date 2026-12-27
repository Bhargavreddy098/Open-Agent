use super::*;

#[test]
fn user_edit_after_agent_refuses_revert() -> TestResult {
    let base: &[u8] = b"one\ntwo\nthree\n";
    let agent: &[u8] = b"one\nAGENT\nthree\n";
    let user: &[u8] = b"one\nUSER\nthree\n";
    let change = modified_change("src/app.txt", base, agent);
    let applied = change.apply_checked(Some(base))?;
    assert_eq!(applied.as_deref(), Some(agent));

    match change.revert_checked(Some(user)) {
        Err(ReviewError::StaleObserved { expected, actual }) => {
            assert_eq!(expected, Some(sha256_hex(agent)));
            assert_eq!(actual, Some(sha256_hex(user)));
        }
        other => {
            return Err(test_error(&format!(
                "expected stale observed refusal, got {other:?}"
            )));
        }
    }

    let unrelated_user_edit: &[u8] = b"USER\none\nAGENT\nthree\n";
    match change.revert_checked(Some(unrelated_user_edit)) {
        Err(ReviewError::StaleObserved { .. }) => {}
        other => {
            return Err(test_error(&format!(
                "expected stale observed refusal for unrelated edit, got {other:?}"
            )));
        }
    }

    let user_change = FileChange::from_bytes(
        "src/app.txt",
        FileChangeKind::Modified,
        Some(base),
        Some(user),
        ChangeOrigin::UserEditor,
    );
    match user_change.revert_agent_checked(Some(user)) {
        Err(ReviewError::NotAgentOrigin(ChangeOrigin::UserEditor)) => Ok(()),
        other => Err(test_error(&format!(
            "expected non-agent origin refusal, got {other:?}"
        ))),
    }
}

#[test]
fn stale_apply_and_context_conflict_are_refused() -> TestResult {
    let base: &[u8] = b"alpha\nbeta\ngamma\n";
    let observed: &[u8] = b"alpha\nBETA\ngamma\n";
    let external: &[u8] = b"alpha\nbeta\ngamma\nexternal\n";
    let change = modified_change("src/stale.txt", base, observed);
    match change.apply_checked(Some(external)) {
        Err(ReviewError::StaleBase { expected, actual }) => {
            assert_eq!(expected, Some(sha256_hex(base)));
            assert_eq!(actual, Some(sha256_hex(external)));
        }
        other => {
            return Err(test_error(&format!(
                "expected stale base refusal, got {other:?}"
            )));
        }
    }

    let broken = FileChange {
        path: "src/stale.txt".to_owned(),
        kind: FileChangeKind::Modified,
        base_hash: Some(sha256_hex(base)),
        observed_hash: Some(sha256_hex(observed)),
        origin: agent_origin(),
        hunks: diff_hunks(
            b"unrelated\nnetwork\nlines\n",
            b"unrelated\nCHANGED\nlines\n",
        ),
    };
    match broken.apply_checked(Some(base)) {
        Err(ReviewError::HunkConflict {
            hunk_index: 0,
            reason: HunkConflictReason::ContextMismatch,
        }) => Ok(()),
        other => Err(test_error(&format!(
            "expected hunk conflict refusal, got {other:?}"
        ))),
    }
}

#[test]
fn external_edit_between_diff_and_revert_is_refused() -> TestResult {
    let base: &[u8] = b"line one\nline two\nline three\n";
    let agent: &[u8] = b"line one\nline two agent\nline three\n";
    let external: &[u8] = b"line one\nline two agent\nline three\nexternal\n";
    let change = modified_change("src/ext.txt", base, agent);
    match change.revert_checked(Some(external)) {
        Err(ReviewError::StaleObserved { expected, actual }) => {
            assert_eq!(expected, Some(sha256_hex(agent)));
            assert_eq!(actual, Some(sha256_hex(external)));
            Ok(())
        }
        other => Err(test_error(&format!(
            "expected external edit refusal, got {other:?}"
        ))),
    }
}

#[test]
fn mixed_hunks_apply_and_revert_without_overwriting_user_edits() -> TestResult {
    let mut base_text = String::new();
    for index in 1..=20 {
        let _ = writeln!(base_text, "line{index:02}");
    }
    let agent_text = base_text
        .replace("line03\n", "agent03\n")
        .replace("line17\n", "agent17\n");
    let base = base_text.as_bytes();
    let agent = agent_text.as_bytes();
    let change = modified_change("src/mixed.txt", base, agent);
    assert_eq!(change.hunks.len(), 2);

    let user_before_apply = base_text.replace("line17\n", "user17\n");
    let user_before_apply = user_before_apply.as_bytes();
    let report = change.apply_hunks(Some(user_before_apply))?;
    assert_eq!(report.applied_hunks, vec![0]);
    assert_eq!(report.conflicts.len(), 1);
    let Some(conflict) = report.conflicts.first() else {
        return Err(test_error("expected one apply conflict"));
    };
    assert_eq!(conflict.hunk_index, 1);
    assert_eq!(conflict.reason, HunkConflictReason::ContextMismatch);
    assert!(!report.complete);
    assert!(report.input_hash_mismatch.is_some());
    let expected_mixed = base_text
        .replace("line03\n", "agent03\n")
        .replace("line17\n", "user17\n");
    assert_eq!(report.bytes.as_deref(), Some(expected_mixed.as_bytes()));

    let mixed_after_agent = agent_text.replace("agent17\n", "user17\n");
    let mixed_after_agent = mixed_after_agent.as_bytes();
    let revert_report = change.revert_hunks(Some(mixed_after_agent))?;
    assert_eq!(revert_report.applied_hunks, vec![0]);
    assert_eq!(revert_report.conflicts.len(), 1);
    let Some(conflict) = revert_report.conflicts.first() else {
        return Err(test_error("expected one revert conflict"));
    };
    assert_eq!(conflict.hunk_index, 1);
    assert_eq!(conflict.reason, HunkConflictReason::ContextMismatch);
    assert!(!revert_report.complete);
    let expected_reverted_mixed = base_text.replace("line17\n", "user17\n");
    assert_eq!(
        revert_report.bytes.as_deref(),
        Some(expected_reverted_mixed.as_bytes())
    );

    let user_elsewhere = agent_text.replace("line10\n", "user-far-away\n");
    let user_elsewhere = user_elsewhere.as_bytes();
    let clean_revert = change.revert_hunks(Some(user_elsewhere))?;
    assert_eq!(clean_revert.applied_hunks, vec![0, 1]);
    assert_eq!(clean_revert.conflicts, Vec::<HunkConflict>::new());
    assert!(!clean_revert.complete);
    assert!(clean_revert.input_hash_mismatch.is_some());
    assert!(clean_revert.result_hash_mismatch.is_some());
    let expected_outside = base_text.replace("line10\n", "user-far-away\n");
    assert_eq!(
        clean_revert.bytes.as_deref(),
        Some(expected_outside.as_bytes())
    );
    Ok(())
}

#[test]
fn snapshot_handles_delete_vs_edit_and_recreated_delete() -> TestResult {
    let mut before = Snapshot::new();
    before.insert("remove.txt".to_owned(), b"alpha\nbeta\n".to_vec());
    before.insert("edit.txt".to_owned(), b"one\ntwo\n".to_vec());
    let mut after = Snapshot::new();
    after.insert("edit.txt".to_owned(), b"one\nTWO\n".to_vec());

    let changes = diff_snapshots(&before, &after, agent_origin());
    assert_eq!(changes.len(), 2);
    let Some(removed) = changes.iter().find(|change| change.path == "remove.txt") else {
        return Err(test_error("missing deleted change"));
    };
    assert_eq!(removed.kind, FileChangeKind::Deleted);
    assert_eq!(removed.base_hash, Some(sha256_hex(b"alpha\nbeta\n")));
    assert_eq!(removed.observed_hash, None);
    let Some(edited) = changes.iter().find(|change| change.path == "edit.txt") else {
        return Err(test_error("missing modified change"));
    };
    assert_eq!(edited.kind, FileChangeKind::Modified);

    let base: &[u8] = b"alpha\nbeta\n";
    assert_eq!(removed.apply_checked(Some(base))?, None);
    assert_eq!(removed.revert_checked(None)?.as_deref(), Some(base));

    let edited_before_delete: &[u8] = b"alpha\nUSER\n";
    match removed.apply_checked(Some(edited_before_delete)) {
        Err(ReviewError::StaleBase { .. }) => {}
        other => {
            return Err(test_error(&format!(
                "expected delete refusal after edit, got {other:?}"
            )));
        }
    }

    let recreated: &[u8] = b"recreated externally\n";
    let report = removed.revert_hunks(Some(recreated))?;
    assert!(!report.complete);
    assert_eq!(report.applied_hunks, Vec::<usize>::new());
    assert!(report.input_hash_mismatch.is_some());
    assert_eq!(report.bytes.as_deref(), Some(recreated));
    let Some(conflict) = report.conflicts.first() else {
        return Err(test_error(
            "expected whole-file conflict for recreated file",
        ));
    };
    assert_eq!(conflict.reason, HunkConflictReason::WholeFileMismatch);
    Ok(())
}

#[test]
fn added_file_round_trips_through_absence() -> TestResult {
    let added_bytes: &[u8] = b"new\nfile\n";
    let change = FileChange::from_bytes(
        "docs/new.md",
        FileChangeKind::Added,
        None,
        Some(added_bytes),
        agent_origin(),
    );
    assert_eq!(change.apply_checked(None)?.as_deref(), Some(added_bytes));
    assert_eq!(change.revert_checked(Some(added_bytes))?, None);
    assert_eq!(change.base_hash, None);
    assert_eq!(change.observed_hash, Some(sha256_hex(added_bytes)));
    Ok(())
}

#[test]
fn snapshot_detects_exact_and_edited_renames() -> TestResult {
    let mut before = Snapshot::new();
    before.insert("old.txt".to_owned(), b"moved content\n".to_vec());
    let mut after = Snapshot::new();
    after.insert("new.txt".to_owned(), b"moved content\n".to_vec());
    let changes = diff_snapshots(&before, &after, agent_origin());
    assert_eq!(changes.len(), 1);
    let Some(moved) = changes.first() else {
        return Err(test_error("missing exact rename"));
    };
    assert_eq!(moved.path, "new.txt");
    assert_eq!(
        moved.kind,
        FileChangeKind::Renamed {
            from: "old.txt".to_owned()
        }
    );
    assert_eq!(moved.rename_from(), Some("old.txt"));
    assert_eq!(moved.base_hash, moved.observed_hash);
    assert_eq!(moved.hunks, Vec::<Hunk>::new());

    let mut before = Snapshot::new();
    before.insert("old-edited.txt".to_owned(), b"a\nb\nc\nd\n".to_vec());
    let mut after = Snapshot::new();
    after.insert("new-edited.txt".to_owned(), b"a\nb\nc\nD\n".to_vec());
    let changes = diff_snapshots(&before, &after, agent_origin());
    assert_eq!(changes.len(), 1);
    let Some(moved) = changes.first() else {
        return Err(test_error("missing edited rename"));
    };
    assert_eq!(
        moved.kind,
        FileChangeKind::Renamed {
            from: "old-edited.txt".to_owned()
        }
    );
    assert_ne!(moved.hunks, Vec::<Hunk>::new());
    let applied = moved.apply_checked(Some(b"a\nb\nc\nd\n"))?;
    assert_eq!(applied.as_deref(), Some(&b"a\nb\nc\nD\n"[..]));
    Ok(())
}

#[test]
fn non_git_snapshot_attribution_is_pure_and_marks_unknown_external() -> TestResult {
    let mut baseline = Snapshot::new();
    baseline.insert("notes/plan.md".to_owned(), b"plan\n".to_vec());
    baseline.insert("src/main.rs".to_owned(), b"fn main() {}\n".to_vec());
    let mut after_agent = baseline.clone();
    after_agent.insert("src/main.rs".to_owned(), b"fn main() { run(); }\n".to_vec());

    let agent_changes = diff_snapshots(&baseline, &after_agent, agent_origin());
    assert_eq!(agent_changes.len(), 1);
    let Some(agent_change) = agent_changes.first() else {
        return Err(test_error("missing agent snapshot change"));
    };
    assert_eq!(agent_change.origin, agent_origin());
    assert_eq!(agent_change.path, "src/main.rs");
    assert_eq!(agent_change.kind, FileChangeKind::Modified);

    let mut current = after_agent.clone();
    current.insert("notes/plan.md".to_owned(), b"plan\nuser note\n".to_vec());
    current.insert("notes/unknown.md".to_owned(), b"created outside\n".to_vec());
    let external = detect_external_changes(&after_agent, &current);
    assert_eq!(external.len(), 2);
    for change in &external {
        assert_eq!(change.origin, ChangeOrigin::External);
    }
    let Some(plan_change) = external
        .iter()
        .find(|change| change.path == "notes/plan.md")
    else {
        return Err(test_error("missing external modified change"));
    };
    assert_eq!(plan_change.kind, FileChangeKind::Modified);
    let Some(created_change) = external
        .iter()
        .find(|change| change.path == "notes/unknown.md")
    else {
        return Err(test_error("missing external added change"));
    };
    assert_eq!(created_change.kind, FileChangeKind::Added);

    let Some(agent_bytes) = after_agent.get("src/main.rs") else {
        return Err(test_error("missing agent snapshot bytes"));
    };
    let Some(base_bytes) = baseline.get("src/main.rs") else {
        return Err(test_error("missing baseline snapshot bytes"));
    };
    let reverted = agent_change.revert_checked(Some(agent_bytes))?;
    assert_eq!(reverted.as_deref(), Some(base_bytes.as_slice()));
    Ok(())
}
