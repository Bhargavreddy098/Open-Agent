//! Skill directory discovery, handle-bounded resource reads, and prompt formatting.

use super::frontmatter::{parse_skill_frontmatter, strip_frontmatter, truncate_chars};
use super::{MAX_PER_SKILL_CHARS, MAX_TOTAL_PINNED_SKILLS_CHARS};
use crate::workspace_fs::{WorkspaceEntryKind, WorkspaceFs, validate_relative};
use openagent_protocol::policy::WorkspaceRoot;
use openagent_protocol::{SkillInfo, SkillMode};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Hard byte cap for any single `SKILL.md` or skill resource read (256 KiB).
const MAX_SKILL_FILE_BYTES: u64 = 256 * 1024;

fn open_dir_fs(dir: &Path) -> Result<WorkspaceFs, String> {
    let meta =
        std::fs::symlink_metadata(dir).map_err(|e| format!("Skill directory unavailable: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("Access denied: skill directory must not be a symlink.".to_owned());
    }
    let canonical =
        std::fs::canonicalize(dir).map_err(|e| format!("Skill directory unavailable: {e}"))?;
    let root =
        WorkspaceRoot::new(canonical).map_err(|e| format!("Skill directory unavailable: {e}"))?;
    WorkspaceFs::open(root).map_err(|e| format!("Skill directory unavailable: {e}"))
}

fn ensure_regular_file(fs: &WorkspaceFs, rel: &str) -> Result<(), String> {
    let components = validate_relative(rel).map_err(|e| format!("Access denied: {e}"))?;
    let (file_name, parents) = components
        .split_last()
        .ok_or_else(|| "Access denied: empty skill resource path.".to_owned())?;
    let mut current_rel = String::new();
    for part in parents {
        let entries = if current_rel.is_empty() {
            fs.list_root_entries()
        } else {
            fs.list_entries(&current_rel)
        }
        .map_err(|e| format!("Skill directory unavailable: {e}"))?;
        let Some(entry) = entries.iter().find(|e| e.name == *part) else {
            return Err(format!("Skill resource `{rel}` not found."));
        };
        if entry.kind != WorkspaceEntryKind::Directory {
            return Err(format!(
                "Access denied: `{rel}` traverses a non-directory or symlink."
            ));
        }
        if !current_rel.is_empty() {
            current_rel.push('/');
        }
        current_rel.push_str(part);
    }
    let entries = if current_rel.is_empty() {
        fs.list_root_entries()
    } else {
        fs.list_entries(&current_rel)
    }
    .map_err(|e| format!("Skill directory unavailable: {e}"))?;
    let Some(entry) = entries.iter().find(|e| e.name == *file_name) else {
        return Err(format!("Skill resource `{rel}` not found."));
    };
    if entry.kind != WorkspaceEntryKind::File {
        return Err(format!(
            "Access denied: skill resource `{rel}` is not a regular file."
        ));
    }
    Ok(())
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

/// Reads the markdown body of a skill file (excluding YAML frontmatter) through
/// a handle-bounded [`WorkspaceFs`] read capped at [`MAX_SKILL_FILE_BYTES`].
pub fn read_skill_instructions(path: &Path, max_chars: usize) -> Option<String> {
    let skill_dir = path.parent()?;
    let file_name = path.file_name()?.to_str()?;
    let fs = open_dir_fs(skill_dir).ok()?;
    ensure_regular_file(&fs, file_name).ok()?;
    let raw = fs.read_text_bounded(file_name, MAX_SKILL_FILE_BYTES).ok()?;
    let body = strip_frontmatter(&raw);
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(truncate_chars(trimmed, max_chars))
}

/// Reads a skill's main `SKILL.md` body or a contained relative resource file
/// through [`WorkspaceFs`] capped at [`MAX_SKILL_FILE_BYTES`].
pub fn read_skill_resource(
    skill: &SkillInfo,
    resource: Option<&str>,
    max_chars: usize,
) -> Result<String, String> {
    let skill_file = Path::new(&skill.path);
    let skill_dir = skill_file
        .parent()
        .ok_or_else(|| "Skill path has no parent directory.".to_owned())?;
    let fs = open_dir_fs(skill_dir)?;

    let rel = resource.unwrap_or("").trim();
    let is_main = rel.is_empty() || rel.eq_ignore_ascii_case("SKILL.md");
    let target_rel = if is_main {
        skill_file
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Skill file name is invalid.".to_owned())?
            .to_owned()
    } else {
        rel.to_owned()
    };

    ensure_regular_file(&fs, &target_rel)?;
    let raw = fs
        .read_text_bounded(&target_rel, MAX_SKILL_FILE_BYTES)
        .map_err(|e| format!("Failed reading skill resource: {e}"))?;
    let text = if is_main {
        strip_frontmatter(&raw).trim()
    } else {
        raw.trim()
    };
    if text.is_empty() {
        return Err("Skill resource is empty.".to_owned());
    }
    Ok(truncate_chars(text, max_chars))
}

/// Lists relative regular-file resource paths inside `references/`, `scripts/`,
/// and `assets/` via [`WorkspaceFs`] (skipping symlinks, capped at 64).
pub fn list_skill_resources(skill: &SkillInfo) -> Vec<String> {
    let Some(skill_dir) = Path::new(&skill.path).parent() else {
        return Vec::new();
    };
    let Ok(fs) = open_dir_fs(skill_dir) else {
        return Vec::new();
    };
    let Ok(root_entries) = fs.list_root_entries() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for subdir in ["references", "scripts", "assets"] {
        if !root_entries
            .iter()
            .any(|e| e.name == subdir && e.kind == WorkspaceEntryKind::Directory)
        {
            continue;
        }
        let Ok(entries) = fs.list_entries(subdir) else {
            continue;
        };
        for entry in entries {
            if entry.kind == WorkspaceEntryKind::File {
                out.push(format!("{subdir}/{}", entry.name));
            }
        }
    }
    out.sort();
    out.truncate(64);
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
        if !skill.allowed_tools.is_empty() {
            tracing::warn!(
                skill_id = %skill.id,
                allowed_tools = %skill.allowed_tools.join(", "),
                "skill declares allowed_tools which are ignored; active permission policy applies"
            );
        }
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
    let Ok(fs) = open_dir_fs(dir) else {
        return;
    };
    let Ok(entries) = fs.list_root_entries() else {
        return;
    };
    for entry in entries {
        // Reject symlinks/reparse points and non-directories inside the skill root.
        if entry.kind != WorkspaceEntryKind::Directory {
            continue;
        }
        let folder_id = entry.name.trim().to_owned();
        if folder_id.is_empty() || seen_ids.contains(&folder_id) {
            continue;
        }
        let Ok(sub_entries) = fs.list_entries(&folder_id) else {
            continue;
        };
        if !sub_entries
            .iter()
            .any(|e| e.name == "SKILL.md" && e.kind == WorkspaceEntryKind::File)
        {
            continue;
        }
        let rel_manifest = format!("{folder_id}/SKILL.md");
        let Ok(raw) = fs.read_text_bounded(&rel_manifest, MAX_SKILL_FILE_BYTES) else {
            continue;
        };
        let has_scripts = sub_entries
            .iter()
            .any(|e| e.name == "scripts" && e.kind == WorkspaceEntryKind::Directory);
        let has_references = sub_entries
            .iter()
            .any(|e| e.name == "references" && e.kind == WorkspaceEntryKind::Directory);
        let has_assets = sub_entries
            .iter()
            .any(|e| e.name == "assets" && e.kind == WorkspaceEntryKind::Directory);
        let skill_file = dir.join(&folder_id).join("SKILL.md");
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
            path: skill_file.display().to_string(),
            enabled: !is_disabled,
            active: is_pinned,
            mode,
            plugin_id: plugin_id.map(str::to_owned),
            license: fm.license,
            compatibility: fm.compatibility,
            metadata: fm.metadata,
            allowed_tools: fm.allowed_tools,
            has_scripts,
            has_references,
            has_assets,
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
