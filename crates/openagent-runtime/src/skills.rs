//! Local skill discovery and frontmatter parsing (`SKILL.md`).

use openagent_protocol::SkillInfo;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Scans workspace and user skill directories for `SKILL.md` manifests.
pub fn discover_skills(
    workspace_root: Option<&Path>,
    disabled_ids: &BTreeSet<String>,
    active_ids: &BTreeSet<String>,
) -> Vec<SkillInfo> {
    let mut skills = Vec::new();
    let mut seen_ids = BTreeSet::new();

    if let Some(root) = workspace_root {
        for rel in [".agents/skills", ".claude/skills"] {
            scan_dir(
                &root.join(rel),
                "workspace",
                disabled_ids,
                active_ids,
                &mut seen_ids,
                &mut skills,
            );
        }
    }

    if let Some(home) = user_home_dir() {
        for rel in [".agents/skills", ".claude/skills"] {
            scan_dir(
                &home.join(rel),
                "global",
                disabled_ids,
                active_ids,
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
    if trimmed.chars().count() <= max_chars {
        Some(trimmed.to_owned())
    } else {
        Some(trimmed.chars().take(max_chars).collect())
    }
}

/// Builds a concise prompt snippet injecting active enabled skills.
pub fn build_active_skills_prompt(skills: &[SkillInfo]) -> String {
    let mut out = String::new();
    for skill in skills.iter().filter(|s| s.enabled && s.active) {
        if let Some(body) = read_skill_instructions(Path::new(&skill.path), 2_400) {
            out.push_str(&format!("\n\n### Active Skill: {}\n{}\n", skill.name, body));
        }
    }
    out
}

fn scan_dir(
    dir: &Path,
    scope: &str,
    disabled_ids: &BTreeSet<String>,
    active_ids: &BTreeSet<String>,
    seen_ids: &mut BTreeSet<String>,
    out: &mut Vec<SkillInfo>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let skill_dir = entry.path();
        if !skill_dir.is_dir() {
            continue;
        }
        let skill_file = skill_dir.join("SKILL.md");
        if !skill_file.is_file() {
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
        let Ok(raw) = std::fs::read_to_string(&skill_file) else {
            continue;
        };
        let (parsed_name, description) = parse_frontmatter(&raw);
        let name = parsed_name.unwrap_or_else(|| folder_id.clone());
        seen_ids.insert(folder_id.clone());
        out.push(SkillInfo {
            enabled: !disabled_ids.contains(&folder_id),
            active: active_ids.contains(&folder_id),
            id: folder_id,
            name,
            description,
            scope: scope.to_owned(),
            path: skill_file.display().to_string(),
        });
    }
}

/// Parses `name` and `description` from a leading YAML frontmatter block.
pub fn parse_frontmatter(raw: &str) -> (Option<String>, String) {
    let Some(rest) = raw.strip_prefix("---\r\n").or_else(|| raw.strip_prefix("---\n")) else {
        return (None, String::new());
    };
    let end = rest
        .find("\n---")
        .or_else(|| rest.find("\r\n---"));
    let Some(end_idx) = end else {
        return (None, String::new());
    };
    let fm = &rest[..end_idx];
    let mut name = None;
    let mut desc = String::new();
    let mut in_desc = false;

    for line in fm.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("name:") {
            in_desc = false;
            let cleaned = val.trim().trim_matches(|c| c == '"' || c == '\'');
            if !cleaned.is_empty() {
                name = Some(cleaned.to_owned());
            }
        } else if let Some(val) = trimmed.strip_prefix("description:") {
            let cleaned = val.trim().trim_matches(|c| c == '"' || c == '\'');
            if cleaned == ">" || cleaned == "|" || cleaned.is_empty() {
                in_desc = true;
            } else {
                desc = cleaned.to_owned();
                in_desc = false;
            }
        } else if in_desc && (line.starts_with(' ') || line.starts_with('\t')) {
            if !desc.is_empty() {
                desc.push(' ');
            }
            desc.push_str(trimmed);
        } else if !trimmed.is_empty() && !line.starts_with(' ') && !line.starts_with('\t') {
            in_desc = false;
        }
    }
    (name, desc)
}

fn strip_frontmatter(raw: &str) -> &str {
    let Some(rest) = raw.strip_prefix("---\r\n").or_else(|| raw.strip_prefix("---\n")) else {
        return raw;
    };
    if let Some(idx) = rest.find("\n---") {
        let after = &rest[idx + 4..];
        after.strip_prefix("\r\n").or_else(|| after.strip_prefix('\n')).unwrap_or(after)
    } else {
        raw
    }
}

fn user_home_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}
