<!-- ASTRYX:START -->
@./AGENTS.md
<!-- ASTRYX:END -->

## OpenAgent Desktop Path Separation & Normative Guides

- Follow [../../AGENTS.md](../../AGENTS.md) and [./AGENTS.md](./AGENTS.md).
- **Legacy Path (`apps/desktop/src/`, `apps/desktop/src-tauri/`):** Default desktop until Phase 9; preserve Astryx `@astryxdesign/core/*` and Tauri v2 protections.
- **Native Path (`apps/desktop/native/`, GPUI Kit Migration Phase 2+):** Before any native design or code work, read in full:
  - `../../.agents/skills/gpui-kit-design-guides/SKILL.md`
  - `../../.agents/skills/gpui-kit-design-guides/references/design-guides.md`
  - `../../.agents/skills/gpui-kit/SKILL.md`
  - `../../.agents/skills/gpui-kit/references/coding-guides.md`
  - `../../.agents/skills/gpui-kit/references/conventions.md`
  - `../../.agents/skills/gpui-kit/references/recipes.md`
  - Applicable `../../.agents/skills/rust-*/SKILL.md` files (`rust-module-layout`, `rust-style-clippy`, `rust-testing`, `rust-code-review`, `rust-cargo-build`, `rust-dependencies`, `rust-stable`, `rust-concurrency`, `rust-http-client`, `rust-api-design`, `rust-performance`, `rust-documentation`).
- Use `gpui-kit` alone for native UI; never import standalone `gpui-component`, Tauri/WebView2 crates, or web frontend files into `apps/desktop/native/`.
