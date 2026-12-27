# Phase 4 — Final Architecture Gap-Closure & Implementation Plan Amendment Report

**Date:** 2026-12-27  
**Workspace:** `D:\craft\code-desktop` (HEAD `0c849f0` on `main`; dirty working tree preserved; **zero commits, branches, or worktrees**)  
**Status:** Documentation-only amendment complete. All **5 independent targeted hostile re-review tracks (A–E)** completed (**37 findings: 4 Blockers, 13 High, 13 Medium, 7 Low**); every Blocker and High finding resolved in place and every Medium/Low finding dispositioned. **Zero application source, tests, `Cargo.toml`/`Cargo.lock`, SQLite schemas, Docker/Bifrost configs, credentials, or user data modified.**

---

## 1. Original Requirement Coverage

All baseline artifacts remain intact and preserved:
- **91/91** original investigation + engineering-review findings (`C1..C11`, `I1..I21`, `M1..M16`, `N1..N6`, `ER-C1..C8`, `ER-I1..I19`, `ER-M1..M8`, `ER-N1..N2`)
- **48/48** hostile design review findings (`HR1-1..10`, `HR2-1..8`, `HR3R-B1..L1`, `HR4-1..10`, `HR5-1..9`)
- **60/60** hostile plan review findings (`HPA-1..10`, `HPB-1..10`, `HPC-1..9`, `HPD-1..10`, `HPE-1..9`, `HPF-1..12`)
- **All approved contracts:** `D1–D9`, `R1–R6`, `A–J`, `P1–P8`, optional historical `legacy_unknown_outcome`, and user-visible `HarnessNotice` deferral for skill `allowed_tools` (Phase 7).

---

## 2. `G1–G8` Gap Analysis

| ID | Pre-Amendment Classification | Source Evidence | Post-Amendment Coverage |
| --- | --- | --- | --- |
| **G1** — Context engineering & large outputs | **Partially covered** | `session/context/compact.rs:25-119`, `metrics.rs:10-13`, `session/freehand/compaction.rs:48-52,159-162` | **Fully covered (Tasks `4.6.4`, `4.7.4`, `4.8.1` V5):** `proactive_compact_ratio = 0.82` (`0.50..=0.95`), base64 excluded from char count, output/schema/image/reasoning overhead subtracted, **separate model-facing compacted projection** (durable `transcript.json` untouched!), signed reasoning & active batches protected, `CancelToken`, `compactions = 3`, `16 KiB` head/tail excerpts, lossless-JSON bypass, authorized `read_artifact` (`64 KiB`/read). |
| **G2** — Provider-aware MCP JSON Schema normalization | **Partially covered** | `gateway/schema.rs:8-27,64,71-78,212`, `gemini.rs:268,271,333`, `anthropic.rs:402`, `openai_chat.rs:206`, `openai_responses.rs:207` | **Fully covered (Task `4.6.3`):** Extends `gateway/schema.rs` (zero competing sanitizer!). Exact pipeline: bounds → local `$ref`/`$defs` expansion w/ cycle detection (`depth = 32`, `nodes = 512`, `bytes = 64 KiB` during & after expansion) → all 4 adapters; pre-approval canonical-arg validation; explicit **`jsonschema` + `regex` dependency gap** documented (no new dep added); 4-`ApiKind` 3rd-party MCP fixtures; Phase 8 authenticated interop gate. |
| **G3** — SQLite contention & content-addressed artifacts | **Missing** | `storage/db/mod.rs:25,85-90`, `migrations.rs:260-273,304-318,335-347`, `storage/store/files.rs:66`, `project/workspace_fs/ops.rs:146-149`, `lease.rs:98-103` | **Fully covered (Tasks `4.3.5`, `4.6.4`):** Explicit `PRAGMA synchronous = FULL`, single bounded `SqliteWriter` actor (`128` queue, durable ACK required before T2, `WriterStopped`), **all `Arc<Mutex<SqliteStore>>` callers migrated**, non-blocking `RunLeaseGuard::drop`, `checkpoint.0 == 0` guard, `atomic_write_file`; content-addressed `<data_dir>/artifacts/<sha2[0..2]>/<sha2>` (`sha2` + `WorkspaceFs` + ownership index + quotas `4/16/64/256 MiB` + 5-root ref-aware GC + zero extra DB migration!). |
| **G4** — Startup crash reconciliation | **Partially covered** | `storage/db/mod.rs:85-90`, `apps/desktop/src/app/bootstrap.rs:42-54,185` | **Fully covered (Tasks `4.3.5`, `4.12.1`):** Integrity-first open *before* pragma/DDL mutation, desktop blocks mutating runs on corrupt/failed DB, Windows reboot, `ArtifactExists` trait seam → `ArtifactMissing`, idempotency, **Audit B** pre-migration backup vs operational rollback. |
| **G5** — Recovery semantics & circuit breaker | **Partially covered** | Spec §6, `gateway/client/error.rs:273` | **Fully covered (Task `4.7.3`):** Reconciled 10-state taxonomy aligned to §6; **circuit breaker explicitly deferred to Phase 8** with measurable re-entry (`>= 5` consecutive `first_byte_timeout`/`5xx` on one `connection_id` in `5 min` or `>= 3` consecutive turns stalling `> 60s` p95 on direct BYOK); `RunRecoveryBudget.total_sends` raised `24 → 48`. |
| **G6** — Secret protection & structured tracing | **Partially covered** | `config/secrets/{mod.rs:39-61, redact.rs}`, `config/telemetry/{logging.rs:178-247, mod.rs:50}`, `turn/tool/bash.rs:189`, `subagent/bash.rs:112`, `ext_tools/skill_call.rs:51-85`, `hooks.rs:97-105`, `extensions.rs:66,256` | **Fully covered (Task `4.7.4`):** All **11 exact call sites** via shared `redaction_registry` helper (+ PEM/AWS `AKIA`/JWT patterns, `MIN_EXACT_SCRUB_LEN = 6` floor); explicit non-retryable `BlockOutbound` rule; typed `TraceEvent` helper w/ 12 fields, 14d age prune, `64 MiB` disk / `16 MiB` export cap, Unix `0700`/`0600` & Windows profile ACL. |
| **G7** — Managed backend SSRF carry-forward | **Explicitly deferred** | `docs/known-gaps.md:19`, Spec §17 Phase 7 | **Documented (Phase 7):** All 12 SSRF/DNS-rebinding requirements + explicit desktop `http://127.0.0.1:8080` self-hosted Bifrost distinction. |
| **G8** — Incremental vertical checkpoints | **Missing** | Plan `4.8–4.12` | **Fully covered (`4.3`/`4.5`/`4.7` + `V1–V9`):** `V1–V5` (`4.8.1`), `V6–V8` (`4.9.1`, **sequential `4.8 → 4.9`!**), `V9` (`4.10–4.11`), post-cutover unset-env **`Audit F`** (`4.12.2`). |

---

## 3. Additional Contract Audits (`A–F`)

- **Audit A (`PolicyEpochGate` preemption honesty):** Spec §7 and Plan `P5` no longer claim zero syscalls can start after `bump_policy_generation()` returns; they guarantee **zero new authorization tickets** + immediate cancellation of registered tickets, and Task `4.4.2` adds a second deterministic post-release preemption barrier test (`GRC-6`).
- **Audit B (Migration vs operational rollback):** Pre-migration backup restoration is strictly scoped to failed migrations before new rows commit; post-migration rollback uses `OPENAGENT_EXECUTION_MODE=legacy` on new runs only (`4.3.5`).
- **Audit C (Artifact/transcript/attempt order):** (1) temp → `sync_all` → rename artifact + ownership index → (2) T4 `transcript.json` commit → (3) T5 `attempt_records` finalize (`4.6.4`).
- **Audit D (Behavioral TDD evidence):** Global Constraints mandate compile-safe stubs returning legacy/wrong behavior first so RED proves broken behavior rather than missing symbols (`4.3.5`, `4.6.3`, `4.6.4`, `4.7.4`).
- **Audit E (Parallel pair re-evaluation):** Only `4.2 ∥ 4.3` remains parallel; **`4.8 → 4.9` is now strictly sequential** across DAG, execution strategy, and prerequisites (`GRD-1`, `GRE-1`).
- **Audit F (Cutover evidence):** Full gate suite, runtime integration, and isolated desktop smoke re-run **after** flipping `#[default]` to `Unified` with `OPENAGENT_EXECUTION_MODE` **unset** (`4.12.2`, Verification Strategy header).

---

## 4. Exact Files Amended & Revised Counts

- **Updated:** [`2026-12-27-phase-4-unified-agent-execution-design.md`](../specs/2026-12-27-phase-4-unified-agent-execution-design.md) (§4, §6, §7, §8, §12, §17, §18, new §19 `G1–G8` + Audits `A–F`).
- **Updated:** [`2026-12-27-phase-4-unified-agent-execution.md`](../plans/2026-12-27-phase-4-unified-agent-execution.md) (12 slices unchanged; **25 → 29 tasks**: added `4.3.5`, `4.6.3`, `4.6.4`, `4.7.4`; sequential `4.8 → 4.9`; 1:1 `V1–V9` test mappings; 10-row `G5` table; `Audit A–F` traceability; unset-env `Audit F` header).
- **Updated:** [`docs/known-gaps.md`](../../known-gaps.md) (`extensions.rs:202-278` line fix + full **Phase 5–8** carry-forward allocation incl. all 12 `G7` SSRF items).
- **Created:** This report.

### Updated Critical Path & Task Breakdown
`4.1 (2) → 4.3 (5) [∥ 4.2 (2)] → 4.4 (3) → 4.5 (2) → 4.6 (4) → 4.7 (4) → 4.8 (1, V1–V5) → 4.9 (1, V6–V8) → 4.10 (2, V9a) → 4.11 (1, V9b) → 4.12 (2, Cutover + Audit F)` = **12 slices, 29 tasks**.

---

## 5. New Resource Limits Added

| Layer | Limit |
| --- | --- |
| Proactive compaction | `proactive_compact_ratio = 0.82` (range `0.50..=0.95`, usable minus output/schema/image/reasoning) |
| Head/tail excerpt & `read_artifact` | `16 KiB` head + `16 KiB` tail excerpt; `64 KiB`/read |
| Schema normalization (`gateway/schema.rs`) | `MAX_SCHEMA_DEPTH = 32` (`0..=32`), `MAX_SCHEMA_NODES = 512`, `MAX_SCHEMA_SERIALIZED_BYTES = 64 KiB` (during & after expansion) |
| `SqliteWriter` actor | `MAX_SQLITE_WRITER_QUEUE = 128`, `PRAGMA synchronous = FULL`, `busy_timeout = 5s` |
| Content-addressed artifacts | `4 MiB`/artifact, `16 MiB`/run, `64 MiB`/session, `256 MiB` app-wide |
| `RunRecoveryBudget.total_sends` | `48` total sends (raised from `24`, configurable; `3` compactions, `6` fallbacks, `120s` backoff) |
| Local tracing retention | `14` days, `64 MiB` on-disk rolling cap, `16 MiB` `MAX_DIAGNOSTICS_LOG_TOTAL_BYTES` export cap |

---

## 6. Independent 5-Track Targeted Hostile Re-Review Results

All **5** tracks completed (**37 findings: 4 Blockers, 13 High, 13 Medium, 7 Low**). Zero Blocker or High findings remain open.

| Track | Counts (B/H/M/L) | Key Resolutions |
| --- | --- | --- |
| **A — Context, Schema & Compat** | 2 / 2 / 2 / 1 | **RESOLVED:** `GRA-1` (`$ref` expansion *before* Gemini + all 4 adapters incl. `gemini.rs:333`), `GRA-2` (model-facing compacted projection leaves `transcript.json` untouched), `GRA-3` (`session/context/compact.rs` + `cancel` + `protected_tail_start` + signed/committed guard), `GRA-4` (exclude base64 images from char count + overhead subtraction), `GRA-5` (reject `pattern`/boolean/`strict:true` explicitly), `GRA-6` (`proactive_compact_ratio`, `&mut RunRecoveryBudget`, `registry.rs`/`formatting.rs`), `GRA-7` (post-expansion `64 KiB` + 0-indexed depth `32`). |
| **B — SQLite, Artifacts & Crash** | 2 / 2 / 2 / 1 | **RESOLVED:** `GRB-1` (migrate all `Arc<Mutex<SqliteStore>>` callers to `SqliteWriterHandle`), `GRB-2` (assert `checkpoint.0 == 0` + `sync_all()`), `GRB-3` (`SqliteWriterHandle` in Spec §12 + non-blocking `RunLeaseGuard::drop`), `GRB-4` (integrity-first DB open + block mutating runs in `bootstrap.rs`), `GRB-5` (`crate::store::atomic_write_file` + sidecar unlink after stage), `GRB-6` (`ArtifactExists` seam, 5 GC scan roots, Windows ACL, `workspace_fs/ops.rs:146-149` retry), `GRB-7` (`PRAGMA synchronous = FULL` + assert `== 2`). |
| **C — Secrets, Perms & Tracing** | 0 / 3 / 4 / 1 | **RESOLVED:** `GRC-1` (all 11 exact redaction call sites via `redaction_registry`), `GRC-2` (non-retryable `BlockOutbound` + crypto/binary provenance rules), `GRC-3` (per-`(session_id, agent_scope)` ownership index + strict 64-hex validation), `GRC-4` (14d prune + `64 MiB` disk / `16 MiB` export cap + ACLs), `GRC-5` (typed `TraceEvent` + emitter list), `GRC-6` (Audit A post-release preemption barrier test), `GRC-7` (`read_artifact` `CancelToken`/`PolicyEpochGate`/G6 redaction), `GRC-8` (PEM/AWS/JWT + `MIN_EXACT_SCRUB_LEN = 6`). |
| **D — Recovery, CB & Checkpoints** | 0 / 3 / 3 / 2 | **RESOLVED:** `GRD-1` (sequential `4.8 → 4.9` DAG/prereqs), `GRD-2` (1:1 `V1–V8` test mappings + `post-4.5` checkpoint), `GRD-3` (10-state `G5` aligned w/ §6 + keepalive test), `GRD-4` (numeric Phase 8 CB re-entry criteria), `GRD-5` (10-row `G5` mapping), `GRD-6` (`Audit F` unset-env Verification header), `GRD-7` (`d >= remaining_deadline`), `GRD-8` (`All 10 tests pass`). |
| **E — Deps, TDD & Phases** | 0 / 3 / 2 / 2 | **RESOLVED:** `GRE-1` (DAG/strategy/prereqs aligned), `GRE-2` (`ArtifactExists` seam + caller migration), `GRE-3` (`artifacts.rs`/`persistence.rs` added to `4.7.4`; emission gated until `4.7.4`), `GRE-4` (compile-safe behavioral stubs for `4.3.5`/`4.6.4`), `GRE-5` (`Audit A` + `Audits A–F` traceability), `GRE-6` (Proposed File Structure + Spec §18 before §19), `GRE-7` (`known-gaps.md` `extensions.rs:202-278` + `4.7.4` unit-level canary scope). |

---

## 7. Remaining Decisions Requiring Explicit Approval

**None.** No new Cargo dependencies requested (`jsonschema` and `regex` gaps are explicitly handled by failing closed on unsupported keywords rather than adding crates). No major architectural redesign required.

---

## 8. Final Implementation Readiness Recommendation

**READY FOR IMPLEMENTATION** (starting at **Task 4.1.1**, using `superpowers:subagent-driven-development` + `superpowers:test-driven-development`, keeping `ExecutionMode::Legacy` default through Slices `4.1–4.11`, running `4.8 → 4.9` sequentially, and flipping `Unified` default only at Slice `4.12.2` exit with full post-cutover unset-env verification).
