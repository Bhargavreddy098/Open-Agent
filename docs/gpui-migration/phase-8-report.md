# Phase 8 — Windows Release Rehearsal

> **Status:** **`PASS`** with recorded `OPEN` items (see §8). Phase 0 remains `OPEN` under the owner-authorized limited deferral recorded in [phase-0-baseline.md](phase-0-baseline.md#64-authorized-limited-phase-0-deferral-2026-12-14).
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md)
> **Scope:** Phase 8 only — rehearse the **release** native executable copied outside the repository checkout, on a fresh profile, on an existing credential/connection profile, and through a rollback drill; document the consequences of removing Tauri bundling; leave the legacy desktop as the default. `apps/sidecar`, `packages/ai`, `apps/desktop/src`, and `apps/desktop/src-tauri` are unmodified.

---

## 1. Phase Report Summary

- **Phase Number & Status:** Phase 8 — **`PASS`**, with the `OPEN` items in §8 recorded explicitly.
- **Tested Revision:** `05c2c7a4f197ea5ec2fe8029b51dd24e91e00943d8130702a01f85ee093eb5ef` plus the uncommitted GPUI migration diff (`apps/desktop/native/**`, `scripts/package-native-windows.ts`, `docs/gpui-migration/**`, `docs/architecture-coverage.md`). `manifest.workingTreeDirty: true`.
- **Candidate Artifacts (`dist/native-windows`):**

  | File | Bytes | SHA-256 |
  |---|---:|---|
  | `openagent-native.exe` | 29,893,120 | `0ca032d1959223c2868d91ffe03c71af572688a80052f5ed75f542f3e8156e84` |
  | `sidecar/main.js` | 715,201 | `2f1001ae4137ff6b005e07964239d335bd1fee48476cb286a164600b9674502e` |
  | `LAUNCH.txt` | 2,434 | `0d1ec951d16c1153b0bdc09606e8c5488b132ec891ba3e8d594f755169bbeab1` |

- **Toolchain pinned by `manifest.json`:** `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1 (3acc79c0c 2026-11-05)`, `bun 1.4.4`; UI crate `gpui-kit = "=1.0.0"`.
- **Skipped Checks:** None that gate this phase. Four items are recorded `OPEN` in §8 and none is marked `PASS`.
- **Guides, Sources & Decisions Read in This Phase:** [OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md) (Phase 8 criteria), [phase-7-report.md](phase-7-report.md), root [AGENTS.md](../../AGENTS.md) (native boundaries), and the pinned crate sources that decide trigger/accessibility behaviour: `gpui-0.3.0/src/window/a11y.rs` + `src/window.rs` (`handle_a11y_action`, `dispatch_mouse_event`), `gpui-0.3.0/src/elements/div.rs` (`write_a11y_info` — `Action::Click` is added only when a click listener exists), `gpui-base-1.0.0/src/button.rs`, `gpui-base-1.0.0/src/popover.rs` + `src/popup.rs`, `gpui-component-1.0.0/src/popover.rs`. No visual design decision was taken in this phase, so the design guides were not re-read beyond what Phase 7 recorded.

---

## 2. What Was Found and Fixed

The handed-over Phase 8 rehearsal ran green on the artifact checks but reported three failures: *"the model was not offered in the picker"*, *"the chat reply never reached a terminal status"*, and *"the release chat never reached the gateway"*.

### 2.1 Root cause (measured, not guessed)

Driving the release window through Windows UI Automation showed the two controls were present but **not activatable**:

```
ControlType.Button | Select model | id=        PATTERNS= (empty)   ENABLED=true
ControlType.Button | Send | id=                 PATTERNS= (empty)   ENABLED=false
ControlType.Button | Settings | id=             PATTERNS=InvokePatternIdentifiers.Pattern
```

- `gpui`'s `Div::write_a11y_info` adds `accesskit::Action::Click` **only when the element carries a click listener**; `gpui-base::Button` attaches that listener only for an enabled button with `on_click`.
- The model-picker trigger is a `Button` handed to `gpui_component::Popover::trigger`. The popover opens/closes it from the wrapper's mouse-down handler, so the button itself had no click listener — an assistive-technology user could not press it (WCAG 4.1.2 Name, Role, Value), and UIA could not either.
- `Send` was disabled only because no model was ever selected, so it inherited the same gap. The gateway failure followed from `Send` never firing.
- The debug-driver tests passed because the driver clicks through the internal pointer path, which does reach the popover wrapper. This gap only appears in the shipped binary — exactly what a release rehearsal is for.

### 2.2 Fix

| Area | Change | File |
|---|---|---|
| Model-picker trigger a11y + behaviour | The trigger records whether the picker was open when the pointer went down (`capture_any_mouse_down`, which runs before the popover's capture-phase outside-press dismissal for the same press) and carries its own `on_click` toggle. Press, keyboard (`Ctrl+/`, `Enter`/`Space`) and UIA `Invoke` (which synthesises press + release) each toggle exactly once, and pressing the trigger while the picker is open leaves it closed. | `apps/desktop/native/src/features/chat/chat_view.rs` |
| Regression test | New a11y test asserts the trigger's accessibility node advertises `Click` (`on_action: ["Click","Focus"]`), that a press opens the picker, and that a second press closes it. | `apps/desktop/native/tests/a11y.rs` |
| Release documentation | `LAUNCH.txt` now documents the folder as the whole release (no installer, no Tauri bundle), the embedded icon/version resource, that the executable resolves `sidecar/main.js` beside itself so the working directory does not matter, the upgrade path, and the existing prerequisites/logs/rollback notes. | `scripts/package-native-windows.ts` |
| Formatting | `cargo fmt` reflow of the bundled-sidecar path test handed over unformatted. | `apps/desktop/native/tests/platform.rs` |

### 2.3 Honest note on one intermediate run

After the fix, the first rehearsal still reported *"a Bun sidecar survived exit"* for both profiles. Cause: two `bun.exe ... sidecar/main.js` processes left behind by manual diagnostic probes launched from a scratch staged copy (`C:\tmp\p8\stage`) with `terminate()` — which does not run the app's quit hook. They were killed and the rehearsal re-run: `0` orphan sidecars on every exit. No application code changed between the two runs.

---

## 3. Release Bundling Story (what replaces Tauri bundling)

| Concern | How the native release handles it |
|---|---|
| Distribution unit | A folder (`dist/native-windows`) copied anywhere; no installer, no service, no registry entry. |
| Resources / icon | Icon and version resource embedded in the executable by `apps/desktop/native/build.rs`: `ExtractAssociatedIcon` reports a `32x32` icon and the version resource reads `OpenAgent\|OpenAgent desktop shell (GPUI Kit)\|openagent-native.exe`. Note for Phase 9: `build.rs` takes the icon from the shared `apps/desktop/src-tauri/icons/icon.ico`, which must be relocated before `src-tauri` is deleted. |
| Sidecar entry | `sidecar/main.js` (single-file Bun bundle of `apps/sidecar`) next to the executable; resolved relative to the executable, so the launch working directory is irrelevant. `OPENAGENT_SIDECAR_ENTRY` overrides it. |
| Bun runtime | Documented prerequisite (`bun 1.4.x` on `PATH` or `OPENAGENT_BUN_PATH`); not embedded. Without it the window still opens and the Runtime panel shows the missing-prerequisite error. |
| WebView2 / Tauri / .NET | Not used: no WebView2 DLL in the 36 PE imports, no WebView2 process created or removed, no Tauri runtime. |
| Logs | Diagnostics on stderr; sidecar stderr forwarded with a `[sidecar]` prefix. |
| User data | `%LOCALAPPDATA%\openagent\preferences.json` (or `OPENAGENT_DATA_DIR`); credentials in Windows Credential Manager under `dev.openagent.desktop`, `provider:<providerId>`. |
| Upgrade | Replace the folder; data and credentials live outside it and are kept. The sidecar bundle travels with the folder. |
| Rollback | Copy the preserved previous folder back; user data untouched. |

---

## 4. Real Windows Release Rehearsal

Reproduce with:

```powershell
cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver
bun run scripts/package-native-windows.ts --skip-build
python docs/gpui-migration/evidence/run-phase-8-rehearsal.py
```

`run-phase-8-rehearsal.py` copies the staged release to a temp folder **outside the checkout**, starts the loopback mock Bifrost gateway, and drives the release window only through Windows UI Automation (`uia-driver.ps1`) — the shipped binary does not contain the debug stdin driver.

**`phase-8-rehearsal.json` → `failures: []`, exit `0`:**

| Rehearsal | Result |
|---|---|
| Artifact | `launchDirectoryIsOutsideRepo: true`; `webviewImports: []`; `loaderDllInStage: []`; WebView2 processes `6 → 6` (not uninstalled); `versionInfo` and `icon` as in §3. |
| Fresh profile | Window opened, `Settings` invoked, `Vault bridge Ready on 127.0.0.1:53045. Sidecar Running on 127.0.0.1:53046.`; `Dark` and `150%` invoked and persisted (`appearance: dark`, `textScalePercent: 150`); close → `0` orphan sidecars in `0.5 s`. |
| Existing profile | Connection created through the debug driver against the same data dir and OS keychain (`seedExistingProfile: ok`, `14` commands); release window restored it (`connectionRestored: true`), picker became enabled, `Select model` **INVOKED**, `Anthropic / anthropic-chat-model` **INVOKED**, composer typed `Hello from the release build`, `Send` **INVOKED**, reply settled at `18 tokens`; gateway logged `POST /v1/chat/completions` (`model: anthropic/anthropic-chat-model`, `promptPreviewLen: 28`); close → `0` orphan sidecars in `0.5 s`. |
| Rollback | Candidate copied aside, then broken on purpose (`sidecar/main.js` removed): window opened and the Runtime panel showed `Vault bridge Stopped. Sidecar Failed: Unable to locate the Bun sidecar entry ...`; preserved copy restored over it → window, sidecar `Running`, stored connection and preferences intact; `0` orphan sidecars throughout. |

---

## 5. Accessibility & Design Review Carried Into the Release

- The release fix above closes a WCAG 2.2 SC 4.1.2 gap that the debug-driver tests could not see: the picker trigger now exposes `role: Button`, `on_action: ["Click","Focus"]`, and its name updates with the selected model.
- Phase 7's accessibility evidence (contrast contract in both modes, 100/125/150/200% zoom, Tab order, Escape focus return, motion preference) is unchanged and re-verified by `cargo test --test a11y` (`8/8`) on this revision.
- No visual or layout change was made in this phase, so no new design-guide checklist item applies; the release rehearsal itself is the new evidence.

---

## 6. Automated Verification Results

All commands run on the final post-edit revision:

| Gate | Command | Exit | Observed Result | Status |
|---|---|---:|---|---|
| Rust format | `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check` | `0` | clean | **PASS** |
| Native check | `cargo check --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets` | `0` | clean | **PASS** |
| Native Clippy | `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -j 2 -- -D warnings` | `0` | `0` warnings | **PASS** |
| Native tests | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked -j 1` | `0` | `102 passed, 0 failed` (`lib` 1, `a11y` 8, `chat_session` 5, `chat_ui` 8, `connections` 9, `connections_ui` 9, `lifecycle` 6, `platform` 13, `preferences` 9, `providers_ui` 8, `transport` 16, `ui` 10) | **PASS** |
| Release build | `cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --release` | `0` | clean | **PASS** |
| Release rehearsal | `python docs/gpui-migration/evidence/run-phase-8-rehearsal.py` | `0` | `failures: []` (§4) | **PASS** |
| Legacy Tauri tests | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --locked -j 2` | `0` | `14 passed, 0 failed` | **PASS** |
| Typecheck | `bun run typecheck` | `0` | clean | **PASS** |
| Lint + skills + arch | `bun run lint` | `0` | `skills=31 guides=31 licenses=5 instructions=4 violations=0`, `counts: fatal=0 advisory=2 filesAnalyzed=202 edgesAnalyzed=1032 cycles=2` | **PASS** |
| Repo tests | `bun test` | `0` | `275 pass, 9 skip, 0 fail` across `59` files | **PASS** |
| Production panic ban | `grep -rnE "\.(unwrap\|expect)\(\|panic!\(" apps/desktop/native/src` | `1` | `0` occurrences | **PASS** |
| Backend / legacy diff | `git status --short apps/sidecar packages/ai apps/desktop/src apps/desktop/src-tauri` | `0` | empty | **PASS** |

New test in this phase: `a11y::the_model_picker_trigger_exposes_its_click_action_and_closes_on_a_second_press` (activates the accessibility tree in the test platform, asserts `on_action` contains `Click`, press opens, second press closes).

---

## 7. Human Review

The release rehearsal is automated (UIA). No human reviewer test pass was performed in this session and none is claimed: see `OPEN` item 1 in §8. The Phase 0 baseline's own human-review items also remain open unchanged.

---

## 8. Open Items, Rollback and Next Phase

**`OPEN` (recorded, never marked PASS):**

1. **Human reviewer test result on the release candidate** — the Phase 8 pass criteria ask for a human reviewer's test result; an agent can record the automated rehearsal (§4) but cannot supply that sign-off.
2. **A second clean Windows environment** — no clean VM or second machine was available in this session. The equivalent available checks ran (candidate copied outside the checkout, isolated data dirs, fresh profile, no WebView2 uninstall); a genuinely clean OS rehearsal remains open.
3. **Live screen-reader narration** — the release now exposes `Click` actions on the picker trigger (measured via UIA), but Narrator speech output is still not instrumented.
4. **Phase 7 / Phase 0 `OPEN` items carried unchanged** — plugin-backed provider execution (WF-13: no `/v1/plugins` route), elevated Windows ETW `p95`, and the limited Phase 0 deferral items; they must close before Phase 9 retires the legacy frontend.

**Safe Rollback:** revert the Phase 8 edits in `apps/desktop/native/src/features/chat/chat_view.rs`, `apps/desktop/native/tests/a11y.rs`, `apps/desktop/native/tests/platform.rs` (formatting only), `scripts/package-native-windows.ts` (launch notes), `docs/gpui-migration/phase-8-*`, `docs/gpui-migration/evidence/{run-phase-8-rehearsal.py,uia-driver.ps1,phase-8-rehearsal.json}`, and the Phase 8 section of `docs/architecture-coverage.md`. Backend, AI SDK and legacy desktop files are untouched. For the artifact itself, the rollback procedure rehearsed in §4 is the documented path: copy the preserved previous folder back; user data and credentials are never touched by a folder swap.

**Next Eligible Phase:** **Phase 9 — Single cutover and cleanup** (awaiting explicit approval; do not auto-start). Prerequisites: the human reviewer sign-off (item 1) and a decision on the remaining `OPEN` items; until then the legacy desktop app remains the default. Phase 9 carry-over found here: the native build's icon resource is read from `apps/desktop/src-tauri/icons/icon.ico`, so that asset must be moved to a retained location before `src-tauri` is deleted.
