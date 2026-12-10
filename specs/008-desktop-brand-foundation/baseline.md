# Streaming responsiveness baseline

**Gate status: WAIVED BY OWNER (2026-12-09) — replaced with an absolute ceiling.** The owner directed implementation to proceed without a native `p95` baseline, because the measurement requires an elevated profiling session that was not available and the delivered desktop still rendered the superseded Swiss interface. Recorded deviation: the relative comparison `candidate p95 ≤ baseline p95 × 1.10` cannot be evaluated without a baseline, so the release gate reduces to the absolute `candidate p95 ≤ 100 ms` plus the unchanged functional invariants (zero dropped or reordered keystrokes, zero UI freezes, uninterrupted completion to the terminal event).

**Residual obligation (still open):** the elevated capture in [apps/desktop/test/perf](../../apps/desktop/test/perf/README.md) must still be run against the delivered release candidate (`-Phase candidate`) and its measured `p95` recorded below before this feature is called complete. Until that run exists the performance criterion is **unmeasured, not passed**.

**Capture approach decided (2026-12-09):** temporary elevated capture script, not a permanent Windows security-policy change.

**Baseline source revision inspected (2026-12-09):** `a2722248738f7847e7d3a3058ea8bfa71448801e02d1d4010e6b5ca7658da2fa`

**Preserved performance budget:**
- Release ceiling: `candidate p95 ≤ min(100 ms, baseline p95 × 1.10)`
- Functional & smoothness invariants during the measured workload: zero dropped or reordered keystrokes, zero UI freezes, and uninterrupted completion of the active stream to its expected terminal event.

## Why existing artifacts cannot supply a baseline

- The [existing fixture](../../apps/desktop/test/chat-session.test.tsx) injects a ready native bridge and controlled stream into `App`, but its [test renderer](../../apps/desktop/test/dom-env.ts) runs on `happy-dom`, which has no WebView2/compositor layout or frame presentation clock.
- The [browser preview](../../.agents/skills/verify-openagent/features/desktop-workbench-preview.md) intentionally disables the composer and makes no live or sidecar-backed streaming calls.
- Static HTML captures (`settings-1280x720.png`, `settings-1440x900.png`, and the invalidated prior chat captures) and [preview.html](preview.html) provide visual layout reference only and do not establish native runtime performance.
- DOM mutation timestamps, React render callbacks, synthetic `dispatchEvent` completion, or `requestAnimationFrame` timestamps alone cannot prove compositor frame presentation.

## Observed Windows profiling permission blocker and host gaps (2026-12-09)

During planning-phase verification on the Windows host:

1. **Windows profiling policy blocker (`0xc5585011`):** `OpenInputDesktop` succeeded and a foreground desktop window was available, and Windows Performance Recorder (`wpr.exe`) was present with no active recording. However, starting the GPU presentation profile failed with Windows error `0xc5585011` (*"failed to enable the policy to profile system performance"*). Without system profiling / ETW kernel and GPU presentation privileges (`SeSystemProfilePrivilege`), compositor frame presentation events cannot be captured by WPR on this session.
2. **Missing capture & automation tooling on `PATH`:** No `PresentMon`, Edge WebDriver (`msedgedriver`), or Tauri WebDriver (`tauri-driver`) binary was present on `PATH`.
3. **Debug-only native build:** `apps/desktop/src-tauri/target` contained debug build output only, not a production release binary matching release optimization and WebView2 behavior.
4. **Unwired production-native deterministic fixture entry:** The Tauri shell in [apps/desktop/src-tauri/src/supervisor.rs](../../apps/desktop/src-tauri/src/supervisor.rs) supports `OPENAGENT_SIDECAR_ENTRY` to launch an alternate sidecar entrypoint, and the composer requires a ready sidecar runtime and selected model target, but no deterministic fixture sidecar entrypoint has yet been wired to drive the 1,000-delta streaming + 100-keystroke workload against a production native window.

## Deterministic fixture sidecar contract (`OPENAGENT_SIDECAR_ENTRY`)

**Implementation setup check (2026-12-09):** The desktop source and native configuration at `866a590ab27461563b52aace89170f9c75e28c7b6c35e1d2404b789015c22426` built successfully with `bun run --cwd apps/desktop build` and `bunx --no-install tauri build --no-bundle` from `apps/desktop`. The optimized executable is `apps/desktop/src-tauri/target/release/openagent-desktop.exe`. The frontend produced a Vite chunk-size warning.

The [fixture](../../apps/desktop/test/fixtures/perf-baseline-sidecar.ts) passed its [process-level contract test](../../apps/desktop/test/perf-baseline-sidecar.test.ts), covering the handshake, loopback endpoints, authenticated CORS requests, and 1,000 ordered deltas with a terminal finish. Like the production sidecar, the fixture handles allowed CORS preflights before checking the Bearer token on endpoint requests.

`wpr -start GPU` returned `0xc5585011` both in the sandbox and in the approved unsandboxed process. The sandbox token did not list `SeSystemProfilePrivilege`. Native capture is still blocked at T004. T005 has no raw trace, measured `p95`, or release ceiling.

The test-only fixture entrypoint `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` (`T002`) MUST implement the exact process handshake, authentication, Origin/CORS, and HTTP/SSE contracts required by [supervisor.rs](../../apps/desktop/src-tauri/src/supervisor.rs), [server.ts](../../apps/sidecar/src/server.ts), [sidecar-client.ts](../../apps/desktop/src/transport/sidecar-client.ts), and [sidecar.ts](../../apps/desktop/src/types/sidecar.ts):

1. **Launch & Stdout Handshake:**
   - Invoked by `SidecarSupervisor` as `bun run <OPENAGENT_SIDECAR_ENTRY>` with `OPENAGENT_SIDECAR_TOKEN` set in the child environment.
   - Bind strictly to `127.0.0.1:0` (OS-allocated ephemeral port) and emit exactly one JSON line to `stdout`: `{"type":"ready","host":"127.0.0.1","port":<boundPort>}`.
   - Handle `SIGINT` and `SIGTERM` by closing the server and exiting `0` cleanly.
2. **Authentication & Origin/CORS Enforcement:**
   - Enforce `Authorization: Bearer <OPENAGENT_SIDECAR_TOKEN>` on every HTTP request (`401` `{"error":{"code":"UNAUTHORIZED","message":"Missing or invalid session token"}}` otherwise).
   - Allow Tauri/localhost `Origin` headers (`tauri://localhost`, `http://tauri.localhost`, `https://tauri.localhost`, `http://localhost[:port]`, `http://127.0.0.1[:port]`), reject unknown origins with `403` `FORBIDDEN_ORIGIN`, and respond `204` to `OPTIONS` preflight with `Access-Control-Allow-Methods: GET, POST, DELETE, OPTIONS` and `Access-Control-Allow-Headers: Authorization, Content-Type`.
3. **Required Loopback Endpoints & Payloads:**
   - `GET /health` → `200` `{"status":"ok","port":<boundPort>,"uptimeMs":<number>}` (required by `probe_health` in `supervisor.rs`).
   - `GET /v1/providers` → `200` `{"providers":[...]}` containing one synthetic connected `ProviderSummary` (`providerId: "fixture"`, `name: "Fixture"`, `source: "builtin"`, `authMode: "apiKey"`, `supportedAuthModes: ["apiKey"]`, `status: "connected"`, `defaultModel: "fixture-stream-1k"`, zero real secrets).
   - `GET /v1/providers/fixture/models` → `200` `DiscoveredModelCatalog` (`{"providerId":"fixture","models":[{"id":"fixture-stream-1k","name":"Fixture Stream 1K","provider":"fixture","kind":"language"}],"fetchedAt":<epochMs>,"source":"static-fallback"}`) because `App.tsx` automatically fetches the model catalog for every connected provider.
   - `POST /v1/chat/stream` → accepts `ChatStreamRequest` (`{ provider, model, prompt | messages }`), responds `200` (`Content-Type: text/event-stream; charset=utf-8`, `Cache-Control: no-cache`), and emits SSE blocks (`data: <json>\n\n`): `text-start` (`id`), exactly **1,000** numbered `text-delta` frames paced at **16 ms** intervals, `text-end`, and terminal `finish` (`{"type":"finish","finish":{"reason":"stop"},"usage":{"inputTokens":1,"outputTokens":1000,"totalTokens":1001}}`). Respect `request.signal` abort immediately.
   - `GET /v1/plugins` → `200` `{"plugins":[]}` (safe baseline response if plugins view is inspected).

## Native viewport & DPI consistency protocol

- On the unmodified baseline revision, [tauri.conf.json](../../apps/desktop/src-tauri/tauri.conf.json) launches the `"main"` window at default `"width": 1024, "height": 720`. **Do not modify `tauri.conf.json` before capturing the baseline.**
- Instead, the external baseline harness MUST resize and verify the running `"main"` window externally (via Windows `SetWindowPos` / `AdjustWindowRectExForDpi` or UIAutomation/WebDriver) so that the **WebView2 client content viewport** measures **`1280 × 720` logical CSS pixels** (`window.innerWidth === 1280 && window.innerHeight === 720`) before sending input or starting the 1,000-delta stream.
- Distinguish and record **both**:
  1. **Native outer window bounds** (physical pixels including OS title bar and non-client borders).
  2. **WebView2 client content dimensions** (`1280 × 720` CSS px; plus physical pixel dimensions).
  3. **OS DPI scaling factor** (e.g., `100%` / `devicePixelRatio: 1` or `125%` / `1.25`), display refresh rate, and Windows power mode.
- The release-candidate capture (`T028`) MUST reproduce the exact same outer/WebView content dimensions (`1280 × 720` CSS px), DPI scaling factor, display refresh rate, power mode, build profile, and fixture workload as the pre-implementation baseline (`T005`).

## Requirements for resolving the blocker (mandatory pre-implementation task)

Before any production UI code is changed, execute and record this blocking pre-implementation task against the **unmodified** baseline revision:

1. **Resolve Windows profiling permissions (approach decided: temporary elevation):**
   - Run the baseline capture from an **elevated Administrator PowerShell**, granting `SeSystemProfilePrivilege` to that session only. Do **not** change permanent User Rights Assignment. Verified by [capture-native-baseline.ps1](../../apps/desktop/test/perf/capture-native-baseline.ps1), which probes `wpr -start GPU` / `wpr -cancel` and aborts with exit `3` if the policy still refuses.
   - GPU presentation timing comes from the Windows GPU/DWM ETW providers dumped with `tracerpt`. PresentMon, WebDriver and `tauri-driver` are not required.
   - In-app timing (DOM mutation, React render, `requestAnimationFrame`, `dispatchEvent`) is rejected as presentation proof; the analyzer reports `UNVALIDATED` and emits no `p95` when no present events exist.
2. **Prepare a production native build on the unmodified baseline:**
   - Build the frontend (`bun run --cwd apps/desktop build`) and a release-profile Tauri v2 desktop binary (`apps/desktop/src-tauri`) on the unmodified baseline commit.
   - Record device model, CPU/GPU, Windows OS version/build, WebView2 runtime version, display refresh rate, OS DPI scaling (`devicePixelRatio`), Windows power mode, native outer window bounds, WebView2 inner viewport (`1280 × 720` CSS px), build flags, and commit SHA.
3. **Wire the isolated deterministic fixture sidecar (`OPENAGENT_SIDECAR_ENTRY`):**
   - Launch the production native binary with `OPENAGENT_SIDECAR_ENTRY` pointing to `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` (zero real credentials).
   - Confirm `/health`, `/v1/providers`, and `/v1/providers/fixture/models` settle so the composer is enabled, then externally size the window to WebView2 `1280 × 720` CSS px in the foreground.
   - Trigger the 1,000-delta stream at 16 ms intervals followed by the terminal `finish` event.
4. **Execute the 100-keystroke clock-correlated trace:**
   - Keep the composer textarea focused throughout.
   - Starting at delta 10, inject **100 real OS-level keyboard inputs** (1 lowercase ASCII character every 10th delta).
   - Capture raw OS input event timestamps and compositor-presented frame timestamps on the shared clock. For each of the 100 characters, measure latency from its OS input timestamp to the first compositor-presented frame displaying that character.
5. **Validate and record the baseline metrics:**
   - Sort the 100 measured latencies and record `p50`, `p95`, `max`, and the exact release ceiling `min(100 ms, baseline p95 × 1.10)`.
   - Verify and store evidence showing:
     - All 100 typed characters appeared in exact order in the observed draft text.
     - Zero UI freezes occurred in the input/frame trace.
     - All 1,000 deltas arrived in order and the stream reached its expected terminal event without interruption.
     - Raw trace file path/archive, fixture identifier, and input schedule are linked here.
   - If any observation is missing or errored, the run remains **incomplete/blocked** and production UI edits remain prohibited.

## Capture harness (prepared 2026-12-09)

Auditable harness: [apps/desktop/test/perf](../../apps/desktop/test/perf/README.md). Elevation is used for the profiling operations only; Windows security policy is not modified.

| Piece | Path |
|---|---|
| Procedure, dependencies, cleanup | `apps/desktop/test/perf/README.md` |
| Orchestrator (needs Administrator) | `apps/desktop/test/perf/capture-native-baseline.ps1` |
| Workload definition | `apps/desktop/test/perf/scenario.json` |
| Correlator + percentile calculator | `apps/desktop/test/perf/analyze-present-trace.mjs` |
| Analyzer self-tests | `apps/desktop/test/perf-analyzer.test.ts` (2 passing) |
| Deterministic sidecar + integrity journal | `apps/desktop/test/fixtures/perf-baseline-sidecar.ts` (passing) |

Exact command, from an Administrator PowerShell at the repository root:

```powershell
Start-Process powershell -Verb RunAs
Set-Location 'C:\Users\bharg\OneDrive\Desktop\openagent'
.\apps\desktop\test\perf\capture-native-baseline.ps1 -Phase baseline
```

Artifacts land in `apps/desktop/test/perf/artifacts/baseline-<UTC>/` (`capture.etl`, `trace.csv`, `input-events.jsonl`, `fixture-events.jsonl`, `clock-anchor.json`, `environment.json`, `window.json`, `result.json`).

## Measured baseline (NOT YET CAPTURED)

| Metric | Value |
|---|---|
| `p50` | *pending elevated run* |
| `p95` | *pending elevated run* |
| `max` | *pending elevated run* |
| Release ceiling `min(100 ms, p95 × 1.10)` | *pending elevated run* |
| Typed order verified | *pending* |
| Stream terminal reached | *pending* |
| UI freezes | *pending* |
| Artifact directory | *pending* |

Do not populate this table except from a `result.json` with `"verdict": "VALIDATED"`.

## Post-implementation release comparison rule

Once implementation is complete, repeat the exact same capture protocol on the release candidate (same device, OS/WebView2, DPI scaling, display mode, `1280 × 720` WebView2 client viewport, release build configuration, and 1,000-update + 100-keystroke workload). Both limits must pass:

- `candidate p95 ≤ 1.10 × baseline p95`
- `candidate p95 ≤ 100 ms`
- Zero dropped/reordered keystrokes, zero UI freezes, and uninterrupted expected terminal completion.
