# Quickstart & Validation Guide

**Feature**: `005-swiss-workbench-ui` | **Date**: 2026-12-08

**Audience**: implementers and reviewers verifying the Swiss Modernist Desktop Workbench UI.

This guide covers (1) offline automated verification, (2) running the desktop app, (3) the manual acceptance pass at the two certified viewports, and (4) browser-preview behavior. It assumes Features 001–004 are implemented and the repository is at the feature branch.

---

## 1. Prerequisites

| Tool | Version | Check |
|---|---|---|
| Bun | 1.4.5 (repo pin) | `bun --version` |
| Node-compatible tooling | via Bun | — |
| Rust toolchain + Tauri prerequisites | stable, per Tauri v2 docs | `cargo --version`, `rustc --version` |
| Windows: WebView2 | current | installed by default on Windows 11 |
| macOS: Xcode command line tools | current | `xcode-select -p` |
| Linux: WebKitGTK + build deps | per Tauri v2 docs | `pkg-config --modversion webkit2gtk-4.1` |

No provider keys are needed for any automated check. Manual streaming requires one connected provider (API key or OAuth), but the UI-only pass can use mocked/no-provider states.

---

## 2. Offline Automated Verification

Run from the repository root unless noted. All checks must pass with no live network access to providers.

```bash
# 1. Install workspace dependencies (first run only)
bun install

# 2. Frontend typecheck
bun run --cwd apps/desktop typecheck

# 3. Repository lint (includes frontend AI-SDK isolation and Astryx guards)
bun run lint

# 4. Desktop test suite (offline; mocked IPC/HTTP/SSE)
bun run --cwd apps/desktop test

# 5. Production build
bun run --cwd apps/desktop build
```

Expected suites in `apps/desktop/test/`:

| File | Covers |
|---|---|
| `chat-streaming.test.tsx` | Streaming deltas, Stop/`Esc`, usage, structured errors, restart interruption, preview, Error Boundary |
| `chat-session.test.tsx` | App-level session preservation, multi-turn payload, abort, reset, unmount cleanup, hidden-stream reattachment |
| `provider-ui.test.tsx` | Roster, alias persistence, save/fetch, key clearing, auth flows, provenance, disconnect, plugins, sidecar tab, preview zero-call |
| `workbench-layout.test.tsx` | Surface exclusivity, exact width tokens, spacing/radius/shadow invariants, no truncation utilities, both viewport presets |

Additional gates (only if the implementation touches the shell, which this plan does not):

```bash
cd apps/desktop/src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

### 2.1 Contract assertions worth running explicitly

```bash
# No AI SDK imports in the desktop frontend
bun run lint

# Confirm no runtime/contract drift
git diff --stat -- packages/ai apps/sidecar apps/desktop/src-tauri
# Expected: empty output
```

### 2.2 Test environment notes

- `test/dom-env.ts` installs `happy-dom`; `test/setup.ts` cleans the DOM after each test.
- Tests mock `SidecarIpcBridge` and `globalThis.fetch`; they must not hit a real sidecar.
- SSE streams are constructed with `ReadableStream` and controlled chunk order.
- `happy-dom` does not compute real layout. Pixel acceptance is manual (§4); automated tests assert the structural and token preconditions.

---

## 3. Run the Desktop App

### 3.1 Tauri desktop (primary target)

```bash
cd apps/desktop
bunx tauri dev
```

The Tauri config starts the Vite dev server at `http://localhost:1420` and opens the desktop window. The default window is `1024×720`; resize it for the certified viewports in §4.

### 3.2 Optional: seed a provider without a real key

Use Settings → Models with the built-in **OpenAI Compatible** or **Anthropic Compatible** provider pointed at a local mock endpoint, or connect a provider through its normal flow. Automated tests already cover the flows without a live key.

### 3.3 Environment reset

- Chat history: in memory only; restarting the app clears it.
- Provider aliases: `localStorage` key `openagent.provider-aliases.v1`. Clear it in the WebView devtools to reset aliases.
- Credentials: stored by the Rust shell in the OS vault. Use `Disconnect` in Settings; do not edit the vault by hand.
- Sidecar state: use **Restart Sidecar** in Settings → Sidecar.

---

## 4. Manual Acceptance Pass

Run the pass twice: once at **1280×720** and once at **1440×900**. Resize the Tauri window to the exact inner content size (account for OS window chrome; use the WebView devtools `window.innerWidth`/`innerHeight` to confirm).

Record `Pass`/`Fail` per item. Any clipped label, horizontal scrollbar, or truncated value is a failure.

### 4.1 Global layout (FR-021–FR-026, SC-001, SC-006)

| # | Check | 1280×720 | 1440×900 |
|---|---|---|---|
| L1 | Chat sidebar measures `232px`; no provider list inside it. | ☐ | ☐ |
| L2 | Top bar measures `48px`; shows toggle, `provider / model`, token count; no Providers button. | ☐ | ☐ |
| L3 | Reading column and composer are centered and ≤ `768px`. | ☐ | ☐ |
| L4 | No horizontal page scrollbar on Chat or Settings. | ☐ | ☐ |
| L5 | Zero visible shadows, gradients, glass effects; corners are sharp (`0–2px`). | ☐ | ☐ |
| L6 | Palette matches: white canvas, `#F6F6F6` panes, `#E4E4E7` hairlines, ink text, Vermilion only on active rail rule / Stop / destructive actions. | ☐ | ☐ |
| L7 | No dark-mode or theme toggle anywhere. | ☐ | ☐ |
| L8 | Monospace is used for provider IDs, base URLs, model IDs, codes, token counts, keycaps. | ☐ | ☐ |
| L9 | All primary labels, input values, provider IDs, and model IDs are fully readable; no ellipsis on content. | ☐ | ☐ |

### 4.2 Chat Workspace (US1, FR-004–FR-009, SC-003)

| # | Check | Result |
|---|---|---|
| C1 | Empty Chat explains the prerequisite and routes to `Settings → Models`; composer is disabled. | ☐ |
| C2 | `+ New Chat` clears messages/draft/usage, aborts a stream, keeps the current model selection. | ☐ |
| C3 | Composer model picker opens **upward**, is searchable, groups by connected provider, marks the active model. | ☐ |
| C4 | Selecting a model updates the `provider / model` chip and subsequent requests target it. | ☐ |
| C5 | `Enter` sends; `Shift+Enter` inserts a newline; IME composition does not send. | ☐ |
| C6 | Response text streams incrementally in order; Markdown is legible; code blocks are monospace and expose Copy. | ☐ |
| C7 | Token usage appears after a finish event that reports it; absent otherwise. | ☐ |
| C8 | `Stop` and `Esc` halt the response within ~1 second; no error banner for user abort. | ☐ |
| C9 | A structured error renders inside the affected assistant message; the app stays usable. | ☐ |
| C10 | Multi-turn: a second prompt includes prior context; no duplicated user turn. | ☐ |

### 4.3 Settings Workbench (US2, FR-010–FR-017, SC-002)

| # | Check | Result |
|---|---|---|
| S1 | `Settings` and `Ctrl+,`/`⌘,` open a full-page Settings; Chat is absent from the layout and accessibility tree; no overlay/backdrop. | ☐ |
| S2 | Rail is `220px`; `Models` uses the two-column layout with inline `Provider` dropdown `Selector` and form grid capped at `640px`. No column collapse at either viewport. | ☐ |
| S3 | Active rail item is marked by a `2px` Vermilion left rule, not a filled dark bar. | ☐ |
| S4 | `Back to Chat` and `Esc` return to Chat; transcript, draft, usage, and any in-flight stream are intact. | ☐ |
| S5 | On entry, the first connected provider is selected; with none connected, the first provider is selected. | ☐ |
| S6 | `Provider Name`, `Base URL`, and (when supported) `API Key` are directly visible without expanding anything. | ☐ |
| S7 | API key is masked; the icon-only reveal toggles visibility; the value clears on submit. | ☐ |
| S8 | Auth switcher offers only supported modes. | ☐ |
| S9 | `Save & Fetch Models` saves, refreshes, shows vault confirmation, and populates Chat's model state without reload. | ☐ |
| S10 | First fetched model is auto-selected only when Chat had no active model. | ☐ |
| S11 | Fetching another provider's models does not steal the active Chat selection. | ☐ |
| S12 | Every model shows a monospace ID and exactly one of `Live`, `Cached`, `Static fallback`. | ☐ |
| S13 | Manual refresh forces discovery; a failure keeps fallback models usable with a warning. | ☐ |
| S14 | `Use in Chat` selects the model and returns to Chat. | ☐ |
| S15 | Disconnect asks for confirmation, removes the credential, clears models, resets status, and Chat no longer targets it. | ☐ |
| S16 | Edit `Provider Name`, restart the app: alias is restored; canonical ID and connection state are unchanged. | ☐ |
| S17 | Clear `Provider Name`: canonical name returns. | ☐ |
| S18 | Corrupt/unavailable alias storage: canonical names appear; provider setup still works. | ☐ |

### 4.4 Authentication (US3, FR-018, SC-005)

| # | Check | Result |
|---|---|---|
| A1 | OAuth PKCE opens an `https:` URL in the system browser, shows progress, and completes without exposing tokens. | ☐ |
| A2 | Device Code shows the user code and verification URL in monospace and polls at the issued interval. | ☐ |
| A3 | `Cancel` cancels any active backend OAuth flow (`POST /v1/providers/:providerId/oauth/cancel`), stops polling, and restores the prior state; no error banner. | ☐ |
| A4 | A provider that was already connected stays connected if OAuth re-auth is cancelled. | ☐ |
| A5 | A failed/expired flow is readable, the provider is not shown connected, and no token is displayed. | ☐ |
| A6 | Navigating away from a flow preserves App-level per-provider polling and returning does not create duplicate polls or duplicate completion updates. | ☐ |

### 4.5 Plugins (US5, FR-019)

| # | Check | Result |
|---|---|---|
| P1 | Empty registry shows an inline registration form. | ☐ |
| P2 | Plugins render in a uniform table: name, monospace ID, kind, auth modes, discovery, state. | ☐ |
| P3 | Valid registration adds the row and the provider appears in the `Models` `Provider` dropdown; duplicate/invalid input shows an inline error. | ☐ |
| P4 | Remove asks for confirmation, unloads, refreshes the table, and removes the provider from Chat availability. | ☐ |
| P5 | No field accepts scripts, code, custom headers, or MCP configuration. | ☐ |

### 4.6 Sidecar (US6, FR-020, FR-027)

| # | Check | Result |
|---|---|---|
| R1 | Diagnostics table shows status text + dot, endpoint, transport, restart count, and last error. | ☐ |
| R2 | `Restart Sidecar` runs once at a time; status/connection refresh; Chat becomes ready without app reload. | ☐ |
| R3 | Restart aborts an active stream while keeping the transcript. | ☐ |
| R4 | Starting/restarting/stopped/error states are readable and actionable. | ☐ |
| R5 | Browser preview: notice shown, native actions disabled, `Browser preview`/`Unavailable` status, zero IPC/HTTP requests (confirm in devtools Network). | ☐ |

### 4.7 Keyboard & accessibility (FR-003, FR-025)

| # | Check | Result |
|---|---|---|
| K1 | `Ctrl+,` / `⌘,` toggles Settings from either surface. | ☐ |
| K2 | `Esc` in Settings returns to Chat; `Esc` in Chat stops an active response; `Esc` idle does nothing. | ☐ |
| K3 | Displayed keycaps match the OS (`Ctrl+,` vs `⌘,`). | ☐ |
| K4 | Focus is visible (`2px` ink outline) on every control; tab order is logical. | ☐ |
| K5 | Surface change moves focus to the new surface; returning restores focus sensibly. | ☐ |
| K6 | Streaming updates are announced without stealing focus; errors use `role="alert"`. | ☐ |
| K7 | Inputs have visible labels; icon-only controls have accessible names. | ☐ |
| K8 | Status is always communicated by text as well as color. | ☐ |

---

## 5. Browser Preview Pass

```bash
cd apps/desktop
bun run dev
# open http://localhost:1420 in a normal browser (no Tauri runtime)
```

| # | Check | Result |
|---|---|---|
| V1 | A clear preview notice is visible; no "Ready" sidecar state is fabricated. | ☐ |
| V2 | Composer and provider mutations are disabled with an explanation. | ☐ |
| V3 | Sidecar tab shows `Browser preview` / `Unavailable`; restart hidden or disabled. | ☐ |
| V4 | Devtools Network shows zero requests to `127.0.0.1` / sidecar; no IPC errors in console. | ☐ |
| V5 | Chat and Settings navigation still work; no crash or uncaught rejection. | ☐ |

---

## 6. Troubleshooting

| Symptom | Likely cause | Action |
|---|---|---|
| Blank window / unstyled components | Astryx CSS entries missing | Ensure `main.tsx` imports `@astryxdesign/core/reset.css` and `@astryxdesign/core/astryx.css`, and wraps in `<Theme mode="light">`. |
| `401` loop | Sidecar restarted and connection is stale | The client refreshes once; if it persists, use `Restart Sidecar` or restart the app. |
| Stream never starts | No usable target, sidecar not `running`, or preview mode | Check the top-bar chip, Sidecar tab, and preview notice. |
| Models empty after save | Discovery failed or zero models | Inspect the inline error/warning; try `Refresh`; fallback models should still appear. |
| Alias not restored | Corrupt/blocked `localStorage` | Canonical names should appear; clear `openagent.provider-aliases.v1` and re-save. |
| OAuth browser does not open | Non-HTTPS or missing IPC bridge | The UI must show an inline error with a selectable HTTPS URL; verify the Tauri runtime. |
| Tests fail on `attempted to import` | Running from the wrong directory | Run `bun run --cwd apps/desktop test` or `cd apps/desktop && bun test`. |
| Layout check fails only in browser | `happy-dom` has no layout engine | Use the Tauri window and the §4 manual pass for pixel acceptance. |

---

## 7. Definition of Done for This Feature

- [ ] `typecheck`, `lint`, `test`, and `build` pass offline.
- [ ] `git diff --stat` shows zero changes under `packages/ai`, `apps/sidecar`, `apps/desktop/src-tauri`.
- [ ] All §4 items pass at both `1280×720` and `1440×900`.
- [ ] §5 preview pass shows zero IPC/HTTP calls.
- [ ] No out-of-scope controls (MCP, history, routing, multi-agent, permissions, dark mode) exist.
- [ ] The configured provider streams a reply in one session with no app or sidecar restart (SC-002).
