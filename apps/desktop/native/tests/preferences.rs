//! Preferences persistence tests: defaults, round-trip, corrupt file, write
//! failure, and validation of aliases.

use std::collections::BTreeMap;

use openagent_native::platform::preferences::{
    AppearanceMode, Preferences, PreferencesStore, ReduceMotionMode, is_valid_alias,
    is_valid_provider_id, sanitize_text_scale,
};

fn store_in(dir: &std::path::Path) -> PreferencesStore {
    PreferencesStore::at(dir.join("preferences.json"))
}

#[test]
fn defaults_to_system_appearance_and_no_aliases() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store_in(dir.path());

    let loaded = store.load();
    assert_eq!(loaded.appearance, AppearanceMode::System);
    assert!(loaded.provider_aliases.is_empty());
}

#[test]
fn round_trips_appearance_and_aliases() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store_in(dir.path());

    let mut aliases = BTreeMap::new();
    aliases.insert("openai".to_owned(), "Work OpenAI".to_owned());
    let saved = Preferences {
        appearance: AppearanceMode::Dark,
        text_scale_percent: 200,
        reduce_motion: ReduceMotionMode::Reduce,
        provider_aliases: aliases,
    };
    store.save(&saved).expect("save succeeds");

    let loaded = store.load();
    assert_eq!(loaded.appearance, AppearanceMode::Dark);
    assert_eq!(loaded.text_scale_percent, 200);
    assert_eq!(loaded.reduce_motion, ReduceMotionMode::Reduce);
    assert_eq!(
        loaded.provider_aliases.get("openai").map(String::as_str),
        Some("Work OpenAI")
    );
}

#[test]
fn invalid_text_scale_falls_back_to_default() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store_in(dir.path());
    std::fs::write(store.path(), r#"{"textScalePercent":777}"#).expect("write file");

    let loaded = store.load();
    assert_eq!(loaded.text_scale_percent, 100);
    assert_eq!(sanitize_text_scale(150), 150);
    assert_eq!(sanitize_text_scale(999), 100);
}

#[test]
fn a_corrupt_file_falls_back_to_defaults() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store_in(dir.path());
    std::fs::write(store.path(), "{ not json").expect("write corrupt file");

    let loaded = store.load();
    assert_eq!(loaded.appearance, AppearanceMode::System);
    assert!(loaded.provider_aliases.is_empty());
}

#[test]
fn a_partial_file_loads_with_defaults_for_missing_fields() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store_in(dir.path());
    std::fs::write(store.path(), r#"{"appearance":"dark"}"#).expect("write partial file");

    let loaded = store.load();
    assert_eq!(loaded.appearance, AppearanceMode::Dark);
    assert!(loaded.provider_aliases.is_empty());
}

#[test]
fn an_unknown_appearance_value_falls_back_to_system() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store_in(dir.path());
    std::fs::write(store.path(), r#"{"appearance":"neon"}"#).expect("write unknown value");

    let loaded = store.load();
    assert_eq!(loaded.appearance, AppearanceMode::System);
}

#[test]
fn invalid_aliases_are_dropped_on_load() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store_in(dir.path());
    std::fs::write(
        store.path(),
        r#"{"appearance":"light","providerAliases":{"openai":"Good","bad id":"X","openai2":"   "}}"#,
    )
    .expect("write file");

    let loaded = store.load();
    assert_eq!(loaded.provider_aliases.len(), 1);
    assert!(loaded.provider_aliases.contains_key("openai"));
}

#[test]
fn a_write_failure_is_reported() {
    let dir = tempfile::tempdir().expect("temp dir");
    // Point the store at a path whose parent is a file, so create_dir_all fails.
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, "x").expect("write blocker");
    let store = PreferencesStore::at(blocker.join("preferences.json"));

    let error = store
        .save(&Preferences::default())
        .expect_err("write fails");
    assert!(!error.message.is_empty());
}

#[test]
fn alias_and_provider_id_validation() {
    assert!(is_valid_alias("Work OpenAI"));
    assert!(!is_valid_alias("   "));
    assert!(!is_valid_alias(&"x".repeat(101)));
    assert!(!is_valid_alias("bad\nname"));

    assert!(is_valid_provider_id("openai"));
    assert!(is_valid_provider_id("custom-1"));
    assert!(!is_valid_provider_id("OpenAI"));
    assert!(!is_valid_provider_id(""));
    assert!(!is_valid_provider_id(&"x".repeat(65)));
}
