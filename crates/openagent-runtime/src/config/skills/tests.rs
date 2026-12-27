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
