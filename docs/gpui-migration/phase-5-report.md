# Phase 5 — GPUI Kit Migration: Providers, Models, Settings

> **Status:** **`PASS`** (Phase 5 deliverables implemented and verified on `05c2c7a` working tree; **Phase 0 remains `OPEN`** under the owner-authorized limited deferral recorded in [phase-0-baseline.md](phase-0-baseline.md#64-authorized-limited-phase-0-deferral-2026-12-14). **Phase 6 has NOT been started.**)
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md)
> **Scope:** Phase 5 only — the provider connection lifecycle (connect, rotate, disconnect, recover), model catalog discovery/display, custom display names, validated non-secret preferences persistence (appearance + provider aliases), and the Settings redesign wiring the catalog and connections panels together. `apps/sidecar`, `packages/ai`, `apps/desktop/src`, and `apps/desktop/src-tauri` are unmodified; the existing desktop app remains the default.

---

## 1. Phase Report Summary (Phase 5)

- **Phase Number & Status:** Phase 5 — **`PASS`**
- **Tested Revision:** `05c2c7a4f197ea5ec2fe8029b51dd24e91e00943d8130702a01f85ee093eb5ef` plus the uncommitted Phase 5 working-tree diff described in §3.
- **Phase 0 Limited Deferral Preserved:** All unresolved Phase 0 items remain explicitly marked **`OPEN`** (never `PASS`).
- **Normative Skills, Guides & Dependencies Read in Full:**
  - `.agents/skills/gpui-kit-design-guides/SKILL.md` & `references/design-guides.md`
  - `.agents/skills/gpui-kit/SKILL.md`, `references/coding-guides.md`, `references/conventions.md`, `references/recipes.md`, `references/usage.md`, `references/gpui/test.md`
  - `rust-module-layout`, `rust-style-clippy`, `rust-testing`, `rust-code-review`, `rust-cargo-build`, `rust-dependencies`, `rust-stable`, `rust-http-client`, `rust-concurrency`, `rust-api-design`
  - Legacy reference: `apps/desktop/src/features/{providers,settings}`, `apps/desktop/src/platform/appearance*`, sidecar `connection-routes.ts`, `connection-service.ts`, `connection-schemas.ts`
  - Pinned crate sources: `gpui-kit = "=1.0.0"`, `gpui 0.3.0`

---

## 2. Provider, Model & Settings Decisions

- **Connection lifecycle state machine.** `features/providers/connections.rs` owns one in-flight write at a time (`ConnectionsState.busy`). A write is never replayed automatically: when the outcome is unknown the UI tells the user to reload before retrying. The API key lives only in the transient masked `InputState` and is cleared on submit **and** cancel (`clear_key`), so no secret survives in view state. Operations: list, connect, rotate, disconnect, recover, models.
- **`ConnectionActions` seam.** A trait (`list_connections`, `connect`, `rotate`, `disconnect`, `recover`, `models`) implemented by `Arc<HostRuntime>` over the Tokio runtime; tests inject a deterministic `ScriptedActions`. Each operation returns a `oneshot::Receiver` so the GPUI thread never blocks on I/O.
- **Models discovery.** `GET /v1/provider-connections/{id}/models` (cache) and `POST .../models/refresh` (remote) via `transport::fetch_models`. Results render as an accessible `Role::List` of `Role::ListItem` rows, with a Refresh action.
- **Validated non-secret preferences.** `platform/preferences.rs` persists only `appearance` (Light/Dark/System) and `provider_aliases` (provider id → user-chosen display alias). No credential, token, or connection detail is stored. A corrupt or unreadable file falls back to defaults; a failed write is reported to the UI as a warning. Aliases are validated on load (`is_valid_provider_id` / `is_valid_alias`) and trimmed.
- **First-launch defaults.** `AppearanceMode::System` is the default (GPUI Kit default theme), no legacy `localStorage` is read/migrated/cleared. The shell opens with GPUI Kit defaults; user changes to theme and aliases are saved atomically (temp file + rename).
- **Busy / error / recovery states.** Every mutating action disables controls while `is_busy()`, surfaces a single secret-free sentence via `describe_connection_error`, and reloads the connection list after each write so the list reflects confirmed state. The `recovery-required` status offers a Recover action.
- **No secrets in UI or logs.** `ConnectionInput.api_key` is borrowed for the request only and never stored in a contract that outlives the call. `ProviderConnection` exposes no credential/key name/token. `TransportError` messages are sanitized via `sanitize_detail`. Screenshots/fixtures never contain raw keys (masked input).
- **OAuth/device flows stay sidecar-owned.** The native UI never initiates OAuth; provider auth flows remain the sidecar's responsibility, matching the legacy boundary.

