//! Lightweight YAML frontmatter parser and markdown slicing helpers for `SKILL.md`.

use std::collections::BTreeMap;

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

pub(super) fn strip_frontmatter(raw: &str) -> &str {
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

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        text.chars().take(max_chars).collect()
    }
}
