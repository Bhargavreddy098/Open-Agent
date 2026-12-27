//! Skill directory discovery, path-contained resource reads, and prompt formatting.

use super::frontmatter::{parse_skill_frontmatter, strip_frontmatter, truncate_chars};
use super::{MAX_PER_SKILL_CHARS, MAX_TOTAL_PINNED_SKILLS_CHARS};
use crate::tools::resolve_contained_path;
use openagent_protocol::{SkillInfo, SkillMode};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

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

pub(super) fn discover_skills_with_global(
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

fn user_home_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}
