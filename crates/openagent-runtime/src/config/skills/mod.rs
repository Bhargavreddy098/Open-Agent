//! Agent Skills (`SKILL.md`) discovery, frontmatter parsing, containment, and dynamic loading.

mod discovery;
mod frontmatter;

#[cfg(test)]
mod tests;

pub use discovery::{
    build_active_skills_prompt, build_skills_catalog_prompt, discover_all_skills, discover_skills,
    list_skill_resources, read_skill_instructions, read_skill_resource,
};
pub use frontmatter::{ParsedSkillFrontmatter, parse_frontmatter, parse_skill_frontmatter};

/// Maximum characters injected per pinned skill body.
pub const MAX_PER_SKILL_CHARS: usize = 2_400;
/// Maximum total characters injected across all pinned skills.
pub const MAX_TOTAL_PINNED_SKILLS_CHARS: usize = 12_000;
/// Maximum total characters emitted by the progressive-disclosure skill catalog.
pub const MAX_SKILLS_CATALOG_CHARS: usize = 12_000;
/// Maximum characters returned by a single `load_skill` resource read.
pub const MAX_LOADED_SKILL_CHARS: usize = 12_000;
