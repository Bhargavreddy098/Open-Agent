# Phase 9 — Single Cutover and Cleanup

> **Status:** **`PASS`** with recorded `OPEN` items (see §7).
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md) (Phase 9)
> **Scope:** switch the desktop to the native GPUI Kit app in one reviewable change — relocate retained assets, delete the legacy React/Vite/Tailwind/Astryx/Tauri/WebView2 stack and its TS tooling, update root scripts, lockfile, architecture governance, lint, CI and docs, label historical specs, and re-verify every gate plus the Windows release rehearsal on the final revision. `packages/ai` and `apps/sidecar` are untouched.

---

## 1. Phase Report Summary

- **Phase Number & Status:** Phase 9 — **`PASS`**, with the `OPEN` items in §7 recorded explicitly (none marked `PASS`).
- **Tested Revision:** `c5612094ecb17f5174ac982e7e60a123bd24f1e791afb2968c7c10723b100d1e` (commit `feat(desktop): Phase 9 cutover to the native GPUI Kit desktop`, parent `05c2c7a4f197ea5ec2fe8029b51dd24e91e00943d8130702a01f85ee093eb5ef`; 239 files changed, 27,479 insertions / 25,245 deletions, 0 backend files). All gates and the release rehearsal were run before this commit on the identical file content; `manifest.workingTreeDirty: true` in the evidence JSON reflects the pre-commit working tree.
- **Default desktop after this change:** `apps/desktop/native` (Rust + `gpui-kit = "=1.0.0"`). There is no other desktop application in the repository.
- **Candidate Artifacts (`dist/native-windows`, restaged on this revision):**

  | File | Bytes | SHA-256 |
  |---|---:|---|
  | `openagent-native.exe` | 29,893,120 | `f820db7fd1f312052559ff00675b3b04b826cdd2c5a21ae8ec60f2a4fc6654d4` |
  | `sidecar/main.js` | 715,201 | `2f1001ae4137ff6b005e07964239d335bd1fee48476cb286a164600b9674502e` |
  | `LAUNCH.txt` | 2,434 | `0d1ec951d16c1153b0bdc09606e8c5488b132ec891ba3e8d594f755169bbeab1` |

  The executable hash differs from the Phase 8 candidate (`0ca032d1…`) because `build.rs` and `src/platform/assets.rs` now embed the relocated assets; the sidecar bundle and `LAUNCH.txt` are unchanged.
- **Toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1 (3acc79c0c 2026-11-05)`, `bun 1.4.4`; UI crate `gpui-kit = "=1.0.0"`.
- **Skipped Checks:** none that gate the phase. §7 lists what remains `OPEN`.
- **Sources Read in This Phase:** [plan Phase 9](../OpenAgent-GPUI-Kit-Migration-Plan.md), [phase-8-report.md](phase-8-report.md), root [AGENTS.md](../../AGENTS.md), `scripts/architecture/{config,rules,resolve,check}.ts`, `scripts/architecture/architecture.test.ts`, `scripts/lint.ts`, `scripts/skills/check.ts` + `.agents/skills/skills-manifest.json`, `scripts/package-native-windows.ts`, `.github/workflows/ci.yml`, and `.agents/skills/gpui-kit`, `gpui-kit-design-guides`, `rust-*` skills that govern the untouched native crate. No UI or design change was made in this phase.

---

## 2. What Changed

### 2.1 Retained assets relocated (29 files, byte-identical)

| Legacy path | New path |
|---|---|
| `apps/desktop/src-tauri/icons/icon.ico` | `apps/desktop/native/assets/icons/icon.ico` |
| `apps/desktop/src/assets/openagent-mark.svg` | `apps/desktop/native/assets/openagent-mark.svg` |
| `apps/desktop/src/assets/providers/*` (23 SVGs + `LICENSE.txt`) | `apps/desktop/native/assets/providers/*` |
| `apps/desktop/src/assets/{Logo.jpg,Logo.png,openagent-logo.svg}` | `apps/desktop/native/assets/brand/*` |

- 29/29 files compared against `git show HEAD:<legacy path>`: **0 mismatched SHA-256** (byte-identical copies).
- `apps/desktop/native/build.rs`: icon resource now read from `assets/icons/icon.ico` (both `rerun-if-changed` and the manifest-dir join), module comment updated.
- `apps/desktop/native/src/platform/assets.rs`: 25 `include_bytes!` paths moved from `../../../src/assets/…` to `../../assets/…`.
- The three orphaned legacy brand images (`Logo.jpg`, `Logo.png`, `openagent-logo.svg`) were preserved rather than dropped, per the "no blanket deletion of shared assets" rule, even though the native app does not reference them.

### 2.2 Legacy desktop deleted (130 tracked files)

| Legacy path | Files removed |
|---|---:|
| `apps/desktop/src` (React + Astryx presentation, tokens, themes, transport) | 80 |
| `apps/desktop/src-tauri` (Tauri v2 shell, capabilities, icons, Cargo manifest) | 30 |
| `apps/desktop/test` (Vitest/Bun desktop suites) | 15 |
| `apps/desktop/{index.html,vite.config.ts,tsconfig.json,package.json,bunfig.toml}` | 5 |

Working-tree checks: none of `apps/desktop/{src,test,src-tauri,dist,node_modules,index.html,vite.config.ts,package.json,bunfig.toml,tsconfig.json}` exists on disk. `apps/desktop` now contains only `AGENTS.md`, `GEMINI.md`, `README.md`, `native/`, `specs/` (one historical evidence file). Deletions are unstaged; `git status` shows them as ` D` (recoverable with `git checkout HEAD -- apps/desktop`).

### 2.3 Root scripts and lockfile

- `package.json`: `typecheck` is now `packages/ai` + `apps/sidecar` + `bunx tsc -p tsconfig.scripts.json` (desktop step removed); `lint`, `build:types`, `check:skills`, `check:arch`, `test` preserved; added `desktop:test` (`cargo test --manifest-path apps/desktop/native/Cargo.toml --locked`) and `desktop:package` (`bun run scripts/package-native-windows.ts`). Workspace `devDependencies` remain `@types/bun` and `typescript` only.
- `bun.lock` refreshed (`bun install --lockfile-only --offline`): 565 deletions; **0** entries matching `react|react-dom|@astryxdesign|@tauri-apps|vite|tailwindcss`. `bun install --frozen-lockfile --offline` exits `0` ("Checked 21 installs across 20 packages (no changes)").
- `apps/desktop/native/Cargo.lock` unchanged; every Cargo command in §4 ran with `--locked`.

### 2.4 Architecture governance switched to the native-only topology

- `docs/architecture/layers.json`: three layers — `ai`, `sidecar`, `native-desktop` (all required; `apps/cli` stays the only optional member). `presentation` and `native-shell` layers removed. Dependency rules: `DEP-ALLOW-01` (ai→external), `DEP-ALLOW-02` (sidecar→ai/platform/self), `DEP-ALLOW-06` (native-desktop→gpui-kit/rust crates), `DEP-DENY-01/02/03` (layer leakage), `DEP-DENY-08` (cycles), `DEP-DENY-09` (`@openagent/ai/internal`), `DEP-DENY-10/11/12` (native crate + IPC + web-file bans), `DEP-DENY-13` (no imports of `apps/desktop/native`). Legacy-only rules `DEP-ALLOW-03/04/05` and `DEP-DENY-04/05/06/07` removed.
- `docs/architecture/ownership.json`: `secrets`, `sidecar-supervision`, `desktop-presentation-state` and `desktop-native-authority` now point at `apps/desktop/native/src/platform/{vault,keychain,supervisor,host,browser}.rs` and `features/chat/session.rs`; every evidence path exists on disk (enforced by `ARCH-OWNERSHIP-EVIDENCE`).
- `docs/architecture/contracts.json`: `ipcCommands` removed (no Tauri commands remain).
- `scripts/architecture/config.ts`: `REQUIRED_LAYER_IDS = ['ai','sidecar','native-desktop']`; `OPTIONAL_LAYER_IDS` and `IpcCommand` removed.
- `scripts/architecture/rules.ts`: `evaluateManifestRules` no longer reads `apps/desktop/package.json`; `evaluateImportEdges`/`evaluateAstSourceRules` keep `DEP-DENY-01/02/03/09/13` and drop the presentation-only branches; `evaluateNativeShellRules` and the Tauri IPC drift check removed; module doc updated. The cross-runtime guards that name `apps/desktop/src` were kept deliberately — they now reject any reference to the removed path.
- `scripts/lint.ts`: `TARGET_DIRS` covers `packages/ai/{src,test}` and `apps/sidecar/{src,test}` only; Astryx/React-specific rules (`astryx-subpath-import`, `no-raw-html-controls`, `no-jsx-return-annotation`, `useState/useMemo/useCallback` generics, `frontend-ai-sdk-isolation`) removed with the stack they guarded; kept `canonical-scope`, `no-var`, `no-any`, `no-nested-parameters-type`, `no-nested-ternary` (sidecar), `esm-only`, `no-silent-catch`, `async-await-boundary`, AI SDK UI-isolation, and the `apps/desktop/native` web-file ban (`collectNativeWebViolations`).
- `scripts/architecture/architecture.test.ts`: fixtures write `apps/desktop/native/Cargo.toml` instead of the legacy desktop manifests; `DEP-DENY-04` test rewritten as `DEP-DENY-02` (AI SDK importing an application layer in named/type-only/re-export/dynamic/relative forms); new `DEP-DENY-03` test (sidecar importing the native layer or `react`); IPC-drift assertions removed; cross-runtime native-import negative case moved from the deleted `apps/desktop/src/App.tsx` to `apps/sidecar/src/rogue.ts`. **15/15 pass.**

### 2.5 CI

`.github/workflows/ci.yml`: removed "Run legacy desktop unit tests", "Build legacy desktop frontend and run Astryx doctor", and "Verify legacy Rust shell (`src-tauri`)"; removed `apps/desktop/src-tauri/target/` from the Cargo cache; the native verification step is now unconditional ("Verify desktop (apps/desktop/native, GPUI Kit)" — `cargo fmt --check`, `cargo check --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`). All backend/governance steps unchanged.

### 2.6 Docs, instructions and historical labels

- Rewritten for the native-only desktop: `README.md`, `AGENTS.md`, `CLAUDE.md` (kept UTF-16 LE BOM + CRLF), `apps/desktop/AGENTS.md`, `apps/desktop/GEMINI.md`, `apps/desktop/README.md`, `docs/frontend-architecture.md` (foundations table, module map, dependency direction, FE rows, Models & providers section), `docs/provider-connections.md` (native vault, keychain, verification commands), `docs/brand-design-reference.md`, `docs/freehand/{baseline-5.0,implementation-roadmap}.md`. All required normative-guide references (`gpui-kit-design-guides/references/design-guides.md`, `gpui-kit/references/{coding-guides,conventions,recipes}.md`, `apps/desktop/native`) are still present — `check:skills` reports `instructions=4 violations=0`.
- New `specs/README.md` (per-spec status after Phase 9) and a one-line "Historical record" banner at the top of all 15 `specs/*/spec.md`.
- `docs/architecture-coverage.md`: Phase 9 row appended (canonical, non-historical sections untouched).

---

## 3. Legacy Frontend Dependency Checks

| Check | Result |
|---|---|
| Legacy packages in `bun.lock` (`react`, `react-dom`, `@astryxdesign*`, `@tauri-apps*`, `vite`, `tailwindcss`) | `0` matches |
| Root workspace `devDependencies` | `@types/bun`, `typescript` only |
| `bun install --frozen-lockfile --offline` | exit `0`, `Checked 21 installs across 20 packages (no changes)` |
| Legacy files remaining on disk under `apps/desktop/{src,test,src-tauri,dist,node_modules}` or root `index.html`/`vite.config.ts` | none (`git status` ` D` × 130, worktree absent) |
| Web files under `apps/desktop/native` (`collectNativeWebViolations`) | `0` violations |
| `@openagent/ai` / `apps/sidecar` / Tauri / provider-HTTP imports in `apps/desktop/native` (`ARCH-NATIVE-LAYER-BOUNDARY`, `DEP-DENY-10/11/12`) | `0` fatal |
| Production `.unwrap()`/`.expect()`/`panic!` in `apps/desktop/native/src` | `0` |
| Backend diff (`git status --porcelain packages/ai apps/sidecar`) | `0` lines |

---

## 4. Automated Verification Results (executed after the final edit)

| Gate | Command | Result |
|---|---|---|
| Native format | `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check` | clean (`FMT_OK`) |
| Native check | `cargo check --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets` | Finished, 0 warnings |
| Native clippy | `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings` | 0 warnings |
| Native tests | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked -j 2` | **102 passed, 0 failed** — lib 1, a11y 8, chat_session 5, chat_ui 8, connections 9, connections_ui 9, lifecycle 6, platform 13, preferences 9, providers_ui 8, transport 16, ui 10 |
| Native release build | `cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --release -j 2` | Finished (`58.96s`) |
| Windows release packaging | `bun run scripts/package-native-windows.ts --skip-build` | Staged `dist/native-windows` (3 files + `manifest.json`) |
| TypeScript typecheck | `bun run typecheck` | exit 0 (`packages/ai`, `apps/sidecar`, `tsconfig.scripts.json`) |
| Types build | `bun run build:types` | exit 0 |
| Repo lint + skills + architecture | `bun run lint` | `Lint passed (141 TypeScript files checked)`, `skills=31 guides=31 licenses=5 instructions=4 violations=0`, `fatal=0 advisory=2 filesAnalyzed=141 edgesAnalyzed=686 cycles=2` |
| Skill integrity (explicit) | `bun run check:skills` | `violations=0 exitCode=0` |
| Architecture gate (explicit) | `bun run check:arch` | exit 0, `fatal=0 advisory=2` (2 advisories are the pre-existing intra-layer cycles inside `packages/ai/src/core`) |
| Architecture fixtures | `bun test scripts/architecture/architecture.test.ts` | **15 passed / 0 failed** (70 expects) |
| Repository suite | `bun test` | **237 pass / 9 skip / 0 fail** (246 tests, 51 files, 1727 expects) — 38 desktop React/Vitest tests retired with the legacy app (Phase 0 baseline recorded 275; the 9 skips are live-network/fixture tests unchanged) |
| Frozen install | `bun install --frozen-lockfile --offline` | exit 0 |

Environment note: the first `cargo test` invocation failed with `error[E0786] … The paging file is too small for this operation to complete (os error 1455)` while many test binaries linked in parallel on the 8 GB host. Re-running the identical command with `-j 2` succeeded with 102/102 passing. No source change was involved.

---

## 5. Windows Release Rehearsal on the Final Revision

`python docs/gpui-migration/evidence/run-phase-8-rehearsal.py` (exit `0`, `failures: []`, `capturedAtUtc: 2026-12-16T02:53:11Z`, launch directory outside the checkout). The **release** binary is driven through Windows UI Automation; the sidecar is the real bundled Bun bundle against a loopback mock Bifrost gateway.

| Rehearsal | Observed |
|---|---|
| PE / resource inspection | imports 36 DLLs, `webviewImports: []`, version info `OpenAgent\|OpenAgent desktop shell (GPUI Kit)\|openagent-native.exe`, icon `32x32` |
| Fresh profile | window opened, `Settings` `INVOKED`, sidecar `Running` (`Vault bridge Ready on 127.0.0.1:53083. Sidecar Running on 127.0.0.1:53084.`), appearance `INVOKED`, zoom `INVOKED`, `preferences.json` = `{appearance: dark, textScalePercent: 150, reduceMotion: system, providerAliases: {}}`, exit with `orphanSidecars: []` in `0.8s` |
| Existing-connection profile | connection restored from the OS keychain (`connectionRestored: true`), `Select model` / `modelPickerInvoked: INVOKED`, `Send` `enabled` then `INVOKED`, composer typed through the real keyboard path (`VALUE=Hello from the release build`), transcript settled `2 message(s) sent` / `18 tokens`, gateway log recorded `POST /v1/chat/completions` for `anthropic/anthropic-chat-model`, `orphanSidecars: []` (`0.4s`) |
| Rollback drill | sidecar removed from the copied candidate → window still opens, runtime panel shows `Sidecar Failed: Unable to locate the Bun sidecar entry (sidecar/src/main.ts or sidecar/main.js); set OPENAGENT_SIDECAR_ENTRY to override.`, preserved copy restored → window, sidecar `Running`, connection restored, no orphans, user data untouched |
| WebView2 | `processesBefore: 6`, `processesAfter: 6`, `importsContainingWebview: []`, `loaderDllInStage: []` |

Full machine-readable record: [evidence/phase-8-rehearsal.json](evidence/phase-8-rehearsal.json) (rewritten by this run; the evidence file name is intentionally kept so the Phase 8 harness and reports stay reproducible).

Credential/data side effects: the rehearsal seeds its connection through the debug driver build (`--features driver`), which writes one keychain entry `provider:openagent-<uuid>` under the unchanged service `dev.openagent.desktop` holding the mock key `sk-release-rehearsal`. It does not overwrite existing provider entries: the Windows Credential Manager now lists 36 `provider:*` entries for this service (31 at Phase 8). The application data directory used by the user is not touched (each rehearsal uses a fresh temp profile).

---

## 6. Rollback

The cutover is one commit (`c5612094ecb17f5174ac982e7e60a123bd24f1e791afb2968c7c10723b100d1e`), so rolling back is a git operation, not a folder swap:

1. `git revert c5612094ecb17f5174ac982e7e60a123bd24f1e791afb2968c7c10723b100d1e` (or `git checkout 05c2c7a -- .`) restores the legacy React/Vite/Astryx/Tauri tree, the old scripts/lockfile, the previous governance/lint/CI files and the unlabelled specs in one step. Nothing in `packages/ai` or `apps/sidecar` was changed by the commit, so no backend rollback is needed.
2. Artifact-level rollback: replace `dist/native-windows` with the previous verified Phase 8 candidate (`openagent-native.exe` `0ca032d1959223c2868d91ffe03c71af572688a80052f5ed75f542f3e8156e84`). User data and credentials are never touched by that swap.

---

## 7. Open Items and Next Phase

**`OPEN` (recorded, never marked PASS):**

1. **Human reviewer sign-off** on the cutover and on the release candidate (unchanged from Phase 8 §7).
2. **Clean second Windows environment** rehearsal — still not available; the equivalent checks ran on this host.
3. **Live Narrator narration instrumentation** — UIA activation is verified; speech output is not instrumented.
4. **Phase 0 deferral precondition not met.** The owner-authorized Phase 0 deferral required the outstanding legacy baseline measurements (elevated Windows ETW `p95`, remaining live WebView2 checks) to be completed *before* the old frontend became unavailable, and Phase 8 §8 restated that. The legacy frontend was removed in this phase, so the legacy measurements can no longer be taken without reverting the cutover (§6). Recorded as an unmet precondition, not a pass.
5. **WF-13 plugin-backed provider execution** — still blocked: no `/v1/plugins` route exists; providers stay visible and disabled (asserted by tests).
6. **Remote CI run** — the cutover was pushed to `origin/feature/freehand-integration` (`b9998bd`), which contains the updated `.github/workflows/ci.yml`. Immediately after the push, GitHub's public API reported `0` workflow runs for the repo (`/actions/runs?per_page=5` → `total_count: 0`) and `0` registered workflows (`/actions/workflows` → `total_count: 0`), and `gh` is not installed here, so no remote workflow result can be claimed; Actions appear not to be active for this repository (possibly disabled in repo settings — unverifiable without authentication). Only the equivalent local gates are recorded as executed (§4).
7. **Rehearsal keychain residue** — test entries `provider:openagent-<uuid>` (mock key `sk-release-rehearsal`) accumulate per rehearsal run under `dev.openagent.desktop` (36 entries after this run). Removing them requires `cmdkey` deletes, which were not performed without explicit approval.

**Resolved before closing the phase:** the cutover commit was created (`c5612094ecb17f5174ac982e7e60a123bd24f1e791afb2968c7c10723b100d1e`, 239 files, 0 backend files) and pushed to `origin/feature/freehand-integration`; scope checks on the commit show `0` files under `packages/ai` or `apps/sidecar`, `0` tracked legacy paths left under `apps/desktop/{src,test,src-tauri}`, 29 exact `R100` asset renames (`git diff -M` confirms the assets are byte-identical), and a clean working tree apart from an unrelated untracked `.perch/` tool directory.

**Next Eligible Step:** none scheduled — Phase 9 is the final phase of the migration plan. Follow-ups are the `OPEN` items above (human review, clean-environment rehearsal, WF-13, the legacy measurement waiver decision, CI run, commit, keychain cleanup).
