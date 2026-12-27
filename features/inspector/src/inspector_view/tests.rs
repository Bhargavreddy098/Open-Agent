//! Unit tests for inspector panel helpers.

use super::helpers::{looks_like_url, split_cwd_sentinel, truncate_task_label};
use std::path::PathBuf;

#[test]
fn detects_local_and_https_urls() {
    assert!(looks_like_url("http://localhost:4173"));
    assert!(looks_like_url("localhost:5173"));
    assert!(looks_like_url("127.0.0.1:8080/v1"));
    assert!(!looks_like_url("search files"));
    assert!(!looks_like_url(""));
}

#[test]
fn splits_cwd_sentinel_from_stdout() {
    let raw = "hello\nworld\n__OPENAGENT_CWD__D:\\craft\\claude-code-desktop\n";
    let (clean, next) = split_cwd_sentinel(raw);
    assert_eq!(clean, "hello\nworld");
    assert_eq!(next, Some(PathBuf::from("D:\\craft\\claude-code-desktop")));
}

#[test]
fn truncate_task_label_handles_utf8_char_boundaries() {
    let long_utf8 = format!("{}ééé", "a".repeat(39));
    assert_eq!(
        truncate_task_label(&long_utf8),
        format!("{}é…", "a".repeat(39))
    );
    assert_eq!(truncate_task_label("  cargo test  "), "cargo test");
}
