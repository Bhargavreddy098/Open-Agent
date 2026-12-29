use super::discovery::discover_skills_with_global;
use super::frontmatter::strip_frontmatter;
use super::*;
use crate::store::new_id;
use openagent_protocol::{SkillInfo, SkillMode};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[test]
fn parses_crlf_frontmatter_and_agent_skills_fields() {
    let raw = "---\r\nname: \"demo-skill\"\r\ndescription: >\r\n  First line\r\n  second line.\r\nlicense: MIT\r\ncompatibility: rust >= 1.85\r\nallowed-tools: bash, update_plan\r\nmetadata:\r\n  author: openagent\r\n  category: planning\r\n---\r\n# Heading\r\nBody text.\r\n";
    let fm = parse_skill_frontmatter(raw);
    assert_eq!(fm.name.as_deref(), Some("demo-skill"));
    assert_eq!(fm.description, "First line second line.");
    assert_eq!(fm.license.as_deref(), Some("MIT"));
    assert_eq!(fm.compatibility.as_deref(), Some("rust >= 1.85"));
    assert_eq!(fm.allowed_tools, vec!["bash", "update_plan"]);
    assert_eq!(
        fm.metadata.get("author").map(String::as_str),
        Some("openagent")
    );
    assert_eq!(strip_frontmatter(raw).trim(), "# Heading\r\nBody text.");
}

#[test]
fn read_skill_resource_blocks_traversal_and_reads_valid_reference() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("openagent-skill-test-{}", new_id("sk")));
    let skill_dir = dir.join("my-skill");
    let refs_dir = skill_dir.join("references");
    std::fs::create_dir_all(&refs_dir).map_err(|e| e.to_string())?;
    let skill_md = skill_dir.join("SKILL.md");
    std::fs::write(
        &skill_md,
        "---\nname: my-skill\ndescription: test\n---\nMain body",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(refs_dir.join("guide.md"), "Guide details").map_err(|e| e.to_string())?;
    std::fs::write(dir.join("outside.txt"), "secret").map_err(|e| e.to_string())?;

    let skills = discover_skills_with_global(
        None,
        &[("p1".to_owned(), dir.clone())],
        false,
        &BTreeSet::new(),
        &BTreeSet::new(),
    );
    assert_eq!(skills.len(), 1);
    assert!(skills[0].has_references);
    assert_eq!(skills[0].plugin_id.as_deref(), Some("p1"));
    assert_eq!(read_skill_resource(&skills[0], None, 1_000)?, "Main body");
    assert_eq!(
        read_skill_resource(&skills[0], Some("references/guide.md"), 1_000)?,
        "Guide details"
    );
    assert!(read_skill_resource(&skills[0], Some("../outside.txt"), 1_000).is_err());
    assert_eq!(
        list_skill_resources(&skills[0]),
        vec!["references/guide.md".to_owned()]
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn progressive_catalog_is_bounded_and_excludes_disabled() {
    let skills: Vec<SkillInfo> = (0..70)
        .map(|i| SkillInfo {
            id: format!("skill-{i:02}"),
            name: format!("Skill {i}"),
            description:
                "Concise reusable workflow description for testing progressive disclosure."
                    .to_owned(),
            scope: "workspace".to_owned(),
            path: String::new(),
            enabled: i != 0,
            active: false,
            mode: if i == 0 {
                SkillMode::Disabled
            } else {
                SkillMode::Auto
            },
            plugin_id: None,
            license: None,
            compatibility: None,
            metadata: BTreeMap::new(),
            allowed_tools: Vec::new(),
            has_scripts: false,
            has_references: i % 2 == 0,
            has_assets: false,
        })
        .collect();
    let catalog = build_skills_catalog_prompt(&skills, MAX_SKILLS_CATALOG_CHARS);
    assert!(!catalog.contains("skill-00"));
    assert!(catalog.contains("skill-01"));
    assert!(catalog.chars().count() <= MAX_SKILLS_CATALOG_CHARS + 128);
}

#[test]
fn bundled_gap_fill_skills_have_valid_frontmatter() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/skills");
    if !root.is_dir() {
        return;
    }
    let discovered = discover_skills_with_global(
        None,
        &[("openagent-core".to_owned(), root)],
        false,
        &BTreeSet::new(),
        &BTreeSet::new(),
    );
    let ids: BTreeSet<&str> = discovered.iter().map(|s| s.id.as_str()).collect();
    for required in [
        "codebase-exploration",
        "task-planning",
        "refactoring-guide",
        "git-pr-automation",
        "documentation-writer",
        "ui-ux-design",
    ] {
        assert!(ids.contains(required), "missing bundled skill `{required}`");
    }
    for skill in &discovered {
        assert!(
            !skill.description.trim().is_empty(),
            "empty description for {}",
            skill.id
        );
    }
}

#[test]
fn skill_symlink_escape_and_oversized_instructions_rejected() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("openagent-skill-sec-{}", new_id("sec")));
    let skill_root = base.join("skills");
    let skill_dir = skill_root.join("big-skill");
    let outside_dir = base.join("outside");
    std::fs::create_dir_all(&skill_dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&outside_dir).map_err(|e| e.to_string())?;
    let secret_file = outside_dir.join("secret.txt");
    std::fs::write(&secret_file, "TOP_SECRET").map_err(|e| e.to_string())?;

    // Oversized SKILL.md (exceeds 256 KiB hard byte cap).
    let oversized_body = "x".repeat(300 * 1024);
    std::fs::write(
        skill_dir.join("SKILL.md"),
        format!("---\nname: big-skill\ndescription: too big\n---\n{oversized_body}"),
    )
    .map_err(|e| e.to_string())?;
    let big_info = SkillInfo {
        id: "big-skill".to_owned(),
        name: "big-skill".to_owned(),
        description: "too big".to_owned(),
        scope: "workspace".to_owned(),
        path: skill_dir.join("SKILL.md").display().to_string(),
        enabled: true,
        active: false,
        mode: SkillMode::Auto,
        plugin_id: None,
        license: None,
        compatibility: None,
        metadata: BTreeMap::new(),
        allowed_tools: Vec::new(),
        has_scripts: false,
        has_references: false,
        has_assets: false,
    };
    assert!(
        read_skill_instructions(&skill_dir.join("SKILL.md"), 1000).is_none(),
        "oversized SKILL.md must be rejected instead of read unboundedly"
    );
    assert!(
        read_skill_resource(&big_info, None, 1000).is_err(),
        "oversized SKILL.md resource must be rejected"
    );

    // Symlink escape inside references/ (only when OS permits creating symlinks).
    let refs_dir = skill_dir.join("references");
    std::fs::create_dir_all(&refs_dir).map_err(|e| e.to_string())?;
    let link_path = refs_dir.join("escape.md");
    #[cfg(unix)]
    let link_ok = std::os::unix::fs::symlink(&secret_file, &link_path).is_ok();
    #[cfg(windows)]
    let link_ok = std::os::windows::fs::symlink_file(&secret_file, &link_path).is_ok();
    if link_ok {
        assert!(
            read_skill_resource(&big_info, Some("references/escape.md"), 1000).is_err(),
            "symlink escaping skill directory must be rejected"
        );
        assert!(
            !list_skill_resources(&big_info)
                .iter()
                .any(|p| p.ends_with("escape.md")),
            "list_skill_resources must not advertise symlink escapes"
        );
    }

    let _ = std::fs::remove_dir_all(&base);
    Ok(())
}
