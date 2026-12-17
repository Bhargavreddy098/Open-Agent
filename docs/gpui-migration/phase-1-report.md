# Phase 1 — Skills, Agent Instructions, Architecture & CI Gates

> **Status:** **`PASS`** (Phase 1 deliverables verified on `6b918c1` working tree; **Phase 0 remains `OPEN`** under the owner-authorized limited deferral recorded in [phase-0-baseline.md](phase-0-baseline.md#64-authorized-limited-phase-0-deferral-2026-12-14). **Phase 2 has NOT been started.**)  
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md)  
> **Scope:** Phase 1 only — skill redistribution/license verification & pinning, normative guide reading enforcement, agent instruction & architecture doc updates, automated skill integrity & native-path architecture checks (`cargo metadata` + Rust module/web-file guards), Windows CI workflow, and positive/negative test fixtures. Zero `apps/sidecar`, `packages/ai`, `apps/desktop/src`, or `apps/desktop/src-tauri` runtime behavior was modified.

---

## 1. Phase Report Summary (Phase 1)

- **Phase Number & Status:** Phase 1 — **`PASS`**
- **Tested Revision:** `6b918c12b6b3bb3c8d632959abc050f4d5140f0b4de64fd67dcab7c417dee2b1` (`feature/freehand-integration`, preserving all pre-existing uncommitted user changes).
- **Phase 0 Limited Deferral Preserved:** All unresolved Phase 0 items in [phase-0-baseline.md](phase-0-baseline.md) and [docs/architecture-coverage.md](../architecture-coverage.md) remain explicitly marked **`OPEN`** (never `PASS`), with all Phase 0 evidence preserved intact and two mandatory obligations recorded:
  1. Complete outstanding legacy baseline measurements before the old frontend becomes unavailable (prior to Phase 9 retirement).
  2. Require full native accessibility and performance verification before final cutover (Phases 7–9).
- **Normative Skills, Guides & Dependencies Read in Full:**
  - `.agents/skills/gpui-kit-design-guides/SKILL.md` (`60` lines) & `.agents/skills/gpui-kit-design-guides/references/design-guides.md` (`969` lines — complete)
  - `.agents/skills/gpui-kit/SKILL.md` (`304` lines), `references/coding-guides.md` (`911` lines — complete), `references/conventions.md` (`68` lines — complete), `references/recipes.md` (`131` lines — complete)
  - `.agents/skills/rust-workspace/SKILL.md`, `rust-module-layout/SKILL.md`, `rust-style-clippy/SKILL.md`, `rust-cargo-build/SKILL.md`, `rust-dependencies/SKILL.md`, `rust-code-review/SKILL.md`
  - Repo governance & scripts: `AGENTS.md`, `CLAUDE.md`, `apps/desktop/AGENTS.md`, `apps/desktop/GEMINI.md`, `apps/desktop/README.md`, `README.md`, `docs/frontend-architecture.md`, `docs/architecture/{layers,ownership,contracts}.json`, `docs/architecture-coverage.md`, `scripts/lint.ts`, `scripts/architecture/{check,config,resolve,rules,graph,report,architecture.test}.ts`, `skills-lock.json`, `package.json`, `tsconfig.scripts.json`.

---

## 2. Skill Redistribution Permissions & Integrity Inventory

| Skill / Set | Upstream Source & Pinned Commit | License Verified | Local Files & Integrity Status |
|---|---|---|---|
| `gpui-kit` (`27` files) & `gpui-kit-design-guides` (`2` files) | `longbridge/gpui-kit` @ `14c0b0b06bdd8683bde2e230c56970321a7ba518` (tree matches `main` `1f65511cbd03ed30a2345f102ba95f5f766e4e23`) | **Permitted:** `Apache-2.0` (`LICENSE-APACHE`) + `CC BY 4.0` docs offer (`LICENSE-DOCS.md`) | Unmodified verbatim copies (`29/29` LF-normalized byte sizes match upstream). Pinned in `skills-lock.json` (`9547e045...`, `2c1e75bc...`) & `.agents/skills/skills-manifest.json`; license files archived under `.agents/skills/LICENSES/` + `.agents/skills/THIRD_PARTY_NOTICES.md`. |
| `rust-api-design` .. `rust-workspace` (`29` skills) | `full-stack-skills/rust-skills` @ `b8a6af74af28ee86b8cbbbc3075cde0b31a5155e` | **Permitted:** `Apache-2.0` (`LICENSE` archived at `.agents/skills/LICENSES/full-stack-skills-rust-skills-LICENSE.txt` + `SKILL.md` frontmatter) | `29/29` folder hashes match `skills-lock.json` (`ok: 29, mismatch: 0`). |
| `rust-skills` (supplementary) | `leonardomso/rust-skills` | **Permitted:** `MIT` (`.agents/skills/rust-skills/LICENSE`) | Preserved unmodified; documented in `THIRD_PARTY_NOTICES.md`. |
| `gpui`, `gpui-component` (supplementary/non-normative) | Author `AprilNEA` (`SKILL.md` frontmatter) | **Permitted:** `MIT` | Preserved untouched on disk per Requirement 9; documented as non-normative (`gpui-component` crate imports are forbidden in `apps/desktop/native`). |
| `vercel-composition-patterns` (pre-existing lock entry) | `vercel-labs/agent-skills` @ `18e8440f8e9eebe072fe1617bf19af957e942a97` | Pre-existing in checkout (`D .agents/skills/vercel-composition-patterns/*`) | Preserved in `skills-lock.json` untouched per Requirement 9. |

- **Git Tracking Note:** `.gitignore` does not exclude `.agents/skills/`. Consistent with Requirement 9 and the migration plan's no-bulk-staging rule, new and updated Phase 1 files (`skills-lock.json`, `.agents/skills/skills-manifest.json`, `.agents/skills/THIRD_PARTY_NOTICES.md`, `.agents/skills/LICENSES/*`, and `.agents/skills/{gpui-kit,gpui-kit-design-guides,rust-*}`) remain cleanly in the working tree ready for review and commit.

---

## 3. Changed & Created Files (Phase 1 Only)

- **Skill Lock, Manifest & Notices:**
  - `skills-lock.json` (added `gpui-kit` and `gpui-kit-design-guides`; preserved all existing entries)
  - `.agents/skills/LICENSES/longbridge-gpui-kit-LICENSE-APACHE.txt`
  - `.agents/skills/LICENSES/longbridge-gpui-kit-LICENSE-DOCS.md`
  - `.agents/skills/LICENSES/full-stack-skills-rust-skills-LICENSE.txt`
  - `.agents/skills/THIRD_PARTY_NOTICES.md`
  - `.agents/skills/skills-manifest.json`
- **Agent Instructions, READMEs & Architecture Docs:**
  - `AGENTS.md`
  - `CLAUDE.md` (UTF-16LE encoding preserved)
  - `apps/desktop/AGENTS.md`
  - `apps/desktop/GEMINI.md`
  - `README.md`
  - `apps/desktop/README.md`
  - `docs/frontend-architecture.md`
  - `docs/architecture/layers.json` (added optional `native-desktop` layer, `DEP-ALLOW-06`, `DEP-DENY-10`..`DEP-DENY-13`; preserved `ai`, `sidecar`, `presentation`, `native-shell`, `DEP-ALLOW-01..05`, `DEP-DENY-01..09`, `readiness`)
  - `docs/gpui-migration/phase-0-baseline.md` (recorded authorized limited Phase 0 deferral; all unresolved checks kept `OPEN`)
  - `docs/architecture-coverage.md` (updated Phase 0 deferral record + added Phase 1 record)
  - `docs/gpui-migration/phase-1-report.md` (this report)
- **Automated Checks, Wiring, Fixtures & Windows CI:**
  - `package.json` (added `check:skills`, wired `scripts/skills/check.ts` into `lint`)
  - `scripts/skills/check.ts` & `scripts/skills/skills.test.ts`
  - `scripts/lint.ts` (added `collectNativeWebViolations` for `apps/desktop/native/`, preserved all existing TS/Astryx/Effect/Sidecar rules)
  - `scripts/architecture/config.ts` (optional `native-desktop` layer attribution when present, skipped when absent)
  - `scripts/architecture/rules.ts` (`validateCargoMetadataPackages` + `evaluateNativeDesktopRules` + `DEP-DENY-13` cross-runtime check)
  - `scripts/architecture/architecture.test.ts` (added 4 positive/negative GPUI Kit native-path test cases covering `cargo metadata`, transitive GPUI Kit internals, forbidden UI/backend crates, web files in native path, and internal/cross-runtime layer boundaries)
  - `.github/workflows/ci.yml` (`windows-latest` CI running identical local checks + conditional `apps/desktop/native` Cargo checks)

---

## 4. Verification Evidence (Executed Post-Final-Edit on `2026-12-14`)

| Gate / Suite | Command | Exit | Observed Result | Status |
|---|---|---:|---|---|
| TypeScript check | `bun run typecheck` | `0` | `packages/ai`, `apps/sidecar`, `apps/desktop`, `tsconfig.scripts.json` (`0` errors) | **PASS** |
| AI SDK declaration build | `bun run build:types` | `0` | `packages/ai` (`tsconfig.build.json`) | **PASS** |
| Repo lint + skills + arch | `bun run lint` | `0` | `scripts/lint.ts` (`199` TS files, `0` violations), `skills-check` (`skills=31`, `guides=31`, `licenses=5`, `instructions=4`, `violations=0`), `architecture/check.ts` (`202` files, `1032` edges, `0` fatal, `2` pre-existing advisory intra-layer cycles, `apps/cli` & `apps/desktop/native` skipped optional absent) | **PASS** |
| Skill integrity check | `bun run check:skills` | `0` | `skills=31 guides=31 licenses=5 instructions=4 violations=0` | **PASS** |
| Architecture check | `bun run check:arch` | `0` | `fatal=0 advisory=2 filesAnalyzed=202 edgesAnalyzed=1032 cycles=2` | **PASS** |
| Skills CLI lock compatibility | `npx --yes skills install --dry-run` | `0` | `31 skills already installed` (`29` `rust-*` + `gpui-kit` + `gpui-kit-design-guides`; pre-existing `vercel-composition-patterns` noted as deleted) | **PASS** |
| Skill & architecture fixture tests | `bun test scripts/skills/skills.test.ts scripts/architecture/architecture.test.ts` | `0` | `21 pass, 0 fail` (`92` assertions: `15/15` architecture tests including valid GPUI Kit, transitive GPUI Kit internals, forbidden crates, web files, invalid layer imports + `6/6` skill integrity tests including clean repo, clean fixture, missing guide, tampered hash, missing license, missing instruction reference) | **PASS** |
| AI SDK tests (unchanged) | `bun run --cwd packages/ai test` | `0` | `68 pass, 2 skip (live Bifrost), 0 fail` | **PASS** (offline; `2` live Bifrost skips noted as `OPEN` in Phase 0) |
| Sidecar tests (unchanged) | `bun run --cwd apps/sidecar test` | `0` | `148 pass, 7 skip (2 live Bifrost + 5 opt-in WSL2 Freehand), 0 fail` (`1135` assertions across `24` files) | **PASS** (offline; `7` env skips noted as `OPEN` in Phase 0) |
| Legacy desktop tests (preserved) | `bun run --cwd apps/desktop test` | `0` | `38 pass, 0 fail` (`467` assertions across `8` files) | **PASS** |
| Legacy desktop build + Astryx doctor | `bun run --cwd apps/desktop build` & `.\apps\desktop\node_modules\.bin\astryx.exe doctor --built apps/desktop/dist` | `0` | `2987` modules bundled; Astryx doctor `4 pass, 0 warn, 0 fail` | **PASS** |
| Legacy Rust shell gates (preserved) | `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` (`apps/desktop/src-tauri/Cargo.toml`) | `0` | `fmt` clean, `clippy` `0` warnings, `14 pass` (`1` unit + `8` `lifecycle.rs` + `5` `provider_vault_ipc.rs`), `0 fail` | **PASS** |
| Windows CI workflow execution | `.github/workflows/ci.yml` | n/a | Workflow file authored on `windows-latest`; remote GitHub Actions execution not triggered in local offline repo (`OPEN` until pushed to GitHub) | **LOCAL STATIC VERIFIED / REMOTE CI PENDING PUSH** |

---

## 5. Safe Rollback & Next Eligible Phase

- **Safe Rollback (Preserves Pre-Existing Uncommitted Changes):**
  - **Do NOT** run `git reset`, `git clean`, or `git checkout -- AGENTS.md CLAUDE.md apps/desktop/AGENTS.md docs/architecture-coverage.md package.json scripts/lint.ts scripts/architecture/check.ts skills-lock.json`, because those files already held pre-existing uncommitted user changes before Phase 0.
  - Revert only the Phase 1 hunks in modified files and remove `.github/workflows/ci.yml`, `scripts/skills/`, `.agents/skills/LICENSES/`, `.agents/skills/THIRD_PARTY_NOTICES.md`, `.agents/skills/skills-manifest.json`, and `docs/gpui-migration/phase-1-report.md`.
- **Next Eligible Phase:** **Phase 2 — Native Windows app feasibility** (`apps/desktop/native/Cargo.toml` + real GPUI Kit window). **NOT started automatically.**
- **Prerequisites Before Cutover:** Outstanding Phase 0 legacy baseline measurements (elevated Windows ETW `p95` and live WebView2 checks) must be completed before the legacy frontend becomes unavailable (prior to Phase 9), and full native accessibility and performance verification must pass before cutover.
