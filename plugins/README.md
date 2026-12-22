# Tier 1: plugins, catalog, and Agent Skills

This directory holds OpenAgent's offline, no-recompile extension ecosystem.

- **`catalog.json`:** Curated catalog of real MCP integrations across 11 categories (`GitHub`, `GitLab`, `Web Search`, `Web Fetch`, `Browser Automation`, `Filesystem`, `Databases`, `APIs`, `Docker`, `Figma`, and `Project Management`). Each entry declares transport, host executable prerequisites, encrypted credential env slots, and default permission policies.
- **`skills/`:** Six bundled Agent Skills (`SKILL.md`) filling domains not already covered by `.agents/skills/`: `codebase-exploration`, `task-planning`, `refactoring-guide`, `git-pr-automation`, `documentation-writer`, and `ui-ux-design`.
- **Managed user installs:** Stored under `<data_dir>/plugins/<id>/` with atomic staging and swap updates for OpenAgent, Codex (`.codex-plugin/plugin.json`), and Claude (`.claude-plugin/plugin.json`) manifests.
- **OpenAI marketplace cache:** Stored as a Windows-safe sparse checkout under `<data_dir>/openai-plugins-repo/` and managed in **Settings -> OpenAI Plugins**.
- **Documentation:** See [`docs/extensions/plugins-and-openai-marketplace.md`](../docs/extensions/plugins-and-openai-marketplace.md), [`docs/extensions/mcp.md`](../docs/extensions/mcp.md), and [`docs/extensions/skills-hooks-memory.md`](../docs/extensions/skills-hooks-memory.md).
