# Phase 4 — Transport and First Working Provider List

> **Status:** **`PASS`** (Phase 4 deliverables verified on `05c2c7a` working tree; **Phase 0 remains `OPEN`** under the owner-authorized limited deferral recorded in [phase-0-baseline.md](phase-0-baseline.md#64-authorized-limited-phase-0-deferral-2026-12-14). **Phase 5 has NOT been started.**)  
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md)  
> **Scope:** Phase 4 only — the native transport (`transport/`) that speaks authenticated loopback HTTP/SSE to the Bun sidecar, typed contract validation at the trust boundary, and the first end-to-end flow: `GET /v1/providers/catalog` rendered as a real provider list in the native window. `apps/sidecar`, `packages/ai`, `apps/desktop/src`, and `apps/desktop/src-tauri` are unmodified; the existing desktop app remains the default.

---

## 1. Phase Report Summary (Phase 4)

- **Phase Number & Status:** Phase 4 — **`PASS`**
- **Tested Revision:** `05c2c7a4f197ea5ec2fe8029b51dd24e91e00943d8130702a01f85ee093eb5ef` plus the uncommitted Phase 4 working-tree diff described in §3.
- **Phase 0 Limited Deferral Preserved:** All unresolved Phase 0 items remain explicitly marked **`OPEN`**.
- **Normative Skills, Guides & Dependencies Read in Full:**
  - `.agents/skills/gpui-kit-design-guides/SKILL.md` & `references/design-guides.md`
  - `.agents/skills/gpui-kit/SKILL.md`, `references/coding-guides.md`, `references/conventions.md`, `references/recipes.md`, `references/usage.md`, `references/gpui/test.md`
  - `rust-module-layout`, `rust-style-clippy`, `rust-testing`, `rust-code-review`, `rust-cargo-build`, `rust-dependencies`, `rust-stable`, `rust-http-client`, `rust-concurrency`, `rust-api-design`
  - Legacy reference: `apps/desktop/src/transport/sidecar-client.ts`, `apps/desktop/src/contracts/sidecar.ts`, `apps/desktop/src/contracts/connections.ts`
  - Sidecar reference: `apps/sidecar/src/provider-routes.ts`, `apps/sidecar/src/gateway/contracts.ts`, `apps/sidecar/src/gateway/catalog-service.ts`, `apps/sidecar/src/http.ts`, `apps/sidecar/src/server.ts`, `apps/sidecar/src/sse.ts`
  - Pinned crate sources: `gpui-kit 1.0.0`, `gpui-component 1.0.0` (`scroll::ScrollableElement`, `spinner::Spinner`), `gpui 0.3.0`

---

## 2. Transport & Contract Decisions

- **One transport module owns every sidecar request.** `apps/desktop/native/src/transport/mod.rs` resolves the connection, attaches `Authorization: Bearer <token>`, sends HTTP/1.1 over loopback TCP, and parses the response into typed contracts. Feature views never see raw HTTP and never hold the session token.
- **Connection provider seam.** `ConnectionProvider` is a trait (`current_connection() -> Result<SidecarConnection, TypedError>`); `HostRuntime` implements it from a cached snapshot kept in step by its existing watch loop, so the transport resolves the live token with a plain lock read and never blocks the UI thread on the Tokio runtime. Tests inject their own provider.
- **Stale-token retry.** A `401` on a read triggers exactly one retry against a freshly resolved connection (a restarted sidecar issues a new token). A `401` that persists is surfaced as a typed `Http` error with status `401`.
- **Write-outcome safety.** The transport exposes only `GET` reads in Phase 4; connection mutations (Phase 5) will not auto-replay an unknown outcome. The retry path is explicitly limited to reads.
- **Validation once at ingress.** `validate_provider_catalog` mirrors the legacy `parseProviderCatalog`: id must match `^[a-z0-9_-]{1,64}$`, display name non-empty, kind one of `builtin`/`custom`, `configured` boolean. Invalid payloads become a typed `InvalidPayload` error before the UI sees them.
- **Error mapping.** `TransportErrorCode::{NotRunning, Network, Http, InvalidPayload, Timeout}` with a sanitized, secret-free message (`sanitize_detail`). The UI renders one short sentence per code.
- **SSE parser is pure and incremental.** `transport/sse.rs` buffers bytes, decodes only complete UTF-8 sequences (a multi-byte character split across chunks is handled), emits one event per complete frame, tolerates `\n\n` and `\r\n\r\n`, ignores malformed frames, flushes a trailing frame without a final separator, and stops emitting after a terminal frame (`[DONE]` or `done`/`end`/`close`) so a late event can never reach the UI.
- **Revision guard.** `ProvidersView` carries a monotonic request revision; a response whose revision is stale is dropped, so a late answer from an earlier request cannot overwrite the current list.
- **Scroll ownership.** The provider list is wrapped in one `overflow_y_scrollbar()` owner with a bounded height; the list identity lives on the child inside it (the scroll wrapper assigns its own element id). This fixed a real defect found in the first real-window run, where 41 providers rendered 1894 px tall in a 700 px window with no scroll owner.

---

## 3. Changed & Created Files (Phase 4 Only)

- `apps/desktop/native/src/transport/mod.rs` — `ConnectionProvider`, `TransportError`/`TransportErrorCode`, `get_json`, `fetch_provider_catalog`, `validate_provider_catalog`, HTTP/1.1 send + parse.
- `apps/desktop/native/src/transport/sse.rs` — `SseParser`, `SseEvent`, `parse_error_event`.
- `apps/desktop/native/src/contracts/mod.rs` — added `ProviderCatalogEntry`, `ProviderCatalogResponse`, `SidecarErrorResponse`, `SidecarErrorDetail`, `SidecarSseError`.
- `apps/desktop/native/src/platform/host.rs` — cached `SidecarConnection` snapshot, `current_connection()`, `ConnectionProvider` impl, `fetch_provider_catalog()` on the host runtime.
- `apps/desktop/native/src/features/providers/mod.rs` — `CatalogSource`, `CatalogState`, `ProvidersView` (idle/loading/loaded/empty/failed + retry, revision guard, accessible list/listitem roles, scroll owner).
- `apps/desktop/native/src/features/mod.rs` — registered `providers`.
- `apps/desktop/native/src/features/workspace/mod.rs` — mounts `ProvidersView` in Settings.
- `apps/desktop/native/src/lib.rs` — registered `transport`.
- `apps/desktop/native/tests/transport.rs` — `16` transport/SSE contract tests.
- `apps/desktop/native/tests/providers_ui.rs` — `6` provider-list UI integration tests.
- `docs/gpui-migration/phase-4-report.md` — this report.
- `docs/gpui-migration/evidence/phase-4-providers.png`, `phase-4-providers-scroll.png`, `phase-4-scrolled.png` — real-window screenshots.
- `docs/architecture-coverage.md` — appended Phase 4 record.

**Not modified:** `apps/sidecar/**`, `packages/ai/**`, `apps/desktop/src/**`, `apps/desktop/src-tauri/**`, `scripts/**`, `package.json`, `skills-lock.json`.

---

## 4. Verification Evidence (Executed on `2026-12-15`)

| Gate / Suite | Command | Exit | Observed Result | Status |
|---|---|---:|---|---|
| Format check | `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check` | `0` | clean | **PASS** |
| Clippy (deny warnings) | `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings` | `0` | `0` warnings | **PASS** |
| Transport + SSE tests | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test transport` | `0` | `16 passed; 0 failed` | **PASS** |
| Provider list UI tests | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test providers_ui` | `0` | `6 passed; 0 failed` | **PASS** |
| Full native suite | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked` | `0` | see §5 | **PASS** |

### Transport contract tests (`tests/transport.rs`, `16/16`)

| Test | Proves |
|---|---|
| `fetches_and_validates_a_provider_catalog` | Real loopback listener → parsed, validated provider list. |
| `rejects_an_invalid_provider_catalog_payload` | Bad id, empty display name, unknown kind → `InvalidPayload`. |
| `maps_a_401_into_a_typed_http_error_without_leaking_the_token` | `401` → `Http` + status `401`; message never contains the token. |
| `retries_once_against_a_fresh_connection_after_a_stale_401` | Stale `401` retries once with the new token; succeeds. |
| `reports_not_running_when_no_connection_is_available` | No connection → `NotRunning`. |
| `reports_a_network_failure_when_the_sidecar_is_gone` | Closed port → `Network`. |
| `reports_an_invalid_payload_when_the_body_is_not_json` | Non-JSON body → `InvalidPayload`. |
| `times_out_when_the_sidecar_never_answers` | Silent listener → `Timeout`. |
| `parses_split_sse_frames_across_chunk_boundaries` | Frame split across two chunks emits once, complete. |
| `decodes_a_multibyte_character_split_across_chunks` | `é` split across chunks decodes correctly. |
| `ignores_malformed_frames_and_keeps_parsing` | A data-less frame is skipped; parsing continues. |
| `stops_emitting_after_a_terminal_frame` | Late event after `[DONE]` is dropped. |
| `flushes_a_trailing_frame_without_a_final_separator` | A last frame without a blank line is flushed. |
| `parses_an_error_frame_into_the_typed_contract` | `event: error` → typed `SidecarSseError`. |
| `a_malformed_error_frame_still_yields_an_error` | Malformed error frame still reports an error. |
| `a_provider_entry_round_trips_through_the_contract` | camelCase contract round-trips. |

### Provider list UI tests (`tests/providers_ui.rs`, `6/6`)

| Test | Proves |
|---|---|
| `shows_an_idle_state_before_loading` | Idle state before any request. |
| `loads_and_displays_the_provider_list` | Load → list rendered, idle gone, count `2`. |
| `shows_an_empty_state_when_no_providers_exist` | Empty payload → empty state, no list. |
| `shows_a_failure_and_recovers_on_retry` | Failure → error state; Retry → list. |
| `reports_a_failure_when_no_source_is_available` | No source → `Failed`. |
| `a_long_provider_list_is_bounded_and_scrolls_to_a_later_row` | 40 providers: content extends past the window, is clipped by the scroll owner, and wheel input moves a later row. |

### Real Windows window against the real sidecar (GPUI Kit driver)

Mock Bifrost gateway (`docs/gpui-migration/evidence/mock-bifrost.ts`) on an ephemeral loopback port; real Bun sidecar launched by the native host with `BIFROST_MANAGEMENT_URL/USERNAME/PASSWORD`; `openagent-native.exe` driven with `GPUI_KIT_DRIVER=stdin`, `GPUI_KIT_DRIVER_SIZE=1000x700`:

- `windows` → real window opened (`1000×700`).
- `click label:Settings` → `click label:'Load providers'` → `find role:list` → `count:1`, `role:"list"`, `label:"Providers"`.
- `find label:'Anthropic: Not configured'` → `count:1`; `find role:listitem` → `count:41` — 41 providers from the real sidecar catalog.
- `find label:'OpenAI: Configured'` → `count:1` — the gateway-configured provider is marked configured, the rest not.
- `screenshot` → `docs/gpui-migration/evidence/phase-4-providers.png` (list clipped at the window edge, About pinned below) and `phase-4-scrolled.png`.
- `quit` → clean exit.

**Backend diff:** none — `apps/sidecar`, `packages/ai`, and the legacy desktop are untouched.

---

## 5. Full Native Suite

`cargo test --manifest-path apps/desktop/native/Cargo.toml --locked` after a clean rebuild: **50 passed, 0 failed**.

- `tests/ui.rs` — `9 passed`
- `tests/transport.rs` — `16 passed`
- `tests/providers_ui.rs` — `6 passed`
- `tests/platform.rs` — `12 passed`
- `tests/lifecycle.rs` — `6 passed`
- lib unit tests — `1 passed`; bin unit tests — `0`

---

## 6. Design & Coding Checklist Review

- **Task clear?** Settings shows Runtime, then Providers with a visible Refresh and a Load providers action; each row shows the provider name and its configured state.
- **Actions keep their promise?** Load/Refresh requests the catalog; Retry re-requests after failure; a stale response never overwrites a newer one.
- **States represented?** Idle, loading (spinner), loaded, empty (with Retry), failed (with Retry). No dead controls.
- **Accessibility?** The list has `Role::List` + label `Providers`; each row is `Role::ListItem` with an accessible name `"<name>: Configured|Not configured"`; the state is not color-only (the text names it).
- **Layout/overflow owner?** One scroll owner (`overflow_y_scrollbar`) bounds the list; the list identity lives on the child inside it.
- **Theme tokens only?** `cx.theme().muted`, `muted_foreground`, `foreground`, `success`, `danger`, `radius`; rem-based spacing (`px_3`, `py_2`, `gap_2`, `text_sm`). No raw colors or pixel nudges.
- **Tested in a real window?** Yes — driver run + screenshots above.

---

## 7. Remaining Issues, Rollback & Next Eligible Phase

- **Remaining issues:** None blocking Phase 4. Phase 0 `OPEN` items remain `OPEN` under the limited deferral. Provider connect/rotate/disconnect, model catalog/search, and settings redesign are Phase 5 scope.
- **Safe Rollback:** Delete `apps/desktop/native/src/transport/`, `apps/desktop/native/src/features/providers/`, `apps/desktop/native/tests/transport.rs`, `apps/desktop/native/tests/providers_ui.rs`, the Phase 4 additions to `contracts/mod.rs` and `platform/host.rs`, the Phase 4 append in `docs/architecture-coverage.md`, and `docs/gpui-migration/phase-4-report.md` + the `phase-4-*.png` evidence. No legacy, sidecar, AI SDK, or script files were modified. Do **not** run `git reset`/`git clean` — pre-existing uncommitted user changes must be preserved.
- **Next Eligible Phase:** **Phase 5 — Providers, models, settings** (connect/rotate/disconnect, model catalog/search/selection, custom names, settings redesign, first-launch defaults, validated non-secret preferences persistence). **NOT started automatically.** Prerequisites: Phase 4 `PASS` (met); Phase 5 requires reading this report, `apps/desktop/src/features/{providers,settings}`, `apps/desktop/src/platform/appearance*`, and the provider UI tests.
