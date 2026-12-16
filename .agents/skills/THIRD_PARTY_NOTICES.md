# Third-Party Skill & Documentation Notices

This repository versions the normative GPUI Kit and Rust agent skills under `.agents/skills/` so every clean checkout and CI run enforces the same authoritative guides and integrity hashes.

## 1. GPUI Kit Skills (`gpui-kit`, `gpui-kit-design-guides`)

- **Upstream Repository:** `https://github.com/longbridge/gpui-kit`
- **Pinned Source Commit:** `14c0b0b06bdd8683bde2e230c56970321a7ba518` (verified identical to tree `1f65511cbd03ed30a2345f102ba95f5f766e4e23` on `main`, 29/29 files unmodified verbatim copies)
- **Licenses:**
  - **Apache License 2.0** (`Copyright 2024 - 2026 Longbridge <https://longbridge.com>`): [LICENSES/longbridge-gpui-kit-LICENSE-APACHE.txt](LICENSES/longbridge-gpui-kit-LICENSE-APACHE.txt)
  - **Creative Commons Attribution 4.0 International (CC BY 4.0)** for documentation prose (`coding-guides.md` from `https://gpui-kit.com/docs/coding-guides.md`, `design-guides.md` from `https://gpui-kit.com/docs/design-guides.md`; Apache-2.0 permissions remain intact): [LICENSES/longbridge-gpui-kit-LICENSE-DOCS.md](LICENSES/longbridge-gpui-kit-LICENSE-DOCS.md)
- **Attribution Notice:** Adapted/redistributed unmodified from **GPUI Kit** (`https://github.com/longbridge/gpui-kit`, `https://gpui-kit.com/docs/coding-guides.md`, `https://gpui-kit.com/docs/design-guides.md`), licensed under Apache-2.0 and CC BY 4.0 (`https://creativecommons.org/licenses/by/4.0/`). Zero upstream skill files were modified.

## 2. Rust Domain Skills (`rust-api-design` .. `rust-workspace`, 29 skills)

- **Upstream Repository:** `https://github.com/full-stack-skills/rust-skills`
- **Pinned Source Commit:** `b8a6af74af28ee86b8cbbbc3075cde0b31a5155e` (all 29 `rust-*` entries recorded in `skills-lock.json`)
- **License:** **Apache License 2.0** (`Copyright 2026 PartMe.AI`), declared in each `SKILL.md` frontmatter and archived verbatim at [LICENSES/full-stack-skills-rust-skills-LICENSE.txt](LICENSES/full-stack-skills-rust-skills-LICENSE.txt).
- **Attribution Notice:** Redistributed unmodified from `full-stack-skills/rust-skills` under the Apache License 2.0.

## 3. Supplementary Installed Skills (Non-Normative for `apps/desktop/native`)

- **`rust-skills`** (`.agents/skills/rust-skills/`): `leonardomso/rust-skills`, **MIT License** (`Copyright (c) 2025 Leonardo Maldonado`), license retained at [rust-skills/LICENSE](rust-skills/LICENSE).
- **`gpui`** and **`gpui-component`** (`.agents/skills/gpui/`, `.agents/skills/gpui-component/`): Author `AprilNEA`, **MIT License** declared in `SKILL.md` frontmatter (`license: MIT`). Note: `apps/desktop/native` MUST depend on `gpui-kit` alone and MUST NOT import standalone `gpui-component` or `gpui`.

## 4. TypeScript Skills (`typescript-strict`, `typescript-publish-types`)

- **Upstream Repository:** `https://github.com/microsoft/typescript-skills`
- **Pinned Source Commit:** `7b3a142e06eb6c03ff4bd0d4e5ea373b32c1c0c9`
- **License:** **MIT License** (`Copyright (c) Microsoft Corporation`): [LICENSES/microsoft-typescript-skills-LICENSE.txt](LICENSES/microsoft-typescript-skills-LICENSE.txt)
- **Attribution Notice:** Redistributed unmodified from `microsoft/typescript-skills` under the MIT License (`plugins/typescript/skills/typescript-strict`, `plugins/typescript/skills/typescript-publish-types`).

## 5. Effect Migration Skill (`effect-v3-to-v4`)

- **Upstream Repository:** `https://github.com/Effect-TS/skills`
- **Pinned Source Commit:** `155c50c911f9c99c294ef8a4461981c5bbe6453e`
- **License:** **MIT License** (`Copyright (c) 2023 Effectful Technologies Inc`): [LICENSES/effect-ts-skills-LICENSE.txt](LICENSES/effect-ts-skills-LICENSE.txt)
- **Attribution Notice:** Redistributed unmodified from `Effect-TS/skills` under the MIT License (`skills/effect-v3-to-v4`). Note: OpenAgent already pins `effect@^4.2.1` in `packages/ai` via Bun; `skills/effect-ts` (which recommends `pnpm add effect@latest`) was intentionally excluded in favor of OpenAgent's `openagent-effect-ai-sdk` skill and the installed `packages/ai/node_modules/effect/AGENTS.md`.

## 6. Engineering Discipline Skills (`addyosmani/agent-skills`, 12 skills)

- **Upstream Repository:** `https://github.com/addyosmani/agent-skills`
- **Pinned Source Commit:** `57d90c8b288b6d87787e6451f24af6e095ef4488`
- **Skills:** `api-and-interface-design`, `code-review-and-quality`, `code-simplification`, `debugging-and-error-recovery`, `deprecation-and-migration`, `incremental-implementation`, `observability-and-instrumentation`, `performance-optimization`, `security-and-hardening`, `shipping-and-launch`, `source-driven-development`, `test-driven-development`
- **License:** **MIT License** (`Copyright (c) 2025 Addy Osmani`): [LICENSES/addyosmani-agent-skills-LICENSE.txt](LICENSES/addyosmani-agent-skills-LICENSE.txt)
- **Attribution Notice:** Redistributed unmodified from `addyosmani/agent-skills` under the MIT License. Where upstream examples illustrate generic web/Node/React tools, OpenAgent repository authority (`AGENTS.md`, `docs/architecture/*.json`, and `openagent-*` skills) governs Bun, Effect v4, `bun:sqlite`, GPUI Kit, Bifrost, Freehand, and Docker specifics.
