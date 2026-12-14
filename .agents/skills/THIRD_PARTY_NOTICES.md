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
