# Phase 4 — Final Authenticated Live Integration and Desktop QA Report

- **Date:** 2026-12-29
- **Workspace:** `D:\craft\code-desktop` (branch `main`, HEAD `a9b38db`, single worktree, pre-existing dirty tree preserved)
- **Mode:** Strictly read-only QA against application source, tests, dependencies, migrations, Docker, Bifrost, and real user data (zero source/test/config edits performed during QA).
- **Execution Mode Default:** **`ExecutionMode::Unified`** (`crates/openagent-runtime/src/gateway/handle.rs:35-41`); `OPENAGENT_EXECUTION_MODE` genuinely unset (`OUTER_ENV_IS_NULL=True`).
- **Accepted Baseline Prior to QA:** 29 tasks, R1–R10 remediation, 8/8 re-reviews `PASS`, 4/4 cutover reviews `PASS`, 1,111 workspace tests passed / 0 failed / 2 ignored, Audit F `PASS`.

---

## 1. Executive Verdict

# **Final Verdict: `PASS WITH DOCUMENTED LIMITATIONS`**

All **8 independent QA tracks (A–H)** completed with **0 Critical** and **0 Important** production-code defects found. Both existing authenticated live Bifrost tests (`OPENAGENT_LIVE_GATEWAY=1` and `OPENAGENT_LIVE_BIFROST_SMOKE=1`) **passed individually** against loopback `http://127.0.0.1:8080/v1`, negative auth returned `401`/`401`, `188` models were discovered, and temporary credential env vars were cleared immediately afterward. The freshly rebuilt desktop binary (`target\debug\openagent.exe`) launched in an isolated `APPDATA` with `OPENAGENT_EXECUTION_MODE` unset, verified **Light** and **Dark** themes, live theme toggle, `Settings / General`, `Settings / Providers & Models`, `Settings / Plugins & MCP`, narrow `960x640` layout, clean `WM_CLOSE` exit (`EXIT 0`), zero orphan processes, and byte-for-byte untouched real `%APPDATA%\openagent`.

**Why `PASS WITH DOCUMENTED LIMITATIONS` (not bare `PASS`):**
1. Live Bifrost smoke tests exercise loopback OpenAI-compat routes only, force `ExecutionMode::Unified` explicitly, forbid tool calls (`PermissionMode::Plan`), and invoke `handle.inner.client.complete(...)` directly rather than `spawn_subagent`. Live tool-call execution, multi-API live routes, and direct vendor-native BYOK (Phase 8) remain unverified live.
2. Interactive desktop chat/tool-approval/stop/session-reload/checkpoint flows were **not** driven live against Bifrost inside the isolated GUI to avoid writing real credentials into the shared Windows Credential Manager (`SecretStore`).
3. Non-blocking test/doc/UX/hardening items were discovered read-only (§21) and left un-edited per strict QA scope.

---

## 2. Environment and Isolation Evidence

- **OS / Display:** Windows 11 (`x86_64`, `1920x1080` screen at 125% DPI).
- **Tooling:** `cua-driver 0.73.1` (`health_report`: `overall = ok`, UIA + D3D11/WGC passing). Note: `gstack` bash helper scripts remain unavailable on Windows (degraded mode disclosed).
- **Loopback Bifrost container:** `openagent-bifrost` (`Up 48 minutes (healthy)`, `0.0.0.0:8080->8080/tcp`), config untouched (`APP_DIR`, `APP_HOST`, `APP_PORT`, `GOGC`, `GOMEMLIMIT`, `LOG_LEVEL`, `LOG_STYLE`, `PATH`). `/health` = `200`, `/healthz` = `200`, `/v1/models` (no key) = `401`, `/v1/models` (invalid key) = `401`.
- **Isolated desktop environment:**
  - `APPDATA` = `C:\Users\bharg\.gemini\antigravity\brain\c40eb63c-a3c8-4b7b-873e-1f8e74f4ac4f\scratch\qa-appdata`
  - Disposable workspace = `...\scratch\qa-workspace` (`README.md`, `sample.txt`)
  - `OPENAGENT_EXECUTION_MODE` genuinely unset
  - Real `%APPDATA%\openagent` metadata verified **identical** before and after (`store.json` `386714` `26-12-2026 03:30:14`, `openagent.sqlite` `61440` `24-12-2026 17:45:45`, zero files created/modified/deleted).
- **Credential handling:** `BIFROST_VIRTUAL_KEY` read from local `.env` in process memory strictly after verifying `http://127.0.0.1:8080/v1` loopback; zero credential values printed or saved; output scrubbed defensively; all temporary env vars cleared in `finally` (`ENV_CLEARED_FINAL=True`).

---

## 3. Default `Unified` Execution Verification (`Track A`)

- `ExecutionMode::default() == ExecutionMode::Unified` (`gateway/handle.rs:35-41`); `from_env_value` maps `"legacy"` -> `Legacy`, `"unified"` / `None` / empty / invalid -> `Unified` (`handle.rs:49-55`).
- Desktop bootstrap reads `from_env()` once at startup into immutable `GatewayRuntimeHandle` (`bootstrap.rs:47-56`); `turn.rs:480-483` resolves via `map_or_else(ExecutionMode::default, ...)`, eliminating hidden `Legacy` fallbacks.
- Missing `gateway_handle` fails closed with zero HTTP traffic (`unified.rs:80-91`, `subagent/runner.rs:79-97`).
- `Audit F` re-run with `OPENAGENT_EXECUTION_MODE` unset: **`AUDITF_EXIT=0` (2/2 passed)** verifying wire `store: false` on Responses, `read_artifact` advertisement, SQLite `AttemptState::Confirmed`, non-streaming `stream: false`, denial without execution, and subagent `stream: false`.
- Explicit `OPENAGENT_EXECUTION_MODE=legacy` rollback re-run: **`LEGACY_ENV_EXIT=0` (1/1 passed, 8/8 safety invariants)**.
- **Honest gap noted:** `audit_f.rs:263` comment mentions `"policy revocation"` while testing `PermissionDecision::Deny` only; `af-subagent` does not assert `"SUBAGENT_AUDIT_F_OK"` in `reqs[2]`; `MockHttpServer` strips headers/path.

---

## 4. Authenticated Live Bifrost Results (`Track B`)

**Kept strictly separate from ordinary workspace test counts:**

| Check / Test | Env Gate | Route / Model | Outcome | Elapsed | Exit |
| --- | --- | --- | --- | --- | --- |
| Liveness `/health` & `/healthz` | Unauth | `http://127.0.0.1:8080` | `200` / `200` | `<1s` | 0 |
| Missing key `/v1/models` | Unauth | `http://127.0.0.1:8080/v1/models` | **`401 Unauthorized`** | `<1s` | 0 |
| Invalid `x-bf-vk` `/v1/models` | Synthetic invalid | `http://127.0.0.1:8080/v1/models` | **`401 Unauthorized`** | `<1s` | 0 |
| Authenticated model discovery | `.env` `BIFROST_VIRTUAL_KEY` | `http://127.0.0.1:8080/v1/models` | **`188` models discovered** (first: `freepi/deepseek-v4.1-flash`; OpenAI-compat catalog incl. Claude/DeepSeek) | `<1s` | 0 |
| `gateway::tests::client::live::live_bifrost_probe_discover_and_cancel_stream` | `OPENAGENT_LIVE_GATEWAY=1` | OpenAI-compat loopback, auto-selected first chat model | **`ok` (1 passed; 0 failed)** — probe `200`, discover `>0`, live stream cancelled cleanly at `CANCEL_AFTER_EVENTS=2`, clean `runtime.shutdown(5s)` | `19.31s` *(wall `20.32s`)* | **0** |
| `gateway::tests::client::live::live_unified_bifrost_main_and_subagent_smoke` | `OPENAGENT_LIVE_BIFROST_SMOKE=1` | OpenAI-compat loopback, `PermissionMode::Plan`, `ExecutionMode::Unified` | **`ok` (1 passed; 0 failed)** — liveness, discovery, main-agent streaming `run_freehand_turn` (`Finished { ok: true }`), non-streaming `complete` (`DecodedCompletion::Normalized`), clean `handle.shutdown(5s)` | `19.45s` *(wall `20.12s`)* | **0** |

**Explicit scope disclaimer (no overclaiming):**
- Tests live in `crates/openagent-runtime/src/gateway/tests/client/live.rs` and run cleanly with zero credential leakage (`ENV_CLEARED_FINAL=True`).
- They do **NOT** prove live tool-call emission/approval/execution, multi-turn live conversation continuity, live `spawn_subagent` waves, live Anthropic/Responses/Gemini routes, or **vendor-native BYOK** (direct vendor BYOK remains a **Phase 8** gate).

---

## 5. Main-Agent and Subagent End-to-End Results

- **Authenticated live runtime (OpenAI-compat, non-tool):** Main-agent streaming `run_freehand_turn` and non-streaming `complete` verified via `live_unified_bifrost_main_and_subagent_smoke` (`ok`, `19.45s`).
- **Mock integration (all 4 API kinds, tools, waves, budgets, provenance):** `unified_main_turn.rs` (`V1–V5`), `unified_subagent.rs` (`V6–V8`), `gateway_loops.rs` (4-API multi-turn tool loops), `subagent_cas.rs`, and `audit_f.rs` all passed in both `PARALLEL` and `SERIALIZED` runs.

---

## 6. Tool Execution and Permission Verification (`Track C`)

- Source-verified and passing in automated suites: read-only guard (`readonly_guard.rs`), auto-mode safe bash (`permissions.rs`), `HostShellExecutor` via `ProcessService`, two-pass atomic `validate_tool_batch`, duplicate `call.id` rejection across batch + all 4 decoders, 6-field single-use `ApprovalIdentity` (`PendingApprovalSlot`), `PolicyEpochGate` + `register_if_current` across bash/MCP/`PostToolUse`/`OnTurnEnd`/`PlanUpdate`/subagents/waves, parallel subagent waves + shared `RunBudgetLedger`, and `ToolExecutionEligibility::Blocked` gating before execution.
- Durable SQLite `attempts_for_run` + `transcript.json` assertions verified across `V2–V5`, `V8`, `subagent_cas.rs`, `mcp_and_budgets.rs`, `r3_safety.rs`, and `durability_t0_t5*.rs`.
- **Defect found (read-only):** Medium false-green test defect `r3_safety.rs:584` (`imp15_update_plan_revoked_emits_no_plan_update` passes `"step"` instead of `"content"`). Production revocation code in `turn/tool/extensions.rs:78-89,145-160` is verified sound.

---

## 7. MCP Interoperability Evidence (`Track C` & `Track E`)

- Source-verified and passing: framing limits (`4 MiB` message, `32` headers, `8 KiB` header line, depth `64`, `16 MiB` aggregate budget), two-phase `prepare_call` / `dispatch_prepared` with zero `McpSlot` held across SQLite, zero post-dispatch retry, `WorkspaceTrust` gating on stdio spawn & probes, HTTP `Policy::none()` / `retry::never()` / strict response-ID validation, `UNSUPPORTED_IMAGE_PLACEHOLDER` + `HarnessNoticeKind::UnsupportedMedia`, and Legacy MCP safety checks inside `legacy_safety_invariants_gate`.
- Known deferral preserved: `mcp/http.rs` (`HR2-5`) uses blocking `reqwest::blocking::Client` until Phase 6.

---

## 8. Persistence and Migration Verification (`Track D`)

- `MIGRATION_1..3_SQL` verified **byte-for-byte unchanged** vs `HEAD` (`a9b38db`) — first diff hunk is `@@ -95,0 +96,54 @@`.
- `APP_SCHEMA_VERSION = 4`, `preflight_migration_v4` rejects unexpected FKs/triggers, WAL-present corrupt DBs run `integrity_check` before mutating PRAGMAs/DDL (`storage/db/mod.rs:101-130`), `restore_backup` stashes/restores `-wal`/`-shm` sidecars with `retry_windows_rename`, `LocalStore::add_checkpoint` rolls back on `save()` error, and `StoreWriter::write_with` gates all session mutations and checkpoint saves.

---

## 9. Crash Recovery and Transcript Fidelity (`Track D`)

- T0–T5 boundaries, `attempt_records_exec_key_active_uniq` + CAS claim ownership, `PendingReconciliation` cap (`64`, fail-closed overflow lock), `startup.rs` real artifact-ref scanning (`Prepared -> failed_pre_dispatch`, `Dispatched -> outcome_unknown`), no auto-repeat of `Confirmed`/`OutcomeUnknown`, partial batch cancel preserving earlier completed/denied results, `canonical_blocks -> output_blocks -> flat` precedence with explicit diagnostics, and `strip_reasoning_content_from_transcript` outbound-only stripping all verified.
- Zero runtime callers of retired `revert_from_backup`.

---

## 10. Compaction and Artifact Retrieval (`Track D` & `Track C`)

- Main-agent proactive (`0.82` ratio, excluding base64 images, subtracting system/tool/output/reasoning overheads, never mutating durable `transcript.json`) and main+subagent reactive compaction (`compact_for_overflow_retry`, shrink check, `!already_compacted` guard) verified. *(Gap noted: subagents do not run proactive compaction — bounded by `SUBAGENT_MAX_TURNS`/`SUBAGENT_MAX_TOKENS`.)*
- `READ_ARTIFACT_LIVE_ENABLED = true`, `16 KiB` head + `16 KiB` tail (`32 KiB` total) deterministic excerpts, live `read_artifact` advertising/dispatch (`registry.rs`, `batch.rs`, `extensions.rs`), Audit C artifact-before-T4-before-T5 spill in `bash.rs`/`mcp_call.rs`, SHA-256 verification, symlink/reparse/traversal rejection, `(workspace, session_id, agent_scope)` isolation, and `extra_secrets` scrubbing all verified.

---

## 11. Retry, Fallback, and Budget Verification (`Track D`)

- `DEFAULT_MAX_TOTAL_SENDS = 48`, `DEFAULT_MAX_COMPACTIONS = 3`, `DEFAULT_MAX_SCHEMA_RECOVERIES = 4`, `DEFAULT_MAX_FALLBACKS = 6`, `DEFAULT_MAX_TOTAL_WAIT = 120s`, `SelfHostedGateway`/`ManagedBackend` = `0` client transport retries, `Byok` = `2`, per-target `source_kind` resolution, strict RFC 9110 `Retry-After` minimum-delay semantics (declines `> 30s`, never clamps), and authoritative pre-wire `BudgetReservation` `Arc<AtomicBool>` dispatch signal (`pub(crate)`) all verified.

---

## 12. Security and Secret-Protection Results (`Track E`)

- All production HTTP clients enforce `Policy::none()`, `retry::never()`, exact origin binding, and fail-closed `auth_header`.
- `CRIT-4` change-tracking fix, PEM/PGP/AWS/JWT (`eyAi`/`ewo`/`ewk`/`ew0`/unsigned/oversized), escaped/URL-encoded variants, `ShortScrubMode` (`4..=5` chars preserving 12 enum keys), global registry routing (`scrub_with_credential`, `scrub_with_key`, `scrub_text_with_registry`), fail-closed JSON reparse on main/subagent outbound payloads, `retry_after_raw` `Debug` redaction, `is_safe_rolling_log_file` (`openagent.log.*` + symlink/reparse reject), `14d`/`64 MiB` retention, Unix `0o700`/`0o600`, zero `unsafe` outside `openagent-sandbox-windows`, and dev-only managed backend scope all verified.

---

## 13. Resource-Limit Verification (`Track E`)

- All bounded SSE/completion/discovery/error-body (scrub-before-truncate) and `RunEventBridge` caps verified.
- All **11/11 `DecoderLimits`** exact-at-cap (`Ok`) and cap+1 (`Err(LimitExceeded)`) tests verified present in `decoder_limits_11.rs` and passing in full workspace runs.
- `validate_openai_strict_schema` rejects unverified/non-compliant `strict: true` schemas; unsupported JSON Schema keywords fail closed without adding `jsonschema`/`regex` deps.

---

## 14. Desktop Light Theme QA (`Track F`)

- **Captured live via Windows Graphics Capture (`cua-driver` `get_desktop_state`)** on freshly built `target\debug\openagent.exe` (`PID 8196`, isolated `APPDATA`, `OPENAGENT_EXECUTION_MODE` unset):
  - `...\scratch\qa-screenshots\desktop-state-light-1454x823.png` (`1920x1080` screen): Sidebar (`openagent`, `Search Ctrl+K`, `New chat`, `Folders`, `Integrations`, `Local | Cloud`, `Projects`, `Chats`, `Setup needed` toast, `OA openagent Local workspace`), top bar (moon toggle, settings gear, inspector toggle, min/max/close), `"What are we building?"`, `"No LLM provider configured"` + `"Add provider..."`, composer (`+`, `Ask`, `Medium` cleanly disabled with no reasoning model, `Default`, `Select model`, send arrow), `Open folder` / `Link apps`, all 4 starter cards, and `Enter Send  Shift+Enter New line` — **all crisp, zero clipping, zero overlap**.
  - *(Note: `PrintWindow` captures at 125% DPI showed scaled right-edge clipping; cross-checking against actual WGC `get_desktop_state` proved it was a `PrintWindow` DPI artifact, not an app layout bug.)*

---

## 15. Desktop Dark Theme QA (`Track F`)

- **Live moon-button toggle verified** (switched instantly from Light to Dark with zero restart or flicker):
  - `desktop-state-dark-toggle.png` (`1454x823` logical / `1920x1080` WGC): crisp high-contrast dark welcome screen, sun icon, clean borders, `"Add provider..."` white button, zero overlap/clipping.
  - `desktop-state-dark-settings.png`: `Settings / General` (`Composer` toggles, `Execution & budgets` numeric fields, `Usage overview`) — clean layout and readability.
  - `desktop-state-dark-providers2.png`: `Settings / Providers & Models` (`Managed Models` explicitly labelled *"Optional development-only proxy backend"*, `Self-hosted Bifrost | OpenAI | Anthropic | Gemini | OpenRouter | Custom`, `API Format`, masked `API Key / Virtual Key (stored in the OS keychain)` with eye toggle, `Save & Fetch Models`, `Saved Providers (0) · Recorded Requests (0)`).
  - `desktop-state-dark-mcp.png`: `Settings / Plugins & MCP` (`Installed & Servers (0)`, `Catalog (14)`, local/git install, `Custom Standalone MCP Servers`: `Stdio | Streamable HTTP`, `Add & Handshake`, `Configured Servers (0)`).
  - `desktop-state-dark-960x640.png` (resized live to narrow **`960x640`**): full responsive layout cleanly preserved with zero clipping or overlapping controls.
- **Unverified interactive desktop flows (honest disclosure):** Live authenticated chat/streaming/tool-card/approval-card/subagent/stop/checkpoint/session-switch clicks inside the isolated GUI were **not** executed so real Windows Credential Manager entries remain untouched.

---

## 16. Lifecycle and Shutdown Verification (`Track G` & `Track F`)

- Live `WM_CLOSE` to `HWND 264366` (`PID 8196`): exited cleanly with **`DAEMON_OPENAGENT_EXIT=0`**, `OPENAGENT_STILL_RUNNING=0`, `ORPHAN_BASH_SLEEP=0`.
- Telemetry log `qa-appdata\openagent\logs\openagent.log.2026-12-29` recorded clean `file logging initialized`, `store_load warnings=0`, and `recovery_reconcile mutated=false warnings=0`.
- `RunEventBridge`, dedicated approval/terminal slots, backpressure cancel, `CRIT-3` hung-worker retention, `StoreWriter::flush` returning `false` -> gating + `SqliteWriter` retention, fail-closed `WaitStatus`/`WorkerWaitSignal`, all 4 `sessions.rs` + 2 `checkpoints.rs` `StoreWriter::write_with` gates, and Windows Job Object tree-kill all source-verified and passing in automated tests.

---

## 17. Performance Measurements

- **Measured (live QA run):**
  - Fresh debug `openagent-desktop` build: **`19.80s`–`21s`**.
  - Desktop isolated working set at idle welcome screen: **`100.5 MB` (`WorkingSet64: 100519936`)**.
  - Live Bifrost `probe + discover + cancel stream`: **`19.31s`** (`20.32s` wall).
  - Live Bifrost `Unified main + complete`: **`19.45s`** (`20.12s` wall).
  - Default-parallel full workspace test suite: **`1m 08.49s`**.
  - Serialized full workspace test suite: **`4m 07.67s`**.
- **Historical baseline (pre-Phase 4 cutover, `scripts/bench/baseline-recorded.json`, `2026-12-22`, release):** `transcript_parse_validate` `6.27 ms`, `token_estimate` `0.035 ms`, `compaction_summary` `26.43 ms`, `sse_parse` `1.32 ms`, `store_transaction` `17.77 ms`, `diff_hunk_apply` `0.066 ms`.
- **Unavailable / NOT measured:** Post-cutover `cargo bench` / `scripts/bench/gate.mjs` comparison (`target/bench/baseline.json` absent), UI frame times, TTFT, cancellation latency percentiles, and bridge throughput microbenchmarks.

---

## 18. Complete Verification Matrix

| Gate | Log | Exit | Exact Result |
| --- | --- | --- | --- |
| `cargo check -j 1 --workspace` | `qa-final-gates.txt` | **0** | Clean compile |
| `cargo fmt --all -- --check` | `qa-final-gates.txt` | **0** | Clean |
| `cargo clippy -j 1 --workspace --all-targets -- -D warnings` | `qa-final-gates.txt` | **0** | Zero warnings/errors |
| `scripts/guardrails.ps1` | `qa-final-gates.txt` | **0** | **7/7 PASS** (`10` monitor-only `file-size` WARN >800L) *(re-verified post-report below)* |
| `backend/`: `node --test test/*.test.mjs` | `qa-final-gates.txt` | **0** | **3 passed, 0 failed, 0 skipped** |
| `audit_f_` (`OPENAGENT_EXECUTION_MODE` unset) | `qa-final-gates.txt` | **0** | **2/2 PASS** |
| `OPENAGENT_EXECUTION_MODE=legacy` `legacy_safety_invariants_gate` | `qa-final-gates.txt` | **0** | **1/1 PASS (8/8 invariants)** |
| `cargo test -j 1 --workspace` (default-parallel) | `qa-final-gates.txt` | **0** | **1,111 passed; 0 failed; 2 ignored** (`1m 08.49s`) |
| `cargo test -j 1 --workspace -- --test-threads=1` (serialized) | `qa-final-gates.txt` | **0** | **1,111 passed; 0 failed; 2 ignored** (`4m 07.67s`) |
| Live test 1 (`OPENAGENT_LIVE_GATEWAY=1`) *(separate)* | `qa-track-b-live-bifrost.txt` | **0** | **1 passed; 0 failed** (`19.31s`) |
| Live test 2 (`OPENAGENT_LIVE_BIFROST_SMOKE=1`) *(separate)* | `qa-track-b-live-bifrost.txt` | **0** | **1 passed; 0 failed** (`19.45s`) |
| `git diff --stat -- "*Cargo.toml" "*Cargo.lock"` | `qa-final-gates.txt` | **0** | Empty diff |
| `MIGRATION_1..3_SQL` immutability | `qa-final-gates.txt` | **0** | First hunk `@@ -95,0 +96,54 @@` (untouched) |
| Orphan processes (`openagent`, `bash`, `sleep`) | `qa-final-gates.txt` | **0** | **`0` / `0`** |
| Git scope | `qa-final-gates.txt` | — | `289` total (`224` modified, `3` deleted, `62` untracked) |
| Real `%APPDATA%\openagent` preservation | Track F check | **0** | Byte-for-byte & timestamp-identical |

---

## 19. Independent QA Track Verdicts

| Track | Scope | Verdict | Evidence Tier |
| --- | --- | --- | --- |
| **A** | Default execution & architecture | **`PASS WITH DOCUMENTED LIMITATIONS`** | Source + mock integration (`audit_f` + `legacy_safety` executed in coordinator) |
| **B** | Authenticated live Bifrost integration | **`PASS WITH DOCUMENTED LIMITATIONS`** | Authenticated live runtime (OpenAI-compat loopback, non-tool) |
| **C** | Tool execution & agent workflows | **`PASS WITH DOCUMENTED LIMITATIONS`** | Source + test coverage (executed in `qa-final-gates.txt`) |
| **D** | Persistence, recovery & compaction | **`PASS WITH DOCUMENTED LIMITATIONS`** | Source + test coverage (executed in `qa-final-gates.txt`) |
| **E** | Security & resource limits | **`PASS WITH DOCUMENTED LIMITATIONS`** | Source + test coverage (executed in `qa-final-gates.txt`) |
| **F** | Actual desktop UI/UX QA | **`PASS WITH DOCUMENTED LIMITATIONS`** | Actual desktop WGC screenshots + clean `WM_CLOSE` exit |
| **G** | Lifecycle, performance & cleanup | **`PASS WITH DOCUMENTED LIMITATIONS`** | Source + existing logs + live idle RSS / shutdown check |
| **H** | Acceptance & traceability | **`PASS WITH DOCUMENTED LIMITATIONS`** | Cross-report + live source + log audit |

---

## 20. Acceptance and Traceability Summary

- **29 tasks / 12 slices (4.1–4.12), R1–R10, `CRIT-1..4`, `IMP-1..33`, `D1–D9`, `R1–R6`, `A–J`, `P1–P8`, `G1–G6`, `G8`, `V1–V9`, `Audit F`:** All verified (`source-verified` / `unit-tested` / `fixture-tested` / `mock integration`), with `Audit F` executed unset-env (`1,111/0/2` + `2/2` live Bifrost smoke `authenticated live runtime` + isolated Light/Dark `actual desktop verification` on welcome/settings/MCP/960x640).
- **Deferred cleanly:** `I15` (Legacy-only until Phase 6), `mcp/http.rs` blocking cancel (`HR2-5`, Phase 6), `jsonschema`/`regex` (zero-dep fail-closed, Phase 8 decision), `G7` SSRF/DNS-rebinding (Phase 7), `G5` circuit-breaker tuning (Phase 8), vendor-native BYOK (Phase 8).

---

## 21. All Discovered Defects (Read-Only — NOT Silently Remediated)

| Severity | Track | Location | Defect & Reproduction |
| --- | --- | --- | --- |
| **Medium** | C | `crates/openagent-runtime/src/session/freehand/tests/r3_safety.rs:584` | False-green test: `imp15_update_plan_revoked_emits_no_plan_update` sends `"step"` instead of `"content"`, failing schema validation before revocation; never asserts `outcome == "revoked"`. Production guard IS intact. |
| **Medium** | A, H | `crates/openagent-runtime/tests/phase4_integration/audit_f.rs:263,314-379` | Step 4 comment claims `"policy revocation"` while testing `PermissionDecision::Deny` only; step 5 omits asserting `"SUBAGENT_AUDIT_F_OK"` in `reqs[2]`; `let _ = run_freehand_turn;` unused import. |
| **Medium** | H | `docs/known-gaps.md:17,20,22,31-36,47,54`, `AGENTS.md` | Stale pre-Phase-4 rows (e.g., `known-gaps.md:35` claims `freehand.rs` builds JSON directly; `:20` says sandbox pending; flat legacy paths); `AGENTS.md` says `3 core tools` instead of `4`. |
| **Medium** | D | `crates/openagent-runtime/src/session/freehand/subagent/` | Subagent Unified turns run **reactive** compaction only (no proactive `build_compacted_projection`). |
| **Minor** | F | Win32 window `HWND 264366` (`CLASS='Zed::Window'`) | Native window title is empty (`TITLE=''`), causing `cua-driver` `list_windows` and title-based accessibility enumeration to omit the window. |
| **Minor** | F | Welcome screen (`desktop-state-dark-960x640.png`) | Minor ellipsis truncation on `Setup needed` toast (`"Add an LLM provider to start chatt..."`) and `Review changes` starter subtitle at `960x640`. |
| **Low** | E | `crates/openagent-runtime/src/mcp/http.rs:206-213` | `LOW-1`: Non-2xx HTTP MCP error preview truncates at 240 chars before scrubbing secrets. |
| **Low** | E | `crates/openagent-runtime/src/gateway/client/runner/mod.rs:253-273` | `LOW-2`: Final wire gate omits redundant JSON reparse after modification (upstream main/subagent sites do reparse). |
| **Low** | E | `crates/openagent-runtime/src/gateway/managed.rs:682-695` | `LOW-3`: Dev-only `managed_error_message` calls `redact_secrets` without passing device token; `oa_dev_` absent from `TOKEN_PREFIXES`. |
| **Low** | E | `crates/openagent-runtime/src/config/telemetry/crash.rs:145-177` | `LOW-4`: `write_crash_report` omits Unix `0o700`/`0o600` tightening. |
| **Low** | D | `apps/desktop/src/app/startup.rs:47-56,145-178` | Reparse-point check asymmetry vs `ArtifactStore`; silent cap at 256 transcripts / 8 MiB / 4096 refs. |
| **Low** | G | `bridge.rs:419-426`, `bridge/display.rs:133-147` | Flat 64B estimate for some control events; single `Option` approval slot; no post-cutover `cargo bench`/`gate.mjs` run; `10` monitor-only `file-size.mjs` warnings (>800L). |
| **Info** | A | `apps/desktop/src/app/bootstrap.rs:47-56`, `turn.rs:480-483` | Explicit `OPENAGENT_EXECUTION_MODE=legacy` requires `GatewayRuntimeHandle::start` to succeed; otherwise `turn.rs` fails closed as `Unified`. |

---

## 22. Remaining Limitations and Phase 5–8 Carry-Forwards

- **Phase 5:** Billed-usage schema migration, cache-rate pricing, micro-dollar accounting, provider-aware tokenizers, partial/subagent attribution.
- **Phase 6:** Retire `ExecutionMode::Legacy`, `turn/stream/{http,sse}.rs`, `reqwest::blocking`, blocking `mcp/http.rs` (`HR2-5`), and `I15`.
- **Phase 7:** Managed backend SSRF/DNS-rebinding (`G7`), production auth/TLS/quotas/tenant isolation, skill `allowed_tools`.
- **Phase 8:** Direct vendor-native BYOK live verification, authenticated 3rd-party MCP interop (`jsonschema`/`regex` decision), extended crash/reboot stress testing, circuit-breaker tuning (`G5`), security certification.

---

## 23. Scope Preservation Confirmation

- **Application source / tests / dependencies / migrations modified:** **NO** (0 edits).
- **Real user DB / sessions / artifacts / credentials / keychain / Docker / Bifrost mutated:** **NO** (verified before/after snapshot).
- **Git commits / branches / worktrees / resets / cleans:** **NO** (`HEAD` `a9b38db`, `289` porcelain entries, unrelated `.spannercg/.gitignore` and `spannercg.json` deletions preserved).
- **Phase 4 closed / Phase 5 started / Legacy retired:** **NO**.

---

## 24. Phase 4 Closure Readiness Recommendation

**READY for user-approved Phase 4 closure** (with minor follow-ups tracked cleanly as non-blocking or folded into Phase 5 hygiene):
- Optionally address the 4 small doc/test/UX items before tagging closure: fix `r3_safety.rs:584` (`"step"` -> `"content"`), update `audit_f.rs:263`, reconcile stale rows in `docs/known-gaps.md` / `AGENTS.md`, and set a native Win32 window title (`"OpenAgent"`).
- Retain vendor-native BYOK and live interactive tool/multi-API verification explicitly as documented boundaries / Phase 8 gates.

*STOPPING cleanly here as requested. Do not close Phase 4, start Phase 5, perform remediation, or retire Legacy without further approval.*
