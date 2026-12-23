//! Agent Skills (`SKILL.md`) discovery, frontmatter parsing, containment, and dynamic loading.

use crate::tools::resolve_contained_path;
use openagent_protocol::{SkillInfo, SkillMode};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Maximum characters injected per pinned skill body.
pub const MAX_PER_SKILL_CHARS: usize = 2_400;
/// Maximum total characters injected across all pinned skills.
pub const MAX_TOTAL_PINNED_SKILLS_CHARS: usize = 12_000;
/// Maximum total characters emitted by the progressive-disclosure skill catalog.
pub const MAX_SKILLS_CATALOG_CHARS: usize = 12_000;
/// Maximum characters returned by a single `load_skill` resource read.
pub const MAX_LOADED_SKILL_CHARS: usize = 12_000;

/// Full metadata parsed from an Agent Skills `SKILL.md` YAML frontmatter block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedSkillFrontmatter {
    /// Human-readable name (falls back to directory name when absent).
    pub name: Option<String>,
    /// Concise description of when to load this skill.
    pub description: String,
    /// Optional SPDX license identifier.
    pub license: Option<String>,
    /// Optional compatibility note (tools/OS/runtimes).
    pub compatibility: Option<String>,
    /// Arbitrary key-value metadata from the `metadata:` block.
    pub metadata: BTreeMap<String, String>,
    /// Optional tool hints declared in `allowed-tools:`.
    pub allowed_tools: Vec<String>,
}

/// Scans workspace and user skill directories for `SKILL.md` manifests (no plugin roots).
pub fn discover_skills(
    workspace_root: Option<&Path>,
    disabled_ids: &BTreeSet<String>,
    active_ids: &BTreeSet<String>,
) -> Vec<SkillInfo> {
    discover_all_skills(workspace_root, &[], disabled_ids, active_ids)
}

/// Scans workspace, plugin, and user skill directories with deterministic precedence.
///
/// Precedence (first seen folder ID wins):
/// 1. Workspace (`.openagent/skills`, `.agents/skills`, `.claude/skills`)
/// 2. Installed plugins (supplied as `(plugin_id, skills_dir)`)
/// 3. Global user (`~/.openagent/skills`, `~/.agents/skills`, `~/.claude/skills`)
pub fn discover_all_skills(
    workspace_root: Option<&Path>,
    plugin_roots: &[(String, PathBuf)],
    disabled_ids: &BTreeSet<String>,
    pinned_ids: &BTreeSet<String>,
) -> Vec<SkillInfo> {
    discover_skills_with_global(workspace_root, plugin_roots, true, disabled_ids, pinned_ids)
}

fn discover_skills_with_global(
    workspace_root: Option<&Path>,
    plugin_roots: &[(String, PathBuf)],
    include_global: bool,
    disabled_ids: &BTreeSet<String>,
    pinned_ids: &BTreeSet<String>,
) -> Vec<SkillInfo> {
    let mut skills = Vec::new();
    let mut seen_ids = BTreeSet::new();

    if let Some(root) = workspace_root {
        for rel in [".openagent/skills", ".agents/skills", ".claude/skills"] {
            scan_dir(
                &root.join(rel),
                "workspace",
                None,
                disabled_ids,
                pinned_ids,
                &mut seen_ids,
                &mut skills,
            );
        }
    }

    for (plugin_id, dir) in plugin_roots {
        scan_dir(
            dir,
            "plugin",
            Some(plugin_id.as_str()),
            disabled_ids,
            pinned_ids,
            &mut seen_ids,
            &mut skills,
        );
    }

    if include_global && let Some(home) = user_home_dir() {
        for rel in [".openagent/skills", ".agents/skills", ".claude/skills"] {
            scan_dir(
                &home.join(rel),
                "global",
                None,
                disabled_ids,
                pinned_ids,
                &mut seen_ids,
                &mut skills,
            );
        }
    }

    skills.sort_by(|a, b| a.scope.cmp(&b.scope).then_with(|| a.name.cmp(&b.name)));
    skills
}

/// Reads the markdown body of a skill file (excluding YAML frontmatter), truncated safely.
pub fn read_skill_instructions(path: &Path, max_chars: usize) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let body = strip_frontmatter(&raw);
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(truncate_chars(trimmed, max_chars))
}

/// Reads a skill's main `SKILL.md` body or a contained relative resource file on demand.
pub fn read_skill_resource(
    skill: &SkillInfo,
    resource: Option<&str>,
    max_chars: usize,
) -> Result<String, String> {
    let skill_file = Path::new(&skill.path);
    let skill_dir = skill_file
        .parent()
        .ok_or_else(|| "Skill path has no parent directory.".to_owned())?;
    let canon_dir = skill_dir
        .canonicalize()
        .map_err(|e| format!("Skill directory unavailable: {e}"))?;

    let rel = resource.unwrap_or("").trim();
    let target = if rel.is_empty() || rel.eq_ignore_ascii_case("SKILL.md") {
        let canon = skill_file
            .canonicalize()
            .map_err(|e| format!("Skill file unavailable: {e}"))?;
        if !canon.starts_with(&canon_dir) {
            return Err("Access denied: SKILL.md escapes skill directory.".to_owned());
        }
        canon
    } else {
        let resolved = resolve_contained_path(&canon_dir, rel)?;
        let canon = resolved
            .canonicalize()
            .map_err(|e| format!("Skill resource `{rel}` not found: {e}"))?;
        if !canon.starts_with(&canon_dir) {
            return Err("Access denied: skill resource escapes skill directory.".to_owned());
        }
        if !canon.is_file() {
            return Err(format!("Skill resource `{rel}` is not a regular file."));
        }
        canon
    };

    let raw = std::fs::read_to_string(&target)
        .map_err(|e| format!("Failed reading skill resource: {e}"))?;
    let text = if rel.is_empty() || rel.eq_ignore_ascii_case("SKILL.md") {
        strip_frontmatter(&raw).trim()
    } else {
        raw.trim()
    };
    if text.is_empty() {
        return Err("Skill resource is empty.".to_owned());
    }
    Ok(truncate_chars(text, max_chars))
}

/// Lists relative resource paths inside `references/`, `scripts/`, and `assets/` (capped at 64).
pub fn list_skill_resources(skill: &SkillInfo) -> Vec<String> {
    let Some(skill_dir) = Path::new(&skill.path).parent() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for subdir in ["references", "scripts", "assets"] {
        let dir = skill_dir.join(subdir);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            if out.len() >= 64 {
                return out;
            }
            let path = entry.path();
            if path.is_file()
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                out.push(format!("{subdir}/{name}"));
            }
        }
    }
    out.sort();
    out
}

/// Builds a bounded prompt snippet injecting enabled pinned skills (`mode == Pinned` or `active`).
pub fn build_active_skills_prompt(skills: &[SkillInfo]) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for skill in skills
        .iter()
        .filter(|s| s.enabled && (s.active || matches!(s.mode, SkillMode::Pinned)))
    {
        let remaining = MAX_TOTAL_PINNED_SKILLS_CHARS.saturating_sub(used);
        if remaining < 64 {
            break;
        }
        let budget = MAX_PER_SKILL_CHARS.min(remaining);
        if let Some(body) = read_skill_instructions(Path::new(&skill.path), budget) {
            let section = format!("\n\n### Active Skill: {}\n{}\n", skill.name, body);
            used = used.saturating_add(section.chars().count());
            out.push_str(&section);
        }
    }
    out
}

/// Builds a compact progressive-disclosure index of enabled skills for on-demand `load_skill`.
pub fn build_skills_catalog_prompt(skills: &[SkillInfo], max_chars: usize) -> String {
    let enabled: Vec<&SkillInfo> = skills
        .iter()
        .filter(|s| s.enabled && !matches!(s.mode, SkillMode::Disabled))
        .collect();
    if enabled.is_empty() {
        return String::new();
    }

    let mut out =
        String::from("## Available Skills (call `load_skill` when relevant)\n<available_skills>\n");
    let mut omitted = 0usize;
    for skill in enabled {
        let desc = truncate_chars(skill.description.trim(), 160);
        let mut flags = Vec::new();
        if skill.has_references {
            flags.push("references");
        }
        if skill.has_scripts {
            flags.push("scripts");
        }
        if skill.has_assets {
            flags.push("assets");
        }
        let resources_attr = if flags.is_empty() {
            String::new()
        } else {
            format!(" resources=\"{}\"", flags.join(","))
        };
        let line = format!(
            "- `{}` ({}{}): {}\n",
            skill.id, skill.scope, resources_attr, desc
        );
        if out.chars().count().saturating_add(line.chars().count()) + 64 > max_chars {
            omitted += 1;
            continue;
        }
        out.push_str(&line);
    }
    if omitted > 0 {
        let _ = writeln!(out, "... and {omitted} more enabled skill(s).");
    }
    out.push_str("</available_skills>");
    out
}

fn scan_dir(
    dir: &Path,
    scope: &str,
    plugin_id: Option<&str>,
    disabled_ids: &BTreeSet<String>,
    pinned_ids: &BTreeSet<String>,
    seen_ids: &mut BTreeSet<String>,
    out: &mut Vec<SkillInfo>,
) {
    let Ok(canon_root) = dir.canonicalize() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&canon_root) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let skill_dir = entry.path();
        if !skill_dir.is_dir() {
            continue;
        }
        // Reject symlinks escaping the scanned skill root.
        let Ok(canon_skill_dir) = skill_dir.canonicalize() else {
            continue;
        };
        if !canon_skill_dir.starts_with(&canon_root) {
            continue;
        }
        let skill_file = canon_skill_dir.join("SKILL.md");
        if !skill_file.is_file() {
            continue;
        }
        let Ok(canon_skill_file) = skill_file.canonicalize() else {
            continue;
        };
        if !canon_skill_file.starts_with(&canon_skill_dir) {
            continue;
        }
        let folder_id = skill_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .trim()
            .to_owned();
        if folder_id.is_empty() || seen_ids.contains(&folder_id) {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&canon_skill_file) else {
            continue;
        };
        let fm = parse_skill_frontmatter(&raw);
        let name = fm.name.unwrap_or_else(|| folder_id.clone());
        let is_disabled = disabled_ids.contains(&folder_id);
        let is_pinned = !is_disabled && pinned_ids.contains(&folder_id);
        let mode = if is_disabled {
            SkillMode::Disabled
        } else if is_pinned {
            SkillMode::Pinned
        } else {
            SkillMode::Auto
        };
        seen_ids.insert(folder_id.clone());
        out.push(SkillInfo {
            id: folder_id,
            name,
            description: fm.description,
            scope: scope.to_owned(),
            path: canon_skill_file.display().to_string(),
            enabled: !is_disabled,
            active: is_pinned,
            mode,
            plugin_id: plugin_id.map(str::to_owned),
            license: fm.license,
            compatibility: fm.compatibility,
            metadata: fm.metadata,
            allowed_tools: fm.allowed_tools,
            has_scripts: canon_skill_dir.join("scripts").is_dir(),
            has_references: canon_skill_dir.join("references").is_dir(),
            has_assets: canon_skill_dir.join("assets").is_dir(),
        });
    }
}

/// Parses `name` and `description` from a leading YAML frontmatter block.
pub fn parse_frontmatter(raw: &str) -> (Option<String>, String) {
    let fm = parse_skill_frontmatter(raw);
    (fm.name, fm.description)
}

/// Parses full Agent Skills YAML frontmatter fields safely without external YAML dependencies.
pub fn parse_skill_frontmatter(raw: &str) -> ParsedSkillFrontmatter {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Description,
        Metadata,
        AllowedTools,
    }

    let mut parsed = ParsedSkillFrontmatter::default();
    let Some(fm) = extract_frontmatter_slice(raw) else {
        return parsed;
    };

    let mut section = Section::None;

    for line in fm.lines() {
        let trimmed = line.trim();
        let indented = line.starts_with(' ') || line.starts_with('\t');

        if indented {
            match section {
                Section::Description if !trimmed.is_empty() => {
                    if !parsed.description.is_empty() {
                        parsed.description.push(' ');
                    }
                    parsed.description.push_str(trimmed);
                }
                Section::Metadata => {
                    if let Some((k, v)) = trimmed.split_once(':') {
                        let key = k.trim().to_owned();
                        let val = unquote(v.trim()).to_owned();
                        if !key.is_empty() {
                            parsed.metadata.insert(key, val);
                        }
                    }
                }
                Section::AllowedTools => {
                    let item = trimmed.strip_prefix('-').map_or(trimmed, str::trim);
                    push_tool_tokens(item, &mut parsed.allowed_tools);
                }
                Section::None | Section::Description => {}
            }
            continue;
        }

        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        section = Section::None;

        if let Some(val) = trimmed.strip_prefix("name:") {
            let cleaned = unquote(val.trim());
            if !cleaned.is_empty() {
                parsed.name = Some(cleaned.to_owned());
            }
        } else if let Some(val) = trimmed.strip_prefix("description:") {
            let cleaned = unquote(val.trim());
            if cleaned == ">" || cleaned == "|" || cleaned.is_empty() {
                section = Section::Description;
            } else {
                cleaned.clone_into(&mut parsed.description);
            }
        } else if let Some(val) = trimmed.strip_prefix("license:") {
            let cleaned = unquote(val.trim());
            if !cleaned.is_empty() {
                parsed.license = Some(cleaned.to_owned());
            }
        } else if let Some(val) = trimmed.strip_prefix("compatibility:") {
            let cleaned = unquote(val.trim());
            if !cleaned.is_empty() {
                parsed.compatibility = Some(cleaned.to_owned());
            }
        } else if trimmed.starts_with("metadata:") {
            section = Section::Metadata;
        } else if let Some(val) = trimmed.strip_prefix("allowed-tools:") {
            let cleaned = val.trim();
            if cleaned.is_empty() {
                section = Section::AllowedTools;
            } else {
                push_tool_tokens(cleaned, &mut parsed.allowed_tools);
            }
        }
    }

    parsed
}

fn push_tool_tokens(raw: &str, out: &mut Vec<String>) {
    let trimmed = raw.trim().trim_start_matches('[').trim_end_matches(']');
    for part in trimmed.split(|c: char| c.is_whitespace() || c == ',') {
        let tok = unquote(part.trim());
        if !tok.is_empty() && !out.iter().any(|existing| existing == tok) {
            out.push(tok.to_owned());
        }
    }
}

fn unquote(s: &str) -> &str {
    s.trim_matches(|c| c == '"' || c == '\'')
}

fn extract_frontmatter_slice(raw: &str) -> Option<&str> {
    let rest = raw
        .strip_prefix("---\r\n")
        .or_else(|| raw.strip_prefix("---\n"))?;
    let end_idx = rest.find("\r\n---").or_else(|| rest.find("\n---"))?;
    Some(&rest[..end_idx])
}

fn strip_frontmatter(raw: &str) -> &str {
    let Some(rest) = raw
        .strip_prefix("---\r\n")
        .or_else(|| raw.strip_prefix("---\n"))
    else {
        return raw;
    };
    let found = rest
        .find("\r\n---")
        .map(|idx| idx + 5)
        .or_else(|| rest.find("\n---").map(|idx| idx + 4));
    if let Some(after_idx) = found {
        let after = rest.get(after_idx..).unwrap_or("");
        after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'))
            .unwrap_or(after)
    } else {
        raw
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        text.chars().take(max_chars).collect()
    }
}

fn user_home_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::new_id;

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
}
