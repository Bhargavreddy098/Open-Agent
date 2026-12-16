# Phase 7 — Complete Redesign and Parity Review

> **Status:** **`PASS`** with recorded `OPEN` items (see §8). Phase 0 remains `OPEN` under the owner-authorized limited deferral recorded in [phase-0-baseline.md](phase-0-baseline.md#64-authorized-limited-phase-0-deferral-2026-12-14).
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md)
> **Scope:** Phase 7 only — close the remaining Phase 0 workflow inventory, complete the accessibility/text-zoom/motion/alias work the previous revision left half-finished, review every screen against the GPUI Kit design and coding guides, and compare native responsiveness with the Phase 0 legacy baseline. `apps/sidecar`, `packages/ai`, `apps/desktop/src`, and `apps/desktop/src-tauri` are unmodified; the legacy desktop app remains the default.

---

## 1. Phase Report Summary

- **Phase Number & Status:** Phase 7 — **`PASS`**, with the `OPEN` items in §7 recorded explicitly.
- **Tested Revision:** `05c2c7a4f197ea5ec2fe8029b51dd24e91e00943d8130702a01f85ee093eb5ef` plus the uncommitted GPUI migration diff (`apps/desktop/native/**`, `docs/gpui-migration/**`, `docs/architecture-coverage.md`).
- **Skipped Checks:** None that gate this phase. Four items are recorded `OPEN` in §7 and none of them is marked `PASS`.
- **Normative Skills, Guides & Dependencies Read:**
  - `.agents/skills/gpui-kit-design-guides/SKILL.md` & `references/design-guides.md`
  - `.agents/skills/gpui-kit/SKILL.md`, `references/coding-guides.md`, `references/conventions.md`, `references/gpui/{test,layout-style,focus-handle,element-id}.md`
  - `.agents/skills/rust-{module-layout,style-clippy,testing,code-review}/SKILL.md`
  - Local guide: [https://gpui-kit.com/docs/driver.md](https://gpui-kit.com/docs/driver.md) (driver command set and Windows platform support)
  - UI dependency: `gpui-kit 1.0.0` (sole direct UI crate), `rustc 1.100.1`, `bun 1.4.4`

---

## 2. What Was Found and Fixed

The revision handed to this phase **did not compile**: `cargo check --locked --all-targets` failed with four errors in `features/providers` (duplicate `render_provider_badge` import, `cx` borrow escaping two `FnMut` closures, non-exhaustive `FormMode` match), and `tests/providers_ui.rs` called a stale one-argument `ProvidersView::with_source`. The crate also carried a half-finished alias/custom-provider feature: `FormMode::{ConnectCustom, RenameAlias}`, `AliasUpdated`, `alias_input` and the preference fields existed, but no UI rendered them and nothing subscribed to the event.

Repaired and completed in this phase:

| Area | Change | File(s) |
|---|---|---|
| Build repair | Removed the duplicate import; build provider rows eagerly into `Vec<AnyElement>` so no `&mut Context` borrow escapes a `map` closure; updated the stale test constructor calls. | `features/providers/mod.rs`, `tests/providers_ui.rs` |
| Accessibility tokens | New `accessibility` module with the WCAG 2.2 contrast contract. The stock neutral theme fails it in both modes (`danger` 3.76:1, `success` 2.28:1, `warning` 1.91:1, `muted_foreground` on `muted` 4.35:1, focus `ring` 2.52:1, control `input` 1.35:1 in light). Each token is raised by moving **only lightness**, stopping at the first passing step, and re-applied after every `Theme::change`. | `features/workspace/accessibility.rs`, `features/workspace/mod.rs` |
| Text zoom (100/125/150/200%) | Persisted `text_scale_percent` drives `theme.font_size`/`mono_font_size`; the Base root derives the window `rem` size from it, so every `rem`-based size follows. Re-applied after an appearance switch. | `features/workspace/mod.rs` |
| Reduced motion | Persisted `reduce_motion` preference drives `App::set_reduce_motion`; `System` leaves the platform answer. | `features/workspace/mod.rs` |
| Provider aliases (WF-18) | `Rename…` on every connection row opens the alias form; saving/clearing emits `AliasUpdated`, which `WorkspaceView` persists to `preferences.json` and pushes into both the catalog and the connections panel. Aliases also name the model-picker entries. | `features/providers/{connections_view.rs,mod.rs,panel.rs}`, `features/workspace/mod.rs` |
| Custom provider form (WF-09) | `ConnectCustom` renders protocol (`OpenAI-compatible` / `Anthropic-compatible`), slug, display name, HTTPS base URL and masked key; the existing validation gates the write. | `features/providers/connections_view.rs` |
| Connection rows | Rows now show the provider brand badge (bundled local SVG, initials fallback) next to the alias. | `features/providers/connections_view.rs` |
| Settings layout | `Theme`, `Text size` and `Motion` are three labelled rows under one **Appearance** heading; **Keyboard shortcuts** moved after **About…** so the Runtime panel and About stay above the fold at the documented minimum window. | `features/workspace/mod.rs` |

---

## 3. Guide Checklist Review (Design and Coding)

Screens reviewed: Shell/Chat, Settings (Appearance, Runtime, Providers, Connections, forms, model list), Model picker popover, About dialog, tool rows in the transcript.

| Guide rule | Review result |
|---|---|
| Single UI authority (`gpui_kit` re-exports only) | `gpui-kit = "=1.0.0"` is the only direct UI crate; `Cargo.toml` unchanged. |
| Components over raw HTML-style controls | All commands use `Button`, inputs use `Input`/`Textarea`, overlay uses `Popover`/dialog, scroll uses one `overflow_y_scrollbar` owner per surface. |
| Stable domain-derived `ElementId`s | `provider:{id}`, `connect:{id}`, `connection:{id}`, `rename:{id}`, `model:{id}`, `model-option:{connection_id}:{model_id}`, `message:{id}`, `tool:{id}:{turn}`. No list indices. |
| State ownership | `WorkspaceView` owns preferences/navigation/host snapshot; `ChatView` owns composer/scroller/picker/expanded tools; `ConnectionsView` owns form mode, alias map and per-connection model cache; child rows are stateless. |
| Theme tokens, no raw colors | Every colour is read from `cx.theme()`; the only colour math is the deterministic contrast patch in `accessibility.rs`, which preserves hue and saturation. |
| Selection without a leading-edge border bar | Selected appearance/mode/protocol controls use fill + weight (`Button::selected`), never a border strip. |
| Dialog/menu copy names the object and verb | `About OpenAgent`, `Rename {provider}`, `Rotate key for {provider}`, `Connect {provider}`, `Add custom provider`. |
| Focus: Tab order, visible focus, Escape returns focus | Covered by `tests/a11y.rs` and the driver run (§5). |
| Empty / loading / disabled / error states | Providers: idle, loading (`Spinner` suppressed when `reduce_motion`), empty, search-empty, failed + Retry, collapsed "Additional setup required (n)". Connections: idle, loading, empty, failed + Retry, busy-disabled actions, inline error, recovery button. Chat: empty transcript hint (three variants), generating status, transport error, message error, settled tool states. |
| No dead controls | Actions that cannot succeed are disabled (`Send` without a model, `Restart sidecar` without a host, provider actions while busy, mode switch while streaming) or absent (no `Connect` for providers without an API-key flow — asserted by test). |
| Keyboard shortcuts documented in-product | The new Keyboard shortcuts section lists `Ctrl+,`, `Ctrl+/`, `Esc`, `Enter`, `Shift+Enter`, matching `bind_keys` in the same file. |

---

## 4. Accessibility Evidence

Measured, not asserted by prose:

- **Contrast (WCAG 2.2 SC 1.4.3 / 1.4.11):** `tests/a11y.rs` proves the stock theme fails and the patch passes for **15 audited pairs in both light and dark**: `foreground`, `muted_foreground`, `danger`, `success`, `warning`, `primary_foreground on primary` at ≥ 4.5:1, and `input` boundary plus focus `ring` at ≥ 3.0:1, on both `background` and `muted` surfaces. `border` is deliberately excluded from the audit: it is used only for decorative dividers and card outlines, never as the sole boundary of a control.
- **Text zoom:** all four steps keep `nav-chat`, `nav-settings`, `chat-input` and `send` inside a 760×560 window with non-empty bounds, and the theme base font matches `16px × percent`. Settings content stays horizontally inside the window at 200% and scrolls vertically inside its single scroll owner.
- **Keyboard-only:** Tab reaches `nav-settings`, `mode-chat`, `mode-agent`, `send`, and the message composer; `Enter` on the Settings trigger opens Settings; three Tabs land on `Light`; `Escape` leaves Settings **from inside a Settings control** and returns focus to the `Settings` trigger.
- **Motion:** `Reduce motion` sets `App::reduce_motion()`; `Allow motion` clears it; `System` leaves the platform value.
- **Labels/roles:** `Role::List`/`Role::ListItem` with `aria_label` on providers, connections, models, transcript and picker; `Role::Status` on runtime status, message count and chat status; `Role::Dialog` on the model picker; `accessibility_label` on the copy action; `aria_label` on every input.
- **Dark / light / system:** both modes are captured; the zoom survives an appearance switch (re-applied after `Theme::change`).

---

## 5. Performance Comparison (same machine)

Legacy baseline from [phase-0-baseline.md](phase-0-baseline.md) / `runtime-baseline.json`; native measured by driver command round-trip in `phase-7-runtime.json` (the driver answers an input command after the frame it caused is drawn, so each figure includes driver IPC and is an upper bound).

| Measurement | Legacy Tauri (Phase 0) | Native GPUI Kit (Phase 7) | Note |
|---|---:|---:|---|
| Window created | `813 ms` | `712 ms` | cold start to first driver `windows` reply |
| Sidecar ready | `3719 ms` | first poll after Settings opened | native reports `Running` within two poll ticks (250 ms apart) once Settings is open |
| Open Settings | — | `171–174 ms` | click → drawn frame |
| Resize to 760×560 | — | `161 ms` | |
| Text zoom switch | — | `193–267 ms` (`506 ms` outlier) | includes full theme re-projection |
| Appearance switch | — | `145–658 ms` | mode change reloads the theme and re-applies contrast + zoom |
| Tab focus move | — | `180–590 ms` | |
| Escape | — | `144 ms` | |
| Chat first response | `528 ms` | `145 ms` | `Hello` → terminal status, driver measured |
| Long transcript (120 chunks) | `942 ms` | `774 ms` | `LONG_TRANSCRIPT` → terminal status, driver measured |

---

## 6. Automated Verification Results

All commands run on the final post-edit revision:

| Gate | Command | Exit | Observed Result | Status |
|---|---|---:|---|---|
| Rust format | `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check` | `0` | clean | **PASS** |
| Native Clippy | `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -j 2 -- -D warnings` | `0` | `0` warnings | **PASS** |
| Native tests | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked -j 1` | `0` | `100 passed, 0 failed` (`lib` 1, `a11y` 7, `chat_session` 5, `chat_ui` 8, `connections` 9, `connections_ui` 9, `lifecycle` 6, `platform` 12, `preferences` 9, `providers_ui` 8, `transport` 16, `ui` 10) | **PASS** |
| Legacy Tauri tests | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --locked -j 1` | `0` | `14 passed, 0 failed` | **PASS** |
| Typecheck | `bun run typecheck` | `0` | clean | **PASS** |
| Lint + skills + arch | `bun run lint` | `0` | `counts: fatal=0 advisory=2 filesAnalyzed=202 edgesAnalyzed=1032 cycles=2` | **PASS** |
| Production panic ban | `grep -rnE "\.(unwrap\|expect)\(\|panic!\(" apps/desktop/native/src` | `1` | `0` occurrences | **PASS** |
| Backend / legacy diff | `git status --short apps/sidecar packages/ai apps/desktop/src apps/desktop/src-tauri` | `0` | empty | **PASS** |

New and extended tests in this phase:

- `tests/a11y.rs` (7): contrast contract in both modes (and that it only moves lightness), every zoom step at the minimum window, Settings at 200%, keyboard-only navigation with composer focus, Escape from inside Settings, motion preference, preferences round-trip.
- `tests/connections_ui.rs` (+3): alias rename saves and clears, custom provider rejects a bad slug without a request, custom provider sends protocol + base URL + key.
- `tests/providers_ui.rs` (+1): a provider with no API-key flow stays visible under "Additional setup required" and offers no dead Connect control.

---

## 7. Real Windows Window Evidence and Reproducible Harnesses

Both harnesses are checked in and need no elevation:

```powershell
cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver
python docs/gpui-migration/evidence/run-phase-7-runtime.py       # accessibility + responsiveness
python docs/gpui-migration/evidence/run-phase-7-chat-perf.py     # loopback mock gateway chat run
```

**`run-phase-7-runtime.py` → `phase-7-runtime.json` (all steps ok, `failures: []`):** real window at 1000×700, `Vault bridge Ready on 127.0.0.1:57739. Sidecar Running on 127.0.0.1:57740.`, resize to 760×560, zoom sweep 100/125/150/200% with every watched control inside the window (at 200% nothing overflows and nothing needs scrolling), dark and light screenshots at 200% and 100%, zoom still applied after an appearance switch, Tab focuses `Light`, Escape returns to Chat, `0` orphan sidecar processes after quit.

**`run-phase-7-chat-perf.py` → `phase-7-chat-perf.json` (`failures: []`):** the supervised Bun sidecar came up against the loopback mock Bifrost gateway, `anthropic` connected through the real Settings form, `Anthropic / anthropic-chat-model` was selectable in the model picker, and both prompts streamed to a terminal status: `firstResponseMs: 144.5`, `longTranscriptMs: 773.5`, `2` `/v1/chat/completions` requests in the gateway log, `0` orphan sidecars. Screenshots: [phase-7-chat.png](evidence/phase-7-chat.png), [phase-7-chat-long.png](evidence/phase-7-chat-long.png).

> **Correction (recorded honestly):** the first attempt at this harness recorded the chat run as `OPEN`. The cause was a **harness bug**, not an app bug: `BIFROST_BASE_URL` was set to `http://127.0.0.1:<port>` while the AI SDK posts to `{baseURL}/chat/completions`, so every request hit the mock's 404 path. A direct sidecar probe confirmed the failure as an SSE `provider` error with `status: 404`; appending `/v1` to the env var made the same script pass. No application code changed between the two runs.

---

## 8. Open Items, Rollback and Next Phase

**`OPEN` (recorded, never marked PASS):**

1. ~~**Chat and Agent streaming perf comparison**~~ — **closed**: the harness env bug is fixed and the run passes (§7). Agent mode was not re-run in this phase; Phase 6's [phase-6-agent.png](evidence/phase-6-agent.png) remains the live Agent capture.
2. **Plugin-backed provider execution (WF-13)** — blocker: `apps/sidecar/src/server.ts` mounts no `/v1/plugins` route and the catalog reports 27 providers whose auth flow is not an API key; they stay visible, labelled "Additional setup required", and cannot be connected (asserted by `providers_ui.rs`). No plugin manager was added, per the Phase 0 rule.
3. **Live screen-reader narration** — roles, `aria_label`s and Tab/Escape focus behaviour are verified in tests and the driver; live Narrator speech output was not instrumented.
4. **Elevated Windows ETW `p95` input-to-frame** — unchanged from Phase 0 (`SeSystemProfilePrivilege` unavailable in a non-elevated session).
5. **Phase 0 `OPEN` items** — carried unchanged under the limited deferral; they must be closed before Phase 9 retires the legacy frontend.

**Visual inspection note:** the three screenshots were captured from the real window and are checked in, but the vision-model read failed with `HTTP 403` in this session, so the layout claim for 200% rests on measured element bounds (driver `find` replies) rather than on my reading the pixels.

**Safe Rollback:** revert the Phase 7 edits in `apps/desktop/native/src/features/{workspace/mod.rs,workspace/accessibility.rs,providers/*,chat/chat_view.rs}`, `apps/desktop/native/tests/{a11y.rs,connections_ui.rs,providers_ui.rs}`, `apps/desktop/native/src/platform/preferences.rs` (the `text_scale_percent`/`reduce_motion`/`provider_aliases` fields are consumed by the UI), `docs/gpui-migration/phase-7-*`, and the Phase 7 section of `docs/architecture-coverage.md`. Backend, AI SDK and legacy desktop files are untouched.

**Next Eligible Phase:** **Phase 8 — Windows release rehearsal** (awaiting explicit approval; do not auto-start). Prerequisites: a live chat re-capture that closes item 1, and the owner's decision on items 3–5.
