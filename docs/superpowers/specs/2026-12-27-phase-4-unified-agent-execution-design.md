# Phase 4 Technical Design Specification — Unified Agent Execution, Tool Execution Safety, Recovery Coordination, Canonical Transcript Durability, and Bounded Desktop Event Delivery

> **Status:** **APPROVED FOR IMPLEMENTATION (Active)** — All 5 hostile design reviews (**48 findings**), 6 hostile plan reviews (**60 findings**), 2 re-reviews, and G1–G8 + Audits A–F gap-closure contracts integrated and approved for execution.  
> **Date:** 2026-12-27  
> **Workspace:** `D:\craft\code-desktop`  
> **Skill disclosure:** `C:\Users\bharg\.gemini\config\plugins\superpowers\skills\brainstorming\SKILL.md` was read cleanly; `gstack` runtime helper scripts remain unavailable on Windows (degraded mode — structured design and independent review workflow executed directly).  
> **Inputs (all binding):**
> - [`2026-12-27-phase-4-unified-agent-execution-investigation.md`](2026-12-27-phase-4-unified-agent-execution-investigation.md) (**54** findings: `C1..C11`, `I1..I21`, `M1..M16`, `N1..N6`)
> - [`2026-12-27-phase-4-eng-review.md`](2026-12-27-phase-4-eng-review.md) (**37** additional findings: `ER-C1..ER-C8`, `ER-I1..ER-I19`, `ER-M1..ER-M8`, `ER-N1..ER-N2`)
> - Approved Phase 1–3 specifications, engineering reviews, implementation plans, and [`2026-12-27-phase-3-final-closure-report.md`](../reports/2026-12-27-phase-3-final-closure-report.md)
> - [`docs/known-gaps.md`](../../known-gaps.md)
> - Current repository source across `crates/openagent-{protocol,runtime,sandbox-windows}` and `apps/desktop`
>
> **Total tracked findings:** **91** (**19** Critical, **40** Important, **24** Minor, **8** Informational) + **48** hostile design review findings (§16).  
> **Scope discipline:** Technical design only. Zero application source, tests, `Cargo.toml`/`Cargo.lock`, SQLite database, Docker, Bifrost, credential, or user-data changes. Zero commits, branches, or worktrees created.

---

## 1. Executive Architecture Summary

Phase 4 unifies OpenAgent's fragmented production execution paths (Stack A legacy OpenAI Chat SSE, Stack B blocking gateway transport, and hardcoded blocking `/chat/completions` subagents) onto the Phase 2/3 async `GatewayClient`, while hardening tool safety, durable execution intent, transcript integrity, Windows process cleanup, and bounded desktop event delivery — **without** introducing a monolithic `AgentExecutionEngine`, **without** touching Phase 5 billing schemas, and **without** prematurely retiring Phase 6 legacy code.

### Design Pillars

1. **Runtime-owned services, separate orchestrators (`D1`):** A minimal public `GatewayRuntimeHandle` + `CancelHandle` + `ExecutionMode` facade hides `GatewayClient`, Tokio, `reqwest`, and provider adapters inside `openagent-runtime`. Main-agent (`session/freehand/turn/`) and subagent (`session/freehand/subagent/`) orchestration loops stay separate while sharing `GatewayClient`, `RecoveryCoordinator`, `RunBudgetLedger`, `StreamDecoder`, `EventAccumulator`, `ToolAliasMap`, and redaction helpers.
2. **Authoritative attempt ledger + per-tool incremental durability (`R1`, `R4`, `D6`):** One reconciled `AttemptState` contract with an explicit `failed_pre_dispatch` state across `storage/db` and `storage/attempt`, a non-billing SQLite Migration v4 that **rebuilds `attempt_records`** inside its `Immediate` transaction (bumping `APP_SCHEMA_VERSION` 3 → 4, never mutating `MIGRATION_1_SQL`), adds `agent_scope`, `logical_turn_id`, `dispatch_count`, `idempotency_key`, `outcome_status`, and a collision-safe partial `UNIQUE` index on `(run_id, agent_scope, logical_turn_id, tool_call_id)`, fail-closed pre-dispatch intent recording, CAS `UPDATE` sequential retries, explicit `outcome` + `attempt_id` fields on every tool message, and T0–T5 incremental per-tool transcript commits (plus per-child durable sinks for subagent waves).
3. **Side-effect-safe recovery & explicit budgets (`R2`, `D2`):** Automatic post-tool `revert_from_backup` is **fully retired** (even for `Safe` tools). `RecoveryCoordinator` runs above single-attempt `GatewayClient` with a formal `LogicalRequestBudget` (`4`/cap `6`), `RunRecoveryBudget`, and RAII `BudgetReservation` (`RunBudgetLedger`), `SelfHostedGateway` default `0` transport retries (without blocking schema/compaction recovery), BYOK `≤ 2`, `Retry-After ≤ 30s` (integer + IMF-fixdate + `ring` jitter clamped after jitter), strict outbound-only `stream_options`/`reasoning_content` transforms, reactive compaction preserving the active tool batch, formally defined `replay_unsafe_boundary_crossed`, and `PartialStreamSnapshot` preservation across both streaming and `complete()`.
4. **Hardened permissions, MCP & Windows lifecycle (`R3`, `D3`, `D9`):** Exact `(session_id, run_id, request_id, tool_call_id, policy_generation, args_digest)` single-use approvals; literal bash grants (no `*`-stripping, no `bash:{first}*`); per-call revocation checks including after 30s `PreToolUse` hooks and before `PostToolUse`/`PlanUpdate`; hard-deny `Plan`-mode `spawn_subagent(mode:"write")`; split `trusted_appcontainer_enabled` gate in `resolver.rs` failing closed on mandatory/`Untrusted`/`AllowDomains`; 9-variant `McpRpcError` prohibiting hidden pool retry after `Dispatched`; bounded MCP stdio/HTTP framing/depth/aggregate memory; Job Object kill handles outside `Mutex<ServerSlot>`; Windows `PipedProcess` Job Object + armed `ChildProcess::Drop` + unconditional `job.terminate(1)`; and panic-safe `run_with_cancel_relay`.
5. **Canonical transcript & native multimodal tool results (`D4`, `D8`):** Additive `canonical_blocks: Option<Vec<ContentBlock>>` with `ContentBlock::Refusal(RefusalBlock)` across all 5 provider match sites; `ToolResultContent::{Text(String), Blocks(Vec<ToolResultPart>)}` preserving historical string serialization; wire-byte-reconciled image caps (256 KiB applies to text/JSON only; `≤ 4` images/result, `≤ 1 MiB` decoded, `≤ 6 MiB` aggregate base64 wire/turn); native wire emission only where verified (Anthropic, Responses, **Gemini 3+ model-gated**); explicit diagnostic keeping `Text` parts for OpenAI Chat mixed results; stateless Responses (`store: false`, `continuation.json` untouched); non-destructive quarantine repair in `repair.rs`.
6. **Bounded GPUI event bridge & controlled cutover (`R5`, `D5`, `D7`):** `RunEventBridge` bounds item count (`128`) and retained bytes (`4 MiB`/run + `16 MiB` app-wide), puts both `PermissionNeeded` and `OnceTerminalSlot` outside `ControlQueue`, coalesces adjacent compatible deltas only, fences `Finished` `allow_rules`/`bump_policy_generation` by **both** `run_id` and `policy_generation`, gates `delete_session`/`restore_checkpoint` against `send_prompt` and `worker_done` timeout, moves disk/SQLite/git I/O off the GPUI thread, separates `/healthz` liveness from authenticated `/v1/health` readiness, and keeps `ExecutionMode::Legacy` default through Slices `4.1–4.11` (enforcing mandatory safety invariants; flipping default to `Unified` at `4.12` exit after gates pass).

---

## 2. Approved Decisions (`D1–D9`, `R1–R6`) & Mandatory Corrections (`A–J`)

### Approved Architectural Decisions

| ID | Summary | Binding Design Rule |
| --- | --- | --- |
| **D1** | Runtime ownership | Minimal public `GatewayRuntimeHandle`; `GatewayClient`/Tokio/transport/adapters stay `pub(crate)`. Separate main & subagent orchestrators sharing execution services. No monolithic `AgentExecutionEngine`. |
| **D2** | Global retry budget | `max_total_attempts = 4` (hard cap `6`); `SelfHostedGateway` default transport retries `0` (does **not** block schema/compaction recovery); BYOK `≤ 2`; `Retry-After ≤ 30s`. Counts schema recovery, reactive compaction, transport retry, and fallback. Run-wide recovery budget enforced. Cancel/deadline respected during backoff. No claim of Bifrost internal retry control or upstream deduplication. No restart after meaningful output; no auto-retry of uncertain tools. |
| **D3** | Subagent hooks | Hook-free by default; no parent hook inheritance; restricted `bash`-only surface + 3-layer recursion guard; context isolation; fail-closed `Ask`; immediate abort on policy revocation; `Plan` mode hard-denies `SubagentMode::Write`. |
| **D4** | Native multimodal tool results | Option A: `ToolResultContent::{Text(String), Blocks(Vec<ToolResultPart>)}` preserving string serialization compat. Verified official wire formats (Anthropic, Responses, **Gemini 3+**); OpenAI Chat rejects `image_url` on `role:"tool"` (explicit diagnostic keeping text parts, never silent synthetic `user` reorder). Bounded counts, wire bytes, aggregate bytes, MIME allowlist, no arbitrary URL fetch, capability gated. |
| **D5** | Desktop UX | Preserve single-active-turn composer UX. Add `session_id`/`run_id`/`policy_generation` fencing, independent cancellation, background event isolation, and safe concurrency foundations. No parallel-session UI or visual redesign. |
| **D6** | Transcript durability | Per-tool incremental durable persistence (every tool outcome, including `Safe`, per **R4**), plus per-child wave sink for `spawn_subagent`. Persist execution intent before non-idempotent dispatch; `OutcomeUnknown` prohibits auto-retry. Explicit `outcome` + `attempt_id` fields enable crash reconciliation. Benchmark NTFS durability & latency; no per-token streaming fsync. |
| **D7** | Managed health | Unauthenticated `/healthz` liveness (`ManagedBackend`) / `{root}/health` (`SelfHostedGateway`) vs authenticated `/v1/health` readiness (`ManagedBackend` only). Liveness != credential validity. Bounded parsing & origin binding. |
| **D8** | Responses continuation | Stateless canonical replay, `store: false` where supported, preserve compatible encrypted reasoning, no SQLite `ContinuationState`, leave historical `continuation.json` untouched. |
| **D9** | Sandbox | Fix permission bypasses, lease enforcement, unsafe auto-approval, silent isolation downgrade. Fail closed when mandatory sandbox caps unavailable. Full AppContainer rollout remains separately gated (**R3**). Job Object != security sandbox. |
| **R1** | `AttemptRecord` state machine | Explicit `failed_pre_dispatch` state via backward-compatible **table-rebuild** Migration v4 (`APP_SCHEMA_VERSION = 4`). Single authoritative transition contract across `storage/db` and `storage/attempt`. Preserve historical rows; ambiguous historical failures are **not** safe-to-retry. Collision-safe `(run_id, agent_scope, logical_turn_id, tool_call_id)` key; CAS `UPDATE` retry for `prepared`/`failed_pre_dispatch`; fail closed when non-idempotent intent cannot be recorded. Zero Phase 5 billing schema changes. |
| **R2** | Post-tool rollback | **Fully retire** automatic post-tool `revert_from_backup`, including for `Safe` tools. Preserve actual history; outbound-only compatibility transforms. Explicit user checkpoint restore remains separate & fenced (no race with live workers). |
| **R3** | Windows AppContainer | Full AppContainer rollout behind a separately reviewed `trusted_appcontainer_enabled` gate in `resolver.rs`. Mandatory sandbox, `Untrusted` workspace, and unsupported `AllowDomains` requirements fail closed (`Err(ProcessError::Unavailable)`). Preserve Job Object + handle-list isolation; fix `PipedProcess`, armed `ChildProcess::Drop`, MCP cleanup, panic-safe cancel relay, `validate_request` + `cwd` NUL validation, `ProcessError::Spawn`. |
| **R4** | Durable tool outcomes | Persist **every** tool outcome individually (including `Safe`, no read-only coalescing initially). Protect committed siblings against rollback, `bash` self-edits (via T4 byte-prefix hash + whitelisted `repair_untrusted_system_messages` diff), and repair. Cover `confirmed`, `failed`, `outcome_unknown`, `denied`, `revoked`, `skipped`, `cancelled_before_dispatch`, `validation_failed`. |
| **R5** | Controlled cutover | `ExecutionMode::Legacy` default through Slices `4.1–4.11`; explicit `Unified` opt-in for testing; flip default to `Unified` only at `4.12` exit after gates pass. Retain legacy until Phase 6. Mandatory invariants enforced on selectable `Legacy`: `4.2–4.4` safety/durability/MCP/permission/Windows fixes + `auth_header` fail-closed + rollback retirement + `run_id` fencing (dev-only waiver noted if pre-4.7 legacy retry cap isn't yet unified; disable `Legacy` production selection if any mandatory invariant fails). Never auto-switch mid-run after partial output or dispatch. |
| **R6** | Decoder limits | `charge_extension` returns `Result<(), DecodeError>`; `max_extension_events` returns explicit `LimitExceeded` in Anthropic & OpenAI Responses decoders (no silent drop). Preserve bounded partial outcomes & block incomplete tool execution. Exact-limit and over-limit behavioral fixtures for all **11/11** `DecoderLimits` fields. |

### Mandatory Engineering Corrections (`A–J`)

| ID | Design Enforcement |
| --- | --- |
| **A** | `ToolExecutionKey { run_id, agent_scope, logical_turn_id, tool_call_id }`; two-pass atomic batch pre-validation; collision-free `EventAccumulator::finalize` synthetic IDs (`ER-C4`). |
| **B** | Reconciled `AttemptState` (`failed_pre_dispatch`) + Migration v4 table rebuild + `agent_scope` partial unique index + CAS retry `UPDATE` + fail-closed `prepare_and_dispatch_attempt` (§8). |
| **C** | 9-variant `McpRpcError` distinguishing pre-write vs partial-write/flush/timeout/disconnect/unknown; no hidden pool retry after `Dispatched`; bounded `Content-Length`, line, headers, HTTP body, JSON depth, aggregate pool bytes; cancellation-aware kill handles outside `Mutex<ServerSlot>` (§9). |
| **D** | Exact `(session_id, run_id, request_id, tool_call_id, policy_generation, args_digest)` approval identity; single-use `PendingApprovalSlot`; `None`/stale fails closed; literal bash grants (no `*` strip); post-`PreToolUse` re-check; unblock on cancel/revoke/timeout/disconnect; no shell-prefix/heuristic security boundary (§7). |
| **E** | Never erase completed outcomes; explicit `outcome` + `attempt_id` fields; non-destructive quarantine repair (`transcript.quarantine.<ts>.json`); bounded diagnostics; separate persisted history from outbound transforms (§10). |
| **F** | Preserve safe legacy 400/422 recoveries (incl. single-target Bifrost); fully retire post-tool `revert_from_backup` (**R2**); typed recoverable failure preserving actual history (§6). |
| **G** | Count + retained-byte + aggregate-bounded `RunEventBridge`; dedicated `PermissionNeeded` slot + `OnceTerminalSlot` outside `ControlQueue`; coalesce adjacent compatible deltas only; move disk/SQLite/git I/O off GPUI thread; never block Tokio runtime (§11). |
| **H** | `PartialStreamSnapshot` preserves text/reasoning/refusal/ordered blocks/opaque/tool fragments/observed usage on cancel/error/EOF/`InlineError` in **both** `stream()` and `complete()`; partial tool calls always `Blocked`; unknown usage stays `None` (§5, §6). |
| **I** | `RunBudgetLedger` + RAII `BudgetReservation` atomic `reserve`/`reconcile`/`release` across main + concurrent subagents; zero LLM admission permits held during tools or child waits (§6). |
| **J** | `ExecutionMode::{Legacy, Unified}` snapshot per run; safety invariants enforced on selectable `Legacy`; instant rollback for new runs only; zero mid-run auto-switch (§13, §15). |

---

## 3. Proposed Module & Interface Contracts

### Tier-3 Public Surface (`crates/openagent-runtime/src/lib.rs`)

Keep `GatewayClient`, `GatewayRuntime`, `tokio::runtime::Handle`, `reqwest::Client`, `CompositeEventTicket`, and adapters `pub(crate)`. Add **one** small public facade module `crates/openagent-runtime/src/gateway/handle.rs`:

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    /// Legacy Stack A/B + legacy subagent blocking JSON (default through 4.11; rollback path until Phase 6).
    #[default]
    Legacy,
    /// Unified `GatewayClient` + `RecoveryCoordinator` (default after Slice 4.12 gates pass).
    Unified,
}

/// Validated public subset of `GatewayLimits` (zero `reqwest`/`tokio` types exposed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayRuntimeLimits {
    pub max_concurrent_requests: usize,    // default 8
    pub max_queued_requests: usize,        // default 32
    pub admission_timeout: Duration,       // default 30s
    pub connect_timeout: Duration,         // default 10s (clamped 5s..=30s)
    pub first_byte_timeout: Duration,      // default 60s
    pub idle_timeout: Duration,            // default 180s
    pub shutdown_timeout: Duration,        // default 5s
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GatewayPublicError {
    InvalidConfig { message: String },
    Overloaded { message: String },
    Unauthorized { message: String },
    Cancelled,
    Shutdown,
    ReentrantCall,
    Timeout { stage: String },
    Upstream { status: Option<u16>, message: String, retry_after: Option<Duration> },
    Protocol { message: String },
    Transport { message: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeStatus {
    pub available: bool,
    pub status_code: Option<u16>,
    pub message: Option<String>,
}

pub struct ProviderLivenessRequest {
    pub source_kind: ProviderSourceKind,
    pub base_url: String, // NO credential accepted on liveness!
}

pub struct ProviderReadinessRequest {
    pub source_kind: ProviderSourceKind,
    pub base_url: String,
    pub auth_mode: AuthHeaderMode,
    pub credential: Option<BearerToken>, // ManagedBackend /v1/health only; rejected on SelfHostedGateway
}

pub struct ProviderDiscoveryRequest {
    pub provider_id: ProviderId,
    pub provider_name: String,
    pub source_kind: ProviderSourceKind,
    pub api_kind: ApiKind,
    pub base_url: String,
    pub auth_mode: AuthHeaderMode,
    pub credential: Option<BearerToken>, // Option supports AuthHeaderMode::None (Ollama/LM Studio)
}

#[derive(Clone)]
pub struct GatewayRuntimeHandle {
    pub(crate) inner: Arc<GatewayRuntimeInner>, // holds Arc<GatewayRuntime>, Arc<GatewayClient>, ExecutionMode
}

#[derive(Clone)]
pub struct CancelHandle {
    pub(crate) token: CancelToken, // single CancelToken wrapper; never raw AtomicBool::store
}

/// Read-only cancellation observer safe to share with any caller (`P3`).
/// Exposes zero write methods — callers cannot trigger cancellation or bypass `CancelToken` waiters.
#[derive(Clone)]
pub struct CancelObserver {
    flag: Arc<AtomicBool>,
}

impl CancelObserver {
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

impl CancelHandle {
    pub fn cancel(&self);
    /// Non-unwinding cancel for `Drop` / shutdown paths (catches and logs waker panics; fixes HR1-4).
    pub fn cancel_no_unwind(&self);
    pub fn is_cancelled(&self) -> bool;
    /// Genuinely read-only observer (never exposes `Arc<AtomicBool>`; fixes P3).
    pub fn observer(&self) -> CancelObserver;
    /// Strictly crate-private legacy bridge for `ProcessService::run` until Phase 6 migrates it to `CancelToken`.
    /// Production code MUST NOT store into this flag directly — trigger cancellation only via `cancel()`/`cancel_no_unwind()`.
    pub(crate) fn legacy_flag_ref(&self) -> &AtomicBool;
}

pub struct GatewayRuntimeConfig {
    pub limits: GatewayRuntimeLimits,
    pub execution_mode: ExecutionMode,
}

impl GatewayRuntimeHandle {
    pub fn start(config: GatewayRuntimeConfig) -> Result<Self, GatewayPublicError>;
    pub fn execution_mode(&self) -> ExecutionMode;
    pub fn new_cancel_handle(&self) -> CancelHandle;
    /// Cancels all in-flight work with `cancel_no_unwind`, signals runtime shutdown, joins thread up to `timeout`.
    /// Idempotent; returns `false` if called from runtime thread or on timeout.
    pub fn shutdown(&self, timeout: Duration) -> bool;
}

/// D7 (wired in Slice 4.11): separate unauthenticated liveness vs authenticated readiness.
pub fn probe_provider_liveness(
    handle: &GatewayRuntimeHandle,
    req: ProviderLivenessRequest,
    cancel: &CancelHandle,
) -> Result<ProbeStatus, GatewayPublicError>;

pub fn probe_provider_readiness(
    handle: &GatewayRuntimeHandle,
    req: ProviderReadinessRequest,
    cancel: &CancelHandle,
) -> Result<ProbeStatus, GatewayPublicError>;

pub fn discover_models(
    handle: &GatewayRuntimeHandle,
    req: ProviderDiscoveryRequest,
    cancel: &CancelHandle,
) -> Result<Vec<ModelConfig>, GatewayPublicError>;
```

### Runtime Turn Entry-Point Contract (`HR1-1`)
/// Narrow public policy-epoch handle wired into `OpenAgentShell` (`HPE-1`, `P5`).
/// Pure-memory leaf lock (`PolicyEpochGate`) immediately above `CancelToken::waiters`.
#[derive(Clone)]
pub struct PolicyEpochHandle {
    pub(crate) gate: Arc<Mutex<PolicyEpochState>>,
}

impl PolicyEpochHandle {
    pub fn live_generation(&self) -> PolicyGeneration;
    /// Atomically bumps `live_generation`, drains in-flight call tokens, releases lock, calls `cancel_no_unwind()`.
    pub fn bump_and_cancel_all(&self) -> PolicyGeneration;
}

/// User-visible structured notice emitted via `AgentEvent::HarnessNotice` (`HPA-2`, `HPF-2`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessNotice {
    pub kind: HarnessNoticeKind,
    pub message: String,
}

/// Extend `FreehandTurnConfig` (`session/freehand/config.rs:84-88`): leave existing legacy
/// `pub gateway: Option<GatewayExecutionConfig>` untouched until Phase 6 (`HPA-1`, `HPD-2`).
- `pub gateway_handle: Option<GatewayRuntimeHandle>` (required when `execution_mode == ExecutionMode::Unified`)
- `pub policy_epoch: Option<PolicyEpochHandle>` (required in desktop/runtime production runs; fails closed if absent outside explicit unit fixtures)
- `pub execution_mode: ExecutionMode` (snapshotted **once** at run start from `OpenAgentShell`; never re-read mid-run)
- `cancel: CancelHandle` (replaces raw `cancel: &Arc<AtomicBool>`; Legacy paths borrow `pub(crate) legacy_flag_ref(&self) -> &AtomicBool` strictly inside `openagent-runtime` — zero public `Arc<AtomicBool>` leakage, **P3**).
- `app/automations.rs:191` constructs a `CancelHandle` per scheduled job and calls `run_with_cancel_handle(&request, &policy, &cancel)` (which internally borrows `cancel.legacy_flag_ref()` strictly inside `openagent-runtime` — zero public `Arc<AtomicBool>` leakage, **P3**).

### New Internal Modules (Zero `gateway -> session|storage|mcp|process|project|permission` Edges)

```text
crates/openagent-runtime/src/
├── gateway/
│   ├── handle.rs                  (NEW, Slice 4.1 core; D7 probe/discover wired in Slice 4.11)
│   ├── target.rs                  (NEW, pub(crate) TargetSpec, OutboundRequestProfile{,Key})
│   ├── client/                    (existing, pub(crate); remove #[allow(dead_code)] at gateway/mod.rs:11 in 4.8)
│   └── recovery_types.rs          (NEW, pub(crate) LogicalRequestPolicy, LogicalRequestBudget, RetryAfter parser, ring jitter)
├── session/freehand/
│   ├── recovery/                  (NEW, pub(crate) RecoveryCoordinator, RunRecoveryBudget, RunBudgetLedger, BudgetReservation)
│   ├── persistence.rs             (NEW, pub(crate) IncrementalToolCommitter T0-T5, pre_bash_node_snapshot, per-child wave sink, TurnState rev cache)
│   ├── bridge.rs                  (NEW, pub(crate) RunEventBridge, RunEnvelope, PendingApprovalSlot, OnceTerminal)
│   └── attempt.rs                 (UPDATE: fail-closed Result, reconciled AttemptState, ToolExecutionKey + agent_scope, CAS retry)
├── mcp/
│   └── limits.rs                  (NEW, pub(super) MCP byte/line/header/depth/aggregate ByteBudget constants)
└── storage/db/
    └── migrations.rs              (UPDATE in 4.3: non-billing table-rebuild Migration v4 for attempt_records; APP_SCHEMA_VERSION = 4)
```

---

## 4. Runtime & Cancellation Ownership

```text
OpenAgentShell (apps/desktop/src/app/mod.rs)
  ├─ gateway: Option<GatewayRuntimeHandle>   (fallible start; graceful banner if unavailable)
  ├─ active_run: Option<ActiveRun>           (D5: single-active-turn composer UX; usage dedup reuses Session::applied_run_ids cap 200 — HPE-7)
  │    ├─ envelope: RunEnvelope { session_id, run_id, policy_generation }
  │    ├─ cancel: CancelHandle               (single CancelToken; NEVER raw AtomicBool::store)
  │    ├─ bridge: Arc<RunEventBridge>        (bounded timeline + dedicated approval slot + once-slot terminal)
  │    ├─ pending_approval: Option<PendingApprovalSlot> (single-use oneshot, independent of bridge queue)
  │    └─ worker_done: oneshot::Receiver<RunExitAck>
  ├─ store_writer: StoreWriter               (serialized background store.json writer)
  └─ cached_view_state: ViewCaches           (AGENTS.md, transcript size, tool schemas, write_lease_owner)
```

**Ordered Shutdown (GPUI quit hook + idempotent `Drop` fallback):**
1. Compare-and-swap `shutting_down = false -> true`.
2. Mark every `RunEventBridge` `closed = true` and `cv.notify_all()` (unblocks any worker waiting on full `ControlQueue`).
3. Call `cancel.cancel_no_unwind()` on every active turn, discovery task, automation (`automations.rs:191`), and hook (**never** `resume_unwind` inside `Drop` or shutdown — fixes `HR1-4`!).
4. Take and drop every `PendingApprovalSlot` (immediately unblocks waiting workers with `Deny`/`Cancelled`).
5. Call `gateway.shutdown(Duration::from_secs(3))` (cancels runtime-wide `CancelToken` with `cancel_no_unwind()`, drops shutdown guard, joins `"openagent-gateway-rt"` with self-thread guard; note honestly that `drop(rt)` aborts any Tokio task that did not exit cleanly — no post-abort async cleanup runs).
6. Wait up to `2s` total for active turn/automation/hook worker exit acknowledgements. **Gate step 8 on completion (`HR1-4`):** if a worker times out at `2s`, log a critical warning, do **not** drop `SqliteStore` out from under a live writer (keep `Arc<Mutex<SqliteStore>>` alive until exit or process exit), and refuse destructive `store.json` overwrite from the timed-out worker via a shared `shutting_down` check inside `StoreWriter`.
7. Call `mcp_pool.shutdown_all()` (uses per-call kill handles outside `Mutex<ServerSlot>` — zero 5-min block; bounded `wait_millis` on stdio children; honest disclaimer for blocking HTTP MCP until Phase 6).
8. Flush `StoreWriter` (bounded wait, skipping timed-out run writes), then release `LocalStore`.

**Worker Panic Contract (`ER-I19`):** Wrap the body of every turn worker (`std::thread::spawn`) in `std::panic::catch_unwind`. On panic: `BudgetReservation::drop` releases reserved tokens, cancel child `CancelToken`s via `cancel_no_unwind()`, write one `TerminalEvent::Failed { reason: "internal worker panic", .. }` into the `OnceTerminalSlot`, and send `worker_done`. Active UI updates finalize `execution_state`, lingering tool records, and session status cleanly.

**Thread Rule:** Blocking facades (`probe_*`, `discover_models`, `run_freehand_turn`, `GatewayClient::{stream,complete,probe,discover}`) MUST run on dedicated worker threads — never the GPUI UI thread and never inside any Tokio runtime (`GatewayError::ReentrantCall`). Callers of `spawn_stream_raw` MUST drop `event_rx` promptly on cancel/early exit so the Tokio task aborts and releases its admission permit (`HR1-7`).

---

## 5. Unified Model Request Execution (Main Agent & Subagents)

### `TargetSpec` & Provenance (`gateway/target.rs`)
```rust
pub(crate) struct TargetSpec {
    pub(crate) source_kind: ProviderSourceKind,  // required for HTTPS/Bifrost binding (I5)
    pub(crate) connection_id: Option<String>,    // explicit when configured; None for legacy ProviderConnection (HR1-2)
    pub(crate) target: ProviderTarget,           // provider_id, api_kind, base_url, auth_mode, preset, model_id, caps
    pub(crate) max_output_tokens: Option<u64>,   // passed into CompileOptions for Anthropic D1 headroom
    pub(crate) pricing: Option<ModelPricingMeta>,// reused by both main & subagent (no Phase 5 schema change)
    pub(crate) credential: Credential,           // redacted BearerToken / None
}
```
- **Connection provenance & fail-closed historical replay (`HR1-2`, `P1`, `HPA-4`, `HPD-1`):** Add optional additive `#[serde(default, skip_serializing_if = "Option::is_none")] pub connection_id: Option<String>` to `ProviderConnection` (`openagent-protocol/src/models/auth.rs:117-150`) and provenance carriers for sensitive `ThinkingBlock.signature` / `TextBlock` / `ToolCallBlock` `thought_signature` metadata (`opaque.rs` / `blocks.rs`). **Enforce directly inside `openagent-protocol/src/messages/compatibility.rs:131-151` (`is_block_compatible_with_provenance`)** and `continuation.rs:93-109` (`ensure_compatible(&provider_id, api_kind, connection_id)`, called from `gateway/mod.rs:614`): sensitive reasoning, encrypted metadata, and signatures replay **only** when `match (block.connection_id, target.connection_id) { (Some(a), Some(b)) if a == b => true, _ => false }` AND `provider_id`, `api_kind`, and `model_id` compatibility hold. `(None, None)`, `(Some(_), None)`, `(None, Some(_))`, and mismatched IDs all **fail closed** (omit sensitive metadata with `OmittedBlock` diagnostic; plain text, refusal, tool calls, and tool results continue replaying normally; historical files untouched).
- **`ProviderFallbackTarget` & `ContinuationState`:** `ProviderFallbackTarget` gains `source_kind` and `connection_id: Option<String>` (fixes `I5`, `ER-M7`). `ContinuationState` (`openagent-protocol/src/messages/continuation.rs:18-41,93-109`) gains additive `#[serde(default)] pub connection_id: Option<String>`, checked in `ensure_compatible` whenever present (fixes `ER-I18`; D8 keeps SQLite `ContinuationState` uncreated and historical `continuation.json` untouched).
- `CompileOptions.stateless_responses` is set explicitly to `true` for `ApiKind::OpenAiResponses` (fixes `ER-I7`, preserves **D8** `store: false` + encrypted reasoning replay).
- **`compile_checked` alias merge (`HR1-8`):** `aliases: Option<&ToolAliasMap>` stays immutable. When callers pass `Some(external_map)`, `compile_checked` **clones/extends** it into a new `Arc<ToolAliasMap>` containing `external_map ∪ options.tools ∪ historical ToolCall.name / ToolResult.tool_name`, returning an explicit `CompileError::AliasCollision` on conflict (never mutating the caller's borrow, fixing disconnected-MCP alias failures).
- `active_model_cfg` (`app/turn.rs:188-199`), `sync.rs:310-313`, and `router.rs:111-118` match strictly on `(provider_id, model_id)` — never fall back across providers (fixes `M9`, `ER-I6`, `ER-M6`).
- `stream_reasoning` UI toggle (`app/turn.rs:265-271`) controls **only** visible delta forwarding, never `CompileOptions.reasoning_mode` or wire signatures/encrypted metadata (fixes `M10`).
- `streaming == false` targets: `GatewayClient::stream` rejects pre-admission; `RecoveryCoordinator` skips non-streaming fallbacks *before* dispatch (consuming `0` attempts) or calls `complete()` when non-streaming is requested (fixes `ER-I6`).
- `CompletionResult` keeps `outcome.execution_eligibility` as the single source of truth (removes duplicate field at `client/mod.rs:389`; leaves `GatewayOutcome` at `:368` authoritative — fixes `ER-M5`, `HPD-10`, `HPF-12`).
- **`max_extension_events` (`R6`, `ER-I10`, `HR4-10`):** Change `DecoderAccounting::charge_extension` (`gateway/decoder.rs:185`) to return `Result<(), DecodeError>` instead of `bool`; Anthropic (`anthropic/decode.rs:164-169`) and OpenAI Responses (`openai_responses/decode.rs:227-232`) propagate `Err(DecodeError::LimitExceeded { limit: "max_extension_events", max })` instead of falling through to `_ => {}`.

### Partial Outcome Representation (Correction H, `I4`, `ER-I8`, `HR1-7`, `HR4-10`)
```rust
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PartialStreamSnapshot {
    pub(crate) finish_reason: Option<FinishReason>,
    pub(crate) text: String,
    pub(crate) reasoning: String,
    pub(crate) refusal: Option<String>,           // aligns with client/mod.rs:381 (HR4-10)
    pub(crate) blocks: Vec<OutputBlock>,
    pub(crate) opaque_blocks: Vec<OpaqueBlock>,
    pub(crate) tool_calls: Vec<CompletedToolCall>, // ALWAYS ineligible (Blocked)
    pub(crate) usage: NormalizedUsage,             // absent buckets stay None != Some(0)
    pub(crate) response_id: Option<String>,
    pub(crate) omitted_blocks: Vec<OmittedBlock>,
    pub(crate) bytes_received: u64,
    pub(crate) emitted_semantic_output: bool,
    pub(crate) execution_eligibility: ToolExecutionEligibility, // always Blocked on non-complete exit
}

pub(crate) struct GatewayCallFailure {
    pub(crate) error: GatewayError,
    pub(crate) partial: PartialStreamSnapshot, // populated on InlineError, cancel, EOF, LimitExceeded!
}
```
- **Both paths covered (`HR1-7`, `HR4-10`):** Fold events into `PartialStreamSnapshot` *before* returning `Err(GatewayError::inline_detailed(...))` or `LimitExceeded` in **both** streaming `runner/emit.rs:124-138` **and** non-streaming `runner/mod.rs:414-435` (`run_complete`).
- Bounded memory: `PartialStreamSnapshot` holds only data already bounded by `DecoderLimits` (`8 MiB` decoded payload cap per stream; zero unbounded retention).
- `GatewayError::Status` gains `retry_after: Option<Duration>` (fixes `I6`).

### Subagent Execution Contract (`D3`, `C8`, `I16`, `I17`, `ER-I1`, `ER-I9`, `ER-M1`, `ER-M4`, `HR1-10`, `HR2-2`)
- Routes through shared `GatewayClient::complete()` (preserving `stream: false` mock-server compatibility!) + `RecoveryCoordinator` (tighter subagent `LogicalRequestPolicy` & shared `RunRecoveryBudget`).
- **Preserves D3 strictly:** hook-free by default, `bash`-only tool surface, 3-layer recursion guard (`spawn_subagent` blocked in prompt, schema, and `subagent/bash.rs`), isolated 2-message child transcript, fail-closed `Ask` (passes `Some(tool_call_id)` fixing `ER-M1`), parent-owned `RunLeaseGuard` inheritance, no emergency compaction.
- **`Plan` mode hard-deny (`HR2-2`):** Hard-deny `SubagentMode::Write` in `PermissionMode::Plan` before wave launch (`turn/tool/extensions.rs:179-186`); route `spawn_subagent` through `resolve_tool_permission`.
- **Immediate revocation abort:** `subagent/bash.rs` returns `SubagentBashOutcome::PolicyRevoked`, which immediately breaks `run_bounded_subagent` (no continued model turns).
- **`wave.rs` cancel, per-child durability & panic fixes (`HR1-10`, `HR2-2`, `HR3R High 2`, `HPB-7`):** Check `cancel` and `PolicyEpochGate` between every chunk, **immediately before `create_dir_all`/`add_worktree`** (`wave.rs:80,107`), and between serialized non-git write workers. Note `wave.rs:46` already pre-allocates `sub_id` before `scope.spawn` — replace `filter_map(|h| h.join().ok())` at **both `wave.rs:65` AND `wave.rs:170`** (git-write workers!) so panicked workers retain their `sub_id` and emit a failed `AgentEvent::SubagentUpdate`. Pass a **per-child durable sink** so each child's `SubagentRecord` result is committed to `transcript.json` individually as it finishes (before wave join!), and thread optional `SqliteStore` into `SubagentExecCtx` for `agent_scope = sub_id` child claims (`HPB-7`).
- **Billing hygiene (no Phase 5 schema change):** pass `ctx.policy_run_id` (not `session_id` fallback), pass real `attempt` into `request_id`, fix `ER-I1` (empty/incomplete `usage` object emits `UsageSource::Estimated`, **never** `UsageSource::Provider`), always record `UsageSource::Estimated` row when provider usage absent/incomplete, propagate `self.estimated |= child.estimated` in `RunUsage::add_child_usage`, reuse `ModelPricingMeta`.
- **Output & redaction:** enforce `max_tool_result_chars` inside `subagent/bash.rs`; scrub `parent.api_key` + `extensions.secret_snapshot` across `Ok` and `Err` paths; swallow zero `atomic_write_json` errors (`ER-I16`).
- **No permit deadlock:** LLM admission permits drop after each HTTP call — never held during `bash` or child waves.

---

## 6. `RecoveryCoordinator` State Machine & Resource/Retry Budgets

### Resource & Retry Budget Table (`HR4-1`, Correction I, `D2`)

| Budget Layer | Default | Hard Cap | Shared Scope | Enforcement |
| --- | --- | --- | --- | --- |
| `LogicalRequestPolicy.max_total_attempts` | `4` | `6` | One logical model request | Counts initial + transport retry + schema strip + compaction + fallback (local `CompileError` does **not** increment) |
| `max_transport_retries_per_target` | `0` (`SelfHostedGateway`) / `2` (BYOK) | `≤ max_total - 1` | One target | Applies **strictly** to transport/429/5xx retries; does **not** block schema/compaction recovery (`HR4-2`, `HR4-6`) |
| `max_retry_after` | `30s` | `30s` | Per wait | Clamped **after** jitter to `.min(30s).min(remaining_deadline)` |
| `RunRecoveryBudget` | `48` total sends (`total_sends`, raised from `24` for long coding tasks per **G5**; counting initial + all retries + schema + compaction + fallbacks) / `3` compactions / `6` fallbacks / `120s` backoff | Configurable | Main + all subagents in run | Atomic decrement immediately before every outbound HTTP send (`HPD-3`, `G5`); graceful stop preserving history on exhaustion |
| `RunBudgetLedger` (Correction I, `P6`) | `max_session_tokens` (`0` = unlimited, matching `compaction.rs:57`) / `min(max, 50_000)` per subagent | Configured host budget | Main + concurrent subagents | Overflow-safe `checked_add`/`saturating_add`; atomic `reserve` before request, `reconcile_*` on completion/non-2xx, RAII `Drop` moves `PostDispatch` to `outstanding_uncertain_tokens` (`HPD-4`) |
| `GatewayClient` admission | `8` concurrent / `32` queued / `30s` wait | Configured | App-wide runtime | Permits drop per HTTP call — never held across tools/children |

```rust
/// RAII token/cost reservation guard owned by one logical model request (`HR4-1`, `P6`).
pub(crate) enum DispatchPhase {
    PreDispatch,  // proven zero bytes left client
    PostDispatch, // request may have reached upstream
}

pub(crate) struct BudgetReservation {
    ledger: Arc<Mutex<RunBudgetLedger>>,
    reserved_tokens: u64,
    phase: DispatchPhase,
    reconciled: bool,
}
impl BudgetReservation {
    /// Called immediately before outbound bytes are written (prevents bogus refund on cancel/panic).
    pub(crate) fn mark_dispatched(&mut self);
    /// Complete response with valid provider usage.
    pub(crate) fn reconcile_observed(mut self, actual: &NormalizedUsage);
    /// Partial stream with observed usage before cancel/error (uses `max(observed, min_estimate)`).
    pub(crate) fn reconcile_partial(mut self, observed: &NormalizedUsage, min_estimate: u64);
    /// Complete response lacking valid provider usage (local estimate).
    pub(crate) fn reconcile_estimated(mut self, estimate: u64);
}
impl Drop for BudgetReservation {
    /// P6: `PreDispatch` refunds 100%; `PostDispatch` moves `reserved_tokens` into
    /// `outstanding_uncertain_tokens` (counted against run budget so concurrent subagents cannot overspend!).
    fn drop(&mut self) { /* phase-aware reconciliation */ }
}
```

### Formal Definition: `replay_unsafe_boundary_crossed` (`HR4-4`, `HPD-9`)
`replay_unsafe_boundary_crossed` becomes permanently `true` for a logical request the instant **any** of the following occurs:
1. Any semantic stream delta is emitted OR forwarded to `sink.event_tx` (`TextDelta`, `ReasoningDelta`, `RefusalDelta`, `TextSignature`, `OpaqueBlockComplete`, `ToolCallDelta`, `ToolCallComplete`, `Finish`, or `ContinuationUpdate` — latched inside `emit.rs`/`run_complete` **before** returning `Err(InlineError | LimitExceeded)`!).
2. `AttemptState::Dispatched` is committed for any tool call triggered by the response.
3. `CancelToken::is_cancelled()`, runtime shutdown, or `RunEventBridge.closed == true`.

Once `true`, `RecoveryCoordinator` **must** emit `HardStopPartial(snapshot, err_or_cancel)` — never auto-retrying or switching fallback targets.

### State Machine (`HR4-2`, `HR4-4`, `HR4-5`, `HR4-6`)
```text
Init (single MessageStart envelope — ER-I5; capture Coordinator overall_deadline = now + turn_timeout_secs)
  └─> CheckTarget (cancel, remaining deadline, streaming cap, source_kind HTTPS, cred, continuation filter)
        ├─[invalid/non-streaming & has fallback]─> NextTarget (0 attempts consumed)
        └─[valid]─> Compile (compile_checked w/ OutboundRequestProfile; local CompileError -> HardStop, 0 attempts burned!)
                      └─> Reserve & Dispatch (increment LogicalRequestBudget + RunRecoveryBudget; BudgetReservation)
                            ├─[2xx complete]──────────────────────────> Reconcile & Succeeded(outcome)
                            ├─[2xx err / cancel / EOF / LimitExceeded]>
                            │    if replay_unsafe_boundary_crossed ───> ReconcilePartial & HardStopPartial
                            │    else if cancel ──────────────────────> ReconcilePartial & HardStopPartial(Cancelled)
                            │    else if retryable (Stream|Inline hint)> DecideRecovery(TransportRetry)
                            ├─[400 / 422]─────────────────────────────> Classify400(status, bounded_body)
                            │    ├─ stream_options (strict, !profile.no_stream_options) ──> MarkProfile & DecideRecovery(SchemaOrCompact)
                            │    ├─ reasoning_content (strict, !profile.strip_reasoning) ─> MarkOutboundOnly & DecideRecovery(SchemaOrCompact)
                            │    ├─ context_overflow (!output_limit) ─> Compact(cancel, preserve_active_batch) & DecideRecovery(SchemaOrCompact)
                            │    └─ post_tool_reject ─────────────────> HardStopPostTool(preserve_history: true)  [R2: NO rollback!]
                            ├─[429 / 5xx / Connect / Timeout(FirstByte|Idle)]─> ReconcileZeroIf4xxOrUncertain & DecideRecovery(TransportRetry)
                            ├─[Overloaded (admission timeout) | Timeout(Overall)]─> HardStopPartial (NO same-target retry! `error.rs:273` updated — `HPD-6`)
                            └─[401 / 403 / 404 / 410 / Redirect / Protocol] ─> NextTarget if fallback & budget allow, else HardStopPartial

DecideRecovery(kind):
  ├─[cancel | deadline exhausted | LogicalRequestBudget or RunRecoveryBudget exhausted]─> HardStopPartial
  ├─[kind == TransportRetry && SelfHostedGateway && !has_fallback]─> HardStopPartial
  ├─[kind == SchemaOrCompact && LogicalRequestBudget allows]─> BackoffOrImmediate -> CheckTarget (ignores max_transport_retries_per_target!)
  ├─[kind == TransportRetry && same-target transport retries remain]─> ComputeDelay -> if RetryAfter > remaining_deadline { NextTarget / HardStopPartial } else { BackoffWait -> CheckTarget }
  └─[fallback target remains]────> NextTarget -> CheckTarget
```
*(Honest note on `Timeout(FirstByte | Idle)`: both are post-write — upstream may have started billing/generating before timing out, so retrying carries duplicate-billing risk documented in §12.)*

### Strict Recovery Classifiers, `Retry-After` & Pre-Scrub (`ER-I2..I4`, `ER-M4`, `HR4-5`, `HR4-9`, `M13`, `I14`)
- **`is_context_overflow_error`:** match `"context_length_exceeded"`, `"context length"`, `"maximum context"`, `"prompt is too long"`, `"input token"`, `"exceeds the context window"`, while **explicitly rejecting** `"max_tokens"`, `"max_completion_tokens"`, `"output token"`.
- **`is_reasoning_content_error` (`HR4-9`):** match `"reasoning_content"` paired with `"unknown"|"unsupported"|"unexpected"|"extra"|"not allowed"|"unrecognized"|"invalid field"|"invalid parameter"`, while **explicitly rejecting** bare `"invalid"`, `"reasoning_effort"`, `"reasoning budget"`, `"thinking"`, and `"summary"`.
- **`try_emergency_compact` (`HR4-9`):** takes `cancel: &CancelToken`; checks cancellation before snapshot write, after compaction summary, and before atomic swap. **Invariant:** compaction **never** drops the active unanswered or just-committed tool batch.
- **No `revert_from_backup` (`R2`):** Post-tool HTTP 400/422 **never** rolls back `transcript.json`, even for `Safe` tools. Surface typed `PostToolPayloadRejected { status, redacted_error, preserve_history: true }`.
- **Pre-scrub logging (`M13`):** Redact errors with `redact_with_values` **before** `tracing::warn!` in `turn/stream/http.rs:151` and everywhere else.
- **Pre-send `mark_dispatched()` hook (`HPD-4`):** Pass an `Arc<AtomicBool>` / pre-send callback into `gateway/client/runner/mod.rs:579-620` (`send_inference_request`) triggered strictly right before `send_with_deadlines` (never before admission/endpoint validation). Rejected non-2xx HTTP 400/422/404 responses known to generate zero output tokens call `reconcile_observed(0)` explicitly inside `RecoveryCoordinator` rather than leaking into `outstanding_uncertain_tokens`.
- **`Retry-After` & jitter (`HR4-5`, `P4`, `HPD-3`, `ER-M4`, `ER-N1`):** Extract **all** `RETRY_AFTER` headers via `resp.headers().get_all(RETRY_AFTER)` in `runner/emit.rs:16-58` **before** `read_error_or_cancel` drops the response (conflicting/malformed duplicates → `None`). Parse integer delta-seconds (overflow-safe `saturating_mul`/`checked_add`) and RFC 9110 IMF-fixdate using `saturating_duration_since` + monotonic `Instant` deadlines (immune to backwards `SystemTime` jumps; past HTTP-dates → `Duration::ZERO`; unparseable/non-ASCII/RFC 850/asctime → `None`). **Minimum-delay rule (`P4`):** a valid server `Retry-After` is a **minimum requested delay** — **never** clamp it down and retry earlier! Compute `local_delay = (500ms * 2^(attempt.min(5)) + positive_jitter)` via injectable `JitterSource` (prod: `ring::rand::SystemRandom`). If `server_retry_after` is `Some(d)`: if `d > 30s || d >= remaining_deadline`, **decline this retry** (do not sleep; select eligible fallback or `HardStopPartial`); otherwise if `local_delay >= remaining_deadline`, decline retry (never wake at `0ms` left!); else sleep `d.max(local_delay.min(30s))`. Every outbound send (initial, transport retry, schema strip, compaction resend, fallback) counts against **both** `LogicalRequestBudget` (`4`/cap `6`) and `RunRecoveryBudget.total_sends`. Race wait against `CancelToken::cancelled()`.
- **`auth_header` fail-closed (`I14`):** Match `AuthHeaderMode::Bearer` explicitly; unknown `#[non_exhaustive]` variants return `Err(UnsupportedAuthMode)`.

---

## 7. Tool Execution & Permission State Machines

### Collision-Safe Identity & Two-Pass Atomic Batch Validation (Correction A, `ER-C4`, `ER-M8`, `HR2-1`)
```rust
pub struct ToolExecutionKey {
    pub run_id: RunId,
    pub agent_scope: String,    // "main" or exact subagent_id (prevents parallel subagent collisions! HR2-1)
    pub logical_turn_id: u64,   // monotonic 1-based per (run_id, agent_scope)
    pub tool_call_id: ToolCallId,
}
```
1. **`EventAccumulator::finalize`:** Collect all explicit non-empty `slot.id`s into a `BTreeSet<&str>` first. Synthesize missing IDs as `synth_{logical_turn_id}_{idx}` (appending `_1`, `_2`, ... if colliding with any explicit ID).
2. **Pass 1 (pre-dispatch, entire batch):** Reject entire batch before dispatching *any* tool if any `id` is empty/whitespace, duplicated, or exceeds `max_tool_call_slots`.
3. **Pass 2 (pre-dispatch, entire batch):** Verify `raw_arguments.is_none()`, JSON object syntax, and per-tool argument schema. Allocate slot-indexed `Vec<Option<ToolResultEntry>>` (eliminating `BTreeMap<String, String>` collision bug).

### Permission & Single-Use Approval State Machine (Correction D, `I2`, `ER-C5`, `ER-C6`, `HR2-4`)
```rust
pub struct ApprovalIdentity {
    pub session_id: SessionId,
    pub run_id: RunId,
    pub request_id: PermissionId,
    pub tool_call_id: ToolCallId,
    pub args_digest: [u8; 32],             // SHA-256 of canonical tool_name + arguments JSON (HR2-4)
    pub policy_generation: PolicyGeneration, // REQUIRED (non-Option on validated reply)
}

pub struct PendingApprovalSlot {
    pub identity: ApprovalIdentity,
    pub reply_tx: oneshot::Sender<PermissionResponse>,
}
```
- Add **`tool_call_id` and `args_digest` only** to `PermissionRequest` (`openagent-protocol/src/models/tools.rs:197-229` already defines `id`, `session_id`, `policy_generation`, `run_id` — `HPA-9`!). Add additive `#[serde(default)]` `Option<...>` fields `request_id`, `session_id`, `run_id`, `tool_call_id`, `args_digest` to `PermissionResponse` (`:47-90`, keeping existing `const fn` constructors defaulting them to `None`!).
- State transitions:
  ```text
  Pending { identity, expires_at }
    ├─(reply matches ALL 6 identity fields && live_gen == pinned)─> Resolved(decision) [single-use consumed]
    ├─(missing/None/mismatched field or stale gen)────────────────> RejectedStale (deny; fail closed!)
    ├─(CancelToken cancelled)─────────────────────────────────────> Cancelled (unblock immediately)
    ├─(live_policy_generation != pinned_generation)───────────────> Revoked (abort batch immediately)
    ├─(expires_at elapsed)────────────────────────────────────────> Expired (deny; notice)
    └─(sender dropped / UI closed)────────────────────────────────> Disconnected (deny; unblock immediately)
  ```
- **Per-call revocation linearization (`ER-C6`, `HR2-4`, `HR2-7`, `P5`):** Coordinate authorization, cancellation, and dispatch via a lightweight leaf `PolicyEpochGate` (`Arc<Mutex<PolicyEpochState>>`, held for nanoseconds of pure memory — **zero** global lock across SQLite or external I/O!):
  1. `bump_policy_generation()` acquires `policy_gate`, increments `live_generation`, drains registered in-flight `CancelToken`s, releases `policy_gate`, and calls `cancel_no_unwind()` on every drained token.
  2. Immediately before external `exec`/`spawn`/`pipe_write` (after permission validation, `PreToolUse` hooks, single-use approval consumption, and T2 durable `dispatched` claim), the worker acquires `policy_gate`, verifies `live_generation == pinned_generation && !cancel.is_cancelled()`, registers its call `CancelToken`, and releases `policy_gate`.
  3. **Honest Guarantee (Audit A):** `bump_policy_generation()` guarantees that **zero new authorization tickets** are issued after it returns, and every ticket already registered in `policy_gate` receives `cancel_no_unwind()` immediately (plus `JobObject::terminate(1)` once bound). Because `policy_gate` is released before blocking OS `CreateProcessW`/`pipe_write` syscalls (never holding a global lock across external I/O), a worker preempted by the OS between releasing `policy_gate` and entering the syscall **can** still enter the syscall after `bump_policy_generation()` returns; deterministic barriers test this window honestly rather than claiming absolute impossibility. If `policy_gate` rejects before exec starts, persist `outcome: "revoked"` (`is_error: true`, non-retryable). Already-dispatched work is cancelled best-effort and classified honestly (`OutcomeUnknown` if result cannot be confirmed; remote cancellation is **not** guaranteed).
  4. Re-check `policy_generation_is_current` + `CancelToken` before `PostToolUse` hooks and before emitting `AgentEvent::PlanUpdate` (`extensions.rs:58-63`). Thread `&CancelToken` into `config/agent/hooks.rs:88` (replacing `cancel: None`).
- **No heuristic security boundaries (`I21`, `ER-I13`, `ER-I14`, `M12`, `HR2-4`, `HR2-7`):**
  - Acquire `RunLeaseGuard` unconditionally for `bash` and MCP whenever `!Plan` (no `is_likely_mutating_bash_command` bypass at `turn/tool/bash.rs:95` or `subagent/bash.rs:59` — `HPC-5`).
  - Match literal `AllowOnce`/`AllowSession` bash grants **without `*`-stripping** (prevents a command ending in `*` from escalating into a prefix wildcard rule; `bash.rs:408,417`, `freehand/policy.rs:45-47`). **Keep scoped `mcp__<id>:*` wildcard matching solely for non-bash plugin/server defaults** (`HPC-1` — prevents breaking `ToolApprovalDefault::Deny` at `freehand/policy.rs:330-355`!), while rejecting bare `*`, `tool:*`, and empty prefix in `matching.rs:16,22,28-30`! Replace `bash:{first}*` suggestion (`tool/tools/permissions.rs:19`) with literal `bash:{command}` (or empty string disabling permanent bash rules). Never auto-approve `cargo test`, `npm test`, or prefix-wildcard shell rules without explicit word/AST boundary enforcement; label `readonly_guard.rs` clearly as best-effort UX only.
  - Hook matchers (`config/agent/hooks.rs:38-39`) use exact tool-name match or explicit glob (not `tool_name.contains(matcher)`).
  - Skills (`config/skills/discovery.rs:90-178,287`): route **all four** functions (`read_skill_instructions`, `read_skill_resource`, `list_skill_resources`, and `scan_dir:287` — `HPC-8`) through handle-based `WorkspaceFs` with strict size caps (zero canonicalize-then-reopen TOCTOU, zero symlink escape, zero unbounded read). **Approved `allowed_tools` deferral (`HR2-7`, final confirmation):** emit an explicit **user-visible `HarnessNotice`** (not merely a hidden log warning) whenever a skill declares `allowed_tools` (on both `handle_load_skill_call` and `build_active_skills_prompt:178`!); skill declarations cannot expand effective permissions; existing sandbox, trust, lease, and permission checks remain authoritative; full enforcement tracked as a mandatory **Phase 7** security carry-forward. Classify `load_skill` as `Safe` local read with `AttemptRecord` logged for audit completeness.
- **D9 / R3 Sandbox Gate (`HR2-3`):**
  - Split `trusted_appcontainer_enabled: bool` (default `false` per **R3**) from `sandbox_available` probe inside `permission/policy/resolver.rs:86-90`: only activate `SandboxRequirement::Required` on trusted Windows workspaces when `trusted_appcontainer_enabled` is explicitly enabled; **always** require `Required` for `Untrusted` workspaces and explicit `SandboxRequirement::Required`.
  - Thread `WorkspaceTrust` and `PolicyGeneration` into `mcp/stdio.rs::spawn_stdio` (`:265-273`), `config/agent/hooks.rs::run_single_hook` (`:62-70`), `apps/desktop/src/app/automations.rs:154-155`, `process/shell_exec/mod.rs:76-77`, and `session/freehand/tools.rs:175-176` (`resolve_policy`, never hand-built `HostExecution::Allowed`); explicitly document/gate `config/openai_plugins.rs:289-290`, `config/plugins/staging.rs:72-73`, and `project/git.rs:43-44` (`HPC-2`).
  - `NetworkPolicy::AllowDomains` when `sandbox_required.is_required()` returns **`Err(ProcessError::Unavailable)`** explicitly (never silently drops network to `allow_network = false` at `process_service/sandbox.rs:205`).
  - **Explicit statement:** Windows Job Objects provide process-tree lifetime termination only — **not** a security sandbox.

---

## 8. Durable Attempt Ledger, Migration v4 & Crash Consistency (`R1`, `R4`, `D6`)

### Single Authoritative `AttemptState` (fixes `ER-C1`, `HR3R Medium 4`)
```text
                         ┌──(proven pre-dispatch failure; dispatch_count == 0)──► FailedPreDispatch ("failed_pre_dispatch")
                         │
Prepared (count = 0) ────┼──(committed BEFORE bytes/exec; dispatch_count = 1)──► Dispatched (count >= 1)
                         │                                                          ├─(explicit target completion)────► Confirmed
                         │                                                          └─(timeout/EOF/cancel/flush/err)──► OutcomeUnknown
  (CAS retry UPDATE resets FailedPreDispatch/Prepared w/ count=0 back to Prepared)
```
- **Required code changes in `storage/db/types.rs` (`HR3R Medium 4`):**
  - `can_transition_to` (`:214-223`): allow `Prepared -> {Dispatched, FailedPreDispatch}`, `Dispatched -> {Confirmed, Failed, OutcomeUnknown}` (retaining post-dispatch `Failed` strictly for executed tools returning a confirmed failure with `dispatch_count >= 1` — `HPB-1`!).
  - `allows_automatic_retry` (`:254-263`): return `false` for `Dispatched`, `Confirmed`, `OutcomeUnknown`, and `Failed` when `dispatch_count >= 1` (even for `Safe`!). Return `true` only for `Prepared` / `FailedPreDispatch` (`dispatch_count == 0`) within budget.
- **Reconcile `storage/attempt/record.rs:115-145`:** rename pre-dispatch `Failed` variant to `FailedPreDispatch` so `storage/attempt` and `storage/db` share one identical state machine.
- **Historical rows (`logical_turn_id IS NULL`):** Ambiguous historical `'failed'` rows get `dispatch_count = 1` conservatively and are **never** classified as `failed_pre_dispatch` or safe-to-retry.

### Non-Billing SQLite Migration v4 — Table Rebuild (`storage/db/migrations.rs`, `HR3R Blocker 1`, `HR5-1`, `HR2-1`)
> **CRITICAL:** Do **NOT** edit `MIGRATION_1_SQL` (`migrations.rs:25-100`) — `verify_migration_history` validates `migration_checksum` (`:150-157`, `:209-224`) and any edit bricks every existing DB! Bump `APP_SCHEMA_VERSION` from `3` to `4` in `storage/db/mod.rs:25`.

```sql
-- Executed inside SqliteStore::open (WAL + TRUNCATE checkpoint + verified backup + Immediate txn).
-- Zero modifications to `billed_usage` (Phase 5 boundary strictly preserved).
-- Table rebuild is REQUIRED because SQLite cannot alter CHECK constraints (migrations.rs:47).
CREATE TABLE attempt_records_new (
    attempt_id      TEXT PRIMARY KEY,
    run_id          TEXT NOT NULL,
    agent_scope     TEXT NOT NULL DEFAULT 'main',
    logical_turn_id INTEGER,
    tool_call_id    TEXT,
    attempt_seq     INTEGER NOT NULL DEFAULT 1 CHECK (attempt_seq >= 1),
    is_latest       INTEGER NOT NULL DEFAULT 1 CHECK (is_latest IN (0, 1)),
    claim_owner     TEXT,
    claimed_at      INTEGER,
    target          TEXT NOT NULL,
    class           TEXT NOT NULL CHECK (class IN ('safe', 'idempotent', 'non_idempotent', 'unknown')),
    state           TEXT NOT NULL CHECK (state IN (
                        'prepared', 'failed_pre_dispatch', 'dispatched',
                        'confirmed', 'outcome_unknown', 'failed'
                    )),
    dispatch_count  INTEGER NOT NULL DEFAULT 0,
    idempotency_key TEXT,
    outcome_status  TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    CHECK (state != 'failed_pre_dispatch' OR dispatch_count = 0),
    CHECK (state NOT IN ('dispatched', 'confirmed', 'outcome_unknown', 'failed') OR dispatch_count >= 1)
);

INSERT INTO attempt_records_new (
    attempt_id, run_id, agent_scope, logical_turn_id, tool_call_id,
    attempt_seq, is_latest, claim_owner, claimed_at,
    target, class, state, dispatch_count, idempotency_key, outcome_status,
    created_at, updated_at
)
SELECT
    attempt_id, run_id, 'main', NULL, tool_call_id,
    1, 1, NULL, NULL,
    target, class, state,
    CASE WHEN state IN ('dispatched', 'confirmed', 'outcome_unknown', 'failed') THEN 1 ELSE 0 END,
    NULL, NULL,
    created_at, updated_at
FROM attempt_records;

DROP TABLE attempt_records;
ALTER TABLE attempt_records_new RENAME TO attempt_records;

-- Recreate legacy index dropped by table rebuild (confirmed via migrations.rs:51).
CREATE INDEX attempt_records_run_idx ON attempt_records(run_id);

-- Partial UNIQUE index enforces AT MOST ONE active/latest claim per execution key while preserving
-- all historical rows (logical_turn_id IS NULL) and all superseded retry audit rows (is_latest = 0).
CREATE UNIQUE INDEX attempt_records_exec_key_active_uniq
    ON attempt_records(run_id, agent_scope, logical_turn_id, tool_call_id)
    WHERE logical_turn_id IS NOT NULL AND tool_call_id IS NOT NULL AND is_latest = 1;

CREATE INDEX attempt_records_run_turn_idx
    ON attempt_records(run_id, agent_scope, logical_turn_id);
```
- **Preflight schema check (`P2`):** Confirmed in `storage/db/migrations.rs:25-100`: `attempt_records` has 0 foreign keys, 0 triggers, 1 index (`attempt_records_run_idx`, recreated above), and 8 columns. Migration v4 tests validate `PRAGMA foreign_key_list`, `PRAGMA index_list`, `sqlite_master` triggers, `PRAGMA table_info`, `migration_checksum` preservation, backup rollback, and interrupted-migration recovery.
- **Exclusive atomic claim & audit-preserving retry contract (`HR3R Blocker 2`, `HR2-1`, `P2`):**
  1. **Fresh execution:** `INSERT` row with `attempt_seq = 1, is_latest = 1, state = 'prepared', claim_owner = worker_id, claimed_at = now, dispatch_count = 0`.
  1b. **Post-dispatch tool failure (`HPB-1`):** Retain `Dispatched -> Failed` strictly for executed tools that returned a confirmed failure (e.g. non-zero `bash` exit, `update_plan`/`spawn_subagent` error — keeping `bash.rs:146`, `extensions.rs:58,247`, `attempt.rs:91`, `db/attempts.rs:161` aligned!), enforcing `CHECK (state != 'failed' OR dispatch_count >= 1)` and `allows_automatic_retry == false`! Distinguish clearly from `FailedPreDispatch` (`dispatch_count == 0`).
  1c. **Stranded `prepared` rows (`HPB-5`):** On startup recovery, any orphaned `state = 'prepared'` row with `dispatch_count = 0` whose `claim_owner` is dead/expired transitions to `failed_pre_dispatch` (`outcome_status = 'stranded_prepared'`), freeing `attempt_records_exec_key_active_uniq` without claiming it dispatched.
  2. **Concurrent duplicate:** Second worker hits `attempt_records_exec_key_active_uniq` → **fail-closed abort** (`AttemptDispatchError::AlreadyClaimed`). Two workers can **never** simultaneously own the same execution!
  3. **Proven pre-dispatch failure:** Owning worker CAS-updates `state = 'failed_pre_dispatch', claim_owner = NULL, dispatch_count = 0 WHERE attempt_id = ? AND claim_owner = ? AND state = 'prepared' AND dispatch_count = 0 AND is_latest = 1`.
  4. **Sequential retry (ONLY after `failed_pre_dispatch`):** Inside ONE `Immediate` transaction: (a) CAS-archive prior row `SET is_latest = 0 WHERE attempt_id = prev_id AND state = 'failed_pre_dispatch' AND dispatch_count = 0 AND is_latest = 1` (preserving complete audit history — never overwriting evidence!), (b) `INSERT` new row with `attempt_seq = prev_seq + 1, is_latest = 1, state = 'prepared', claim_owner = new_worker_id, claimed_at = now, dispatch_count = 0`. Racing retry fails step (a) (`0` rows) or hits unique index → **fail-closed abort**.
  5. **Durable dispatch claim:** Single atomic CAS `UPDATE attempt_records SET state = 'dispatched', dispatch_count = dispatch_count + 1, updated_at = ? WHERE attempt_id = ? AND claim_owner = ? AND state = 'prepared' AND dispatch_count = 0 AND is_latest = 1`. Exactly `1` row affected ⇒ sole dispatch owner! `0` rows ⇒ **abort external execution**.
  6. **Post-dispatch uncertainty / crash recovery:** Never transitions back to `prepared` or `failed_pre_dispatch`; zero auto-retry.
- **Fail-closed dispatch:** `prepare_and_dispatch_attempt` returns `Result<AttemptId, AttemptDispatchError>` (never `Option<String>`). Any SQLite lock/insert/commit failure aborts dispatch for non-idempotent tools.

### Per-Tool Incremental Persistence Protocol (`T0–T5`, **R4**, **D6**, `HR3R High 2`, `HR3R Medium 1–2`)
Every tool outcome (including `Safe` tools — no read-only coalescing initially) commits individually:
- **T0:** Atomically persist `assistant` (`canonical_blocks`, `reasoning_content`, `refusal`, `tool_calls`, `opaque_blocks`). On failure → stop (0 tools dispatched).
- **T1:** Pre-dispatch `denied`, `revoked`, `lease_conflict`, `cancelled_before_dispatch`, `skipped_guard`, or `validation_failed`: optional `FailedPreDispatch` (`dispatch_count = 0`); commit exact machine `outcome` + `attempt_id` + `name` + `is_error` into `slot[i]` and persist `transcript.json` immediately (no `INTERRUPTED_TOOL_RESULT`).
- **T2 (Step A):** SQLite `Prepared -> Dispatched` (`dispatch_count = 1`) **immediately before bytes/exec** (for MCP, after pool connect/serialize — see §9 `HR2-5`). Fail closed on DB error.
- **T3:** Execute tool. For `bash`, capture `pre_bash_node_snapshot` (the committed non-system `role:"tool"`/`assistant.tool_calls` JSON nodes `slot[0..i]` after T4 — not a bare SHA-256 hash, so per-node diffing works; fixes `HPB-6`!). For `spawn_subagent` waves, invoke the per-child durable sink immediately as each child finishes (`HR3R High 2`).
- **T4 (Step B):** Restructure `batch.rs:155-464` to commit **each** `slot[i]` inside the loop (deleting trailing coalesced `deferred_results` write at `:487-497`). For `bash`, diff `role:"tool"`/`assistant.tool_calls` nodes keyed by `tool_call_id` against `pre_bash_node_snapshot` while **explicitly whitelisting** `repair_untrusted_system_messages` (`bash.rs:217-219`, `HR3R Medium 2`); on tamper/invalid edit revert to the saved pre-bash bytes (never pre-batch `.bak`) and immediately persist security repair (`M7`). Commit `slot[i]` (`name`, `is_error`, `outcome`, `attempt_id`, `run_id`, `agent_scope`, `logical_turn_id`) and atomically persist `transcript.json` **before** dispatching `slot[i+1]`. Write error halts batch immediately.
- **T5 (Step C) & Cross-Store Failure (`P7`):** Finalize `attempt_records` (`Confirmed` / `OutcomeUnknown`). If T4 succeeded and T5 fails: (1) **preserve** the confirmed transcript outcome (never erase or overwrite); (2) **do NOT repeat** external execution; (3) record bounded `PendingReconciliation { attempt_id, key, expected_outcome }` in `TurnState` and emit `HarnessNotice`; (4) independent sibling tools with distinct `ToolExecutionKey`s may proceed *only* if `transcript.json` is healthy and SQLite accepts the new claim (if SQLite is dead/readonly, fail closed!); re-dispatch of the **same** key is strictly prohibited.
- **Reconciliation validation (`P7`):** Startup/next-turn reconciliation updates `attempt_records` from `transcript.json` **only when ALL three match**: `msg.attempt_id == row.attempt_id`, full `ToolExecutionKey` match, and valid explicit Phase-4 `outcome`. Any mismatch logs a critical integrity warning, keeps `transcript.json` untouched, and leaves `row` at `OutcomeUnknown`. `repair.rs`, `try_emergency_compact`, `restore_checkpoint`, and `bash` self-edit validation MUST NEVER fabricate or overwrite committed tool messages carrying `outcome` + `attempt_id`.

**Zero direct writes:** Remove all direct `append_tool_message`/`atomic_write_json` calls with `let _ =` from `batch.rs:106-108,383-384,395-396,416-417,428-429` and `turn/tool/extensions.rs:202,204`. Route all exits (incl. `subagent/runner.rs:105,380,469,478,536`) through checked persistence.

### Crash-Consistency Matrix & Startup Reconciliation (`ER-I15`, `HR3R Blocker 3`, `HR3R High 1`)
Every new tool message carries explicit machine fields (`outcome`, `attempt_id`, `name`, `is_error`) — reconciliation reads **`outcome` + `attempt_id` only**, **never** `content` text or `is_error` alone!

| Crash Point | `attempt_records` | `transcript.json` | Startup / Next-Turn Action | Auto-Retry? |
| --- | --- | --- | --- | --- |
| Before T0 | absent | no assistant `tool_calls` | Normal resume | N/A |
| T0 → T2 | absent or `failed_pre_dispatch` | unanswered | Insert `outcome: "cancelled_before_dispatch"` | No (user may retry) |
| T2 → T3 | `dispatched` (`count=1`) | unanswered | Mark `OutcomeUnknown`; insert `outcome: "outcome_unknown"` | **PROHIBITED** |
| T3 → T4 | `dispatched` | unanswered | Same (`OutcomeUnknown`; never pretend unexecuted) | **PROHIBITED** |
| T4 → T5 | `dispatched` | **has `outcome` + `attempt_id`** | **Transcript wins!** Reconcile `attempt_records` from recorded `outcome` (`confirmed`/`failed` → `Confirmed`; else `OutcomeUnknown`). Legacy pre-Phase-4 rows lacking `outcome` → `OutcomeUnknown` conservatively | **PROHIBITED** |
| After T5 | terminal | has real result | Consistent | Policy + user only |

### Windows NTFS Durability & Write Amplification (`ER-I16`, `M5`, `ER-M3`, `HR3R Low 1`, `HR5-5`, `HR5-9`)
- Cache `(revision, bundle_id)` in `TurnState` (refresh only on `bash` self-edit or compaction) — removes 100% of redundant per-tool full-file reads.
- Compact JSON (`serde_json::to_vec`) for active transcripts (20–40% smaller).
- **Bounded jittered retry wrapping `std::fs::rename` *before* `remove_file(&tmp_path)` (`HR5-5`):** 5 attempts (`5/15/30/60/120 ms`) strictly for transient Windows `raw_os_error() == Some(5 | 32 | 33)` (`ERROR_ACCESS_DENIED`, `ERROR_SHARING_VIOLATION`, `ERROR_LOCK_VIOLATION`) in `storage/store/files.rs:92-98`. Test deep NTFS paths near `MAX_PATH` (260 chars).
- `#[cfg(unix)]` parent-dir `sync_all()`; document NTFS temp-file `FlushFileBuffers` guarantee honestly (no fake dir-fsync claim).
- Replace non-atomic `std::fs::copy` in `backup_corrupt_transcript` (`transcript/io.rs:39-44`), `backup_corrupt_store` (`storage/store/files.rs:125-134`), `backup_before_migration` (`migrations.rs:304-318`, **asserting `checkpoint.0 == 0` on `wal_checkpoint(TRUNCATE)` and `sync_all()` — `GRB-2`!**), and **`restore_backup` (`migrations.rs:335-347`, plus post-restore `integrity_check_conn`, unlinking `-wal`/`-shm` strictly *after* staging verified replacement — `HPB-4`, `GRB-5`!)** with **`crate::store::atomic_write_file`** (`storage/store/files.rs:66`).
- Narrow `is_transcript_storage_path` (`transcript/io.rs:50-54`) to exact **`transcript.json`** (plus `transcript.json.bak` if intended) — excludes `transcript.pre-compact.*.json`, `transcript.corrupt.*.json`, and `transcript.quarantine.*.json` (`HR5-9`), explicitly wrapping `pre-compact` backups via `transcript_envelope_for_disk` (`HPB-9`).
- Benchmark N-tool batch persistence latency, transcript growth, and NTFS rename behavior (no per-token streaming fsync).

---

## 9. MCP Safety & Windows Process Lifecycle Contracts

### 9-Variant `McpRpcError` (Correction C, `C4`, `C5`, `ER-I11`, `ER-I12`, `HR2-5`)
```rust
pub(super) enum McpRpcError {
    PreWriteConnect { msg: String },          // retryable iff !Dispatched & Safe
    PreWriteSerialize { msg: String },        // retryable iff !Dispatched
    WritePartialOrFlush { msg: String },      // NEVER auto-retry -> OutcomeUnknown
    PostWriteTimeout { msg: String },         // NEVER auto-retry -> OutcomeUnknown
    PostWriteTransportClosed { msg: String }, // NEVER auto-retry -> OutcomeUnknown
    PostWriteProtocolError { msg: String },   // NEVER auto-retry -> OutcomeUnknown
    RemoteError { code: Option<i64>, msg: String }, // processed by server; no auto-retry
    Cancelled,                                // post-write -> OutcomeUnknown
    ResourceLimitExceeded { limit: &'static str, max: usize, post_write: bool },
}
```
- **T2 timing & pool retry (`HR2-5`):** Remove hidden internal retry inside `mcp/pool.rs:241-249` once `Dispatched` is recorded; either propagate `PreWrite*` out to the caller OR commit T2 `Dispatched` strictly immediately before socket/pipe write (after connect/serialize).
- **Hard limits (`mcp/limits.rs`, `HR2-8`):** `Content-Length` `4 MiB` (arbitrary **ASCII case-insensitive**, chunked `take(max+1)`, no `vec![0u8; len]`), `MAX_LINE_BYTES` `4 MiB`, `MAX_HEADER_COUNT` `32`, `MAX_HEADER_LINE_BYTES` `8 KiB`, `MAX_HTTP_BODY_BYTES` `4 MiB` (never `resp.text()`), `MAX_JSON_DEPTH` `64`, `MCP_AGGREGATE_RESPONSE_BYTES` `16 MiB` shared `ByteBudget`.
- **HTTP hardening (`HR2-5`):** `.redirect(Policy::none())`, `.retry(retry::never())`, pooled client, `next_http_id` starting at **`2`** (`mcp/http.rs:23` reserves `1` for init), strict `id == expected_id` on JSON **and** SSE (reject mismatched/`null` non-notification response IDs immediately as `PostWriteProtocolError`; remove `last_obj` fallback), explicit `McpTransportKind` match, explicit `reqwest` error mapping (`is_connect()` → `PreWriteConnect`; `is_timeout()` → `PostWriteTimeout`; `is_body()` → `PostWriteTransportClosed`).
- **Cancel/shutdown without 5-min mutex hang:** Store `Arc<CancelToken>` + `Arc<Mutex<Option<ChildKillHandle>>>` outside `Mutex<ServerSlot>`. On cancel/timeout/post-write error, kill stdio child tree via Job Object and evict slot. **Honest limitation (`HR2-5`):** blocking `reqwest::blocking::Client` HTTP MCP requests (`mcp/http.rs:108-124`, up to `300s`) cannot be aborted instantaneously on cancel/revoke until Phase 6 migrates `mcp/http.rs` off blocking `reqwest`.
- **Env & secret scoping (`ER-M1`, `HPC-4`):** Restrict `resolve_secret_var` (`mcp/config.rs:73-98`) strictly to scoped `plugin:<id>:<ENV>` / `mcp:<id>:<ENV>` keys (removing **both** unscoped `secrets.get(name)` at `:91-93` and unscoped `std::env::var(name)` fallback at `:94-97` unless explicitly allowlisted/declared with a scoped grant).

### Windows `PipedProcess` & `run_with_cancel_relay` (`R3`, `I7`, `I8`, `M1–M3`, `HR2-6`, `HR5-6`, `HR2-8`)
- **`process_service/sandbox.rs:220-245`:** Add RAII `struct SetDoneGuard(&AtomicBool)` dropping to `done.store(true, Ordering::Relaxed)` so panics inside `thread::scope` never deadlock `relay.join()`.
- **`openagent-sandbox-windows/src/handles.rs`:**
  - Add `PipePair::new_stdin()` clearing `HANDLE_FLAG_INHERIT` on the write end immediately (`HR2-6`). Reuse `AttrList::new_handle_list([stdin_r, stdout_w, stderr_w])` and `JobObject::new_kill_on_close()`.
  - Add armed **`Drop` terminate** on `ChildProcess` (`handles.rs:424-480`) so a panic between `CreateProcessW(CREATE_SUSPENDED)` and `job.assign` never leaks a suspended child (`HR2-6`).
- **`openagent-sandbox-windows/src/process.rs`:** Add `spawn_host_in_job(cmd: &HostPipedCommand) -> Result<HostPipedChild, HostSpawnError>` (preserving `Spawn` vs `Io`/`Job` error kind, validating `program`, `args`, AND `cmd.cwd` for embedded `\0` in **both** `process_service/env.rs:58-97` and `run_host_in_job`/`run_scoped`, assigning suspended child to Job Object before `resume()`, dropping child-side pipe ends immediately). Call **`job.terminate(1)` unconditionally** on both `kill_tree()` and `HostPipedChild::drop` so grandchildren holding `stdout` open never survive parent exit (`HR5-6`). Expose safe `PipedStdin`/`PipedStdout`/`PipedStderr` wrappers (zero `unsafe` in `openagent-runtime`).
- **`host.rs` & `mcp/stdio.rs`:** Route Windows `spawn_piped` through `spawn_host_in_job` (retiring `taskkill` on Windows); delete dead `#[cfg(target_os = "windows")]` block at `host.rs:143-147`; replace unbounded `self.child.wait()` (`mcp/stdio.rs:236-237`) with bounded `wait_millis(POST_KILL_WAIT_MS)` (`HR2-6`).
- **Honest scope statement:** `ProcessService::admit_piped` continues failing closed (`ProcessError::Unavailable`) whenever `policy.sandbox_required.is_required()` is true.

---

## 10. Canonical Transcript & Native Multimodal Tool Results (`D4`, `D8`, `I9–I11`, `I19`, `ER-I17`, `HR3R Blocker 3`, `HR4-3`, `HR4-7`, `HR4-8`)

- **Add `ContentBlock::Refusal(RefusalBlock)`** (`pub struct RefusalBlock { pub text: String }`, rejecting empty-only? allow empty string normalized or non-empty) to `openagent-protocol/src/messages/blocks.rs:558`. **Update all 5 match sites explicitly (`HR4-7`):** `conversation.rs:266-269` (exhaustive), `anthropic.rs`, `openai_chat.rs`, `openai_responses.rs`, and `gemini.rs` (remove silent `_ => {}` catch-alls; emit wire refusal where supported or append `OmittedBlock` diagnostic).
- **Additive `canonical_blocks: Option<Vec<ContentBlock>>`** on assistant transcript messages alongside v2 flat fields (`content`, `reasoning_content` always persisted fixing `I9`/`I19`, `refusal`, `tool_calls`, `opaque_blocks`).
- **Reader precedence (`convert.rs`):** `canonical_blocks` → legacy `output_blocks` (converting `OutputBlock::Refusal`, never dropping) → flat fields (reading both `is_error` and `isError`, never silently dropping empty `tool_call_id` or blanking oversized structured JSON — fixes `ER-I17`).
- **`append_tool_message` (`transcript/init.rs:168-182`, `HR3R Blocker 3`, `HPB-2`, `HPB-8`):** Persist explicit machine fields: `name` (`toolName`), `is_error`, `outcome` (`"confirmed"|"failed"|"outcome_unknown"|"denied"|"revoked"|"lease_conflict"|"skipped"|"cancelled_before_dispatch"|"validation_failed"`), `attempt_id: Option<String>`, AND **`run_id`, `agent_scope`, `logical_turn_id`** (`#[serde(default)]`, required for `P7` triple-match reconciliation!). Historical tool messages lacking `outcome` remain readable via `#[serde(default)]` (`legacy_unknown_outcome`, never retried).
- **Bounded per-block `OmittedBlock` notices (`I11`):** Emit up to `20` structured entries (`provider_id`, `api_kind`, `block_kind`, `reason`) + remainder count.
- **Non-destructive `repair.rs` (`I3`, `HR3R Medium 3`):** Return `RepairReport` (capped at `32` diagnostics). Move orphan and duplicate `role:"tool"` messages and duplicate `assistant.tool_calls[].id` entries to `transcript.quarantine.<ts>.json` via `atomic_write_bytes`. **"Real" result definition:** `outcome ∈ {"confirmed", "failed"}` **and** matching `attempt_records` row with `dispatch_count >= 1` (never key on spoofable `INTERRUPTED_TOOL_RESULT` text!). Fill dangling calls with truthful attempt-aware `outcome` + `name` + `is_error: true`. Distinguish guard-skipped calls (`outcome: "skipped"`) from interrupted calls (`M6`; update `loop_limits_and_repair.rs:171`).

### `ToolResultContent` Option A (`openagent-protocol/src/messages/blocks.rs:412`)
```rust
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum ToolResultContent {
    Text(String),
    Blocks(Vec<ToolResultPart>), // strict Deserialize rejects empty vec `[]` (HR4-7)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolResultPart {
    Text { text: String },
    Image { source: ImageSource },
}
```
- Custom strict `Deserialize` inspecting string vs array directly (dup-key rejection, **rejects empty `Blocks([])`**, actionable errors). Provide compatibility helper `as_text()` for existing Rust callers affected by changing `ToolResultBlock.content: String` → `ToolResultContent` (`HR4-7`).
- **Verified official wire representations (capability-gated via `supports_multimodal_tool_result`, default `false`):**
  - **Anthropic Messages:** `tool_result.content` array of `text` + `image` (`source: { type: "base64", media_type, data }` raw base64, no data-URI prefix; `tool_result` precedes user text).
  - **OpenAI Responses:** `function_call_output.output` array of `input_text` + `input_image` (`image_url` data URI; `detail`).
  - **Gemini `generateContent` (`HR4-8`):** `functionResponse.parts` array with `inlineData: { mimeType, data }`, **gated strictly to Gemini 3+ models** (older 1.5/2.x return HTTP 400!), always keeping the sibling `response` object on `functionResponse`.
  - **OpenAI Chat Completions (`HR4-7`, `P8`):** `role:"tool"` **rejects** `image_url` with HTTP 400 — **never** silently treat downgraded image tool results as successful text-only results! When `CompileOptions.require_lossless_tool_results == true`, return typed `CompileError::UnsupportedMultimodalToolResult` (no request sent). Otherwise retain **all `Text` parts**, insert placeholder text naming omitted image count, emit `ConversionDiagnostic::UnsupportedMultimodalToolResult` + `ToolResultRepresentation::PartialUnsupportedMedia { omitted_images, reason }`, and surface a **user-visible `HarnessNotice`** distinguishing partial representation from complete tool-result delivery. **Never** synthesize a reordered `user` message! Original canonical `ToolResultContent::Blocks` stays preserved in `transcript.json`.
- **Reconciled bounds & security (`HR3R High 3`, `HR4-3`, `HPD-5`):**
  - `MAX_TOOL_RESULT_SERIALIZED_BYTES = 256 KiB` (`convert.rs:16`) applies **strictly to text parts and JSON metadata** (never blanks valid image attachments).
  - Image attachments are budgeted in **base64 wire bytes**: max `16` parts/result, `4` images/result, `1 MiB` decoded (`≈ 1.33 MiB` base64) per image, **`6 MiB` aggregate base64 wire bytes per turn**. **Plus explicit aggregate outbound request cap (`HPD-5`):** enforce `MAX_OUTBOUND_REQUEST_BYTES = 8 MiB` on `serde_json::to_vec(&req.compiled.body)` at `runner/mod.rs:584` before `req.send()` (failing cleanly with typed `RequestTooLarge` before hitting HTTP!). Carry `tool_result_representation: ToolResultRepresentation` on `CompiledProviderRequest` so callers always emit `HarnessNotice` on `PartialUnsupportedMedia`.
  - MIME allowlist `image/{png,jpeg,webp,gif}` (reject `image/svg+xml`); enforce base64 decode & `MAX_JSON_DEPTH = 64` before full allocation; **zero automatic remote URL fetching**; never regex-redact base64 blobs and always scrub base64 payloads & credentials from telemetry/crash reports. Add strict multimodal array & `source` validation to `transcript/validate.rs:17-38` (`ER-M2`).

---

## 11. GPUI Bounded Event Bridge Architecture (`D5`, `C9`, `C10`, `ER-C7`, `ER-C8`, `ER-I19`, `HR5-2`, `HR5-3`, `HR5-7`)

```text
Tokio thread (openagent-gateway-rt)
  └─ GatewayClient::spawn_stream_raw() [bounded 256 slots + 8/32 MiB byte budget; never blocks on UI]
       │
Worker thread (std::thread::spawn + catch_unwind)
  ├─ Drops CompositeEventTicket IMMEDIATELY on receive
  ├─ Updates authoritative lossless worker accumulator
  └─ Pushes BridgeItem into Arc<RunEventBridge>:
       • timeline: VecDeque<BridgeItem>  (FIFO; single queue preserves exact ordering)
           - Delta { message_id, kind: Text|Reasoning|Refusal, text } (coalesce tail only if same msg+kind & <= 64 KiB)
           - Control(ControlEvent)  // StateChange (edge-triggered!), MessageStart, ToolUpdate,
                                    // PlanUpdate, SubagentUpdate, HookExecuted (session+run scoped),
                                    // WorkspaceMutated, MessageEnd, HarnessNotice
           Byte accounting: UTF-8 `len` + bounded record cap; MAX_CONTROL_ITEMS = 128,
                            MAX_BRIDGE_BYTES = 4 MiB/run, AGGREGATE_UI_BRIDGE_BYTES = 16 MiB app-wide.
                            Oversized delta bursts set preview_truncated=true; oversized ToolUpdate
                            display payloads truncate/spill display-only (transcript.json stays lossless! HR5-3).
                            MessageEnd reconciles preview_truncated=true views against persisted transcript.
       • approval: Option<PermissionNeeded>  // DEDICATED SLOT: bypasses ControlQueue saturation (HR5-3)
       • terminal: Option<TerminalEvent>     // ONCE-SLOT: bypasses capacity limits, drained strictly AFTER timeline
       • closed: bool                        // false on Stop (lets outcomes flush); true on delete/quit/UI-drop
```

- **Full-`ControlQueue` deadlock freedom & admission note (`HR5-7`):** Tokio never waits on `RunEventBridge`. UI pump never blocks on worker thread. Approval request uses dedicated `approval` slot and reply uses separate single-use `oneshot`. **Honest note:** if a minimized/paused UI stops draining `ControlQueue`, the worker blocks on `ControlQueue` and can hold 1 of 8 app-wide LLM admission permits until cancel or stall timeout. If `bridge.closed` arrives without a `TerminalEvent`, the UI defensively sets `AgentExecutionState::Error` and calls `finalize_lingering_tools` (`app/turn.rs:426-435`).
- **Identity fencing (`RunEnvelope { session_id, run_id, policy_generation, seq }`, `HR5-2`, `HPE-6`, `HPE-7`):** Only `active_run_match` modifies `streaming`, `execution_state`, `active_run`, `pending_approval`, or approval card. `Finished` mutates `data.allow_rules` and calls `bump_policy_generation` **only** when `env.run_id == active_run.run_id`, `env.policy_generation == live_gen`, `!cancelled`, and session still exists. **Always** finalize `Interrupted` + `sess.last_state` + lingering tools on `stop_streaming` or matching-`run_id` `Finished` (even when `cancelled == true` — `HPE-6`!). Reuse `Session::applied_run_ids` (`MAX_APPLIED_RUN_IDS = 200`, `openagent-protocol/src/models/usage.rs:9`) instead of a duplicate shell-level `BoundedSet(1,024)` (`HPE-7`). `HookExecuted` scoped by `(session_id, run_id)` (`ER-M6`).
- **Safe `delete_session` & `restore_checkpoint` (`ER-C8`, `HR5-3`):** Stop active worker, transition session to `pending-delete`/`pending-restore` (rejecting `send_prompt` immediately!), wait off-UI-thread for `worker_done` (bounded wait). **On timeout:** refuse delete/restore with an error banner — **never** delete `session_dir` or overwrite `transcript.json` while a worker may still write!
- **UI-thread I/O removal:** Cache `AGENTS.md`, transcript size, `tool_schemas`, and `write_lease_owner`; move `read_git_status_full` to debounced background task with workspace-gen token; serialize `store.save()` / `set_messages()` onto `StoreWriter`. Add `AgentEvent::Refusal` (`M8`), fix `workspace.rs:17-43` ordering (`ER-M6`), trim `streaming_presentation.rs` ≥1 line (`M15`, currently 800 lines). Preserve single-active-turn composer UX (`D5`).

---

## 12. Discovery, Health & Cross-Component Invariants (`D7`, `I12`, `I13`, `M11`, `HR1-5`, `HR1-9`)

- **Liveness vs readiness (`D7`, `HR1-5`):** Split `discovery::health_endpoint` (`discovery.rs:40-54,84`) into:
  - `liveness_endpoint`: `SelfHostedGateway` `{root}/health` or `ManagedBackend` `{origin}/healthz` (`backend/server.mjs:441`) with `Credential::None` (`16 KiB` cap).
  - `readiness_endpoint`: `ManagedBackend` `{origin}/v1/health` (`backend/server.mjs:468`) with optional Bearer (never sent to `SelfHostedGateway`!).
  - Both enforce `validate_matching_origin` and `redirect::Policy::none()`.
- **`managed.rs:161,266`:** Replace unbounded `response.json()` with `read_bounded_managed_bytes(resp, 64 * 1024)`.
- **`discovery.rs:304-320` & `run_discover` (`HR1-10`):** Stop overwriting 7 capability flags (incl. `reasoning`) to `false` when `supported_parameters` omits OpenRouter-specific names; thread `provider_id`, `provider_name`, and `provider_discovery` tracing span; align discovery body cap to `min(4 MiB, max_complete_body_bytes)` (`limits.rs:87` = `8 MiB`, `runner/mod.rs:212`).
- **Cross-component invariants & complete lock ordering (`HR1-9`):**
  1. Total lock order (`HPE-1`, `HPC-3`, `GRB-3`): `OpenAgentShell` (UI) → `RunBudgetLedger` → `RunRecoveryBudget` → `RunEventBridge` (polled/drained by UI; never held across UI callbacks) → `SqliteWriterHandle` (never awaited while holding `RunEventBridge` or UI locks; `RunLeaseGuard::drop` uses non-blocking `try_send`!) → `StoreWriter` → `GatewayRuntime::stopped_mu` → `GatewayRuntime::inner` → `McpConnectionPool::slots` → per-server `McpSlot` (never hold `McpSlot` across kill/shutdown I/O; `shutdown_all`/`shutdown_server` use `try_lock()` for busy HTTP slots — `HPE-3`!) → `PolicyEpochGate` (pure-memory ~50ns leaf lock; never held across SQLite or external I/O!) → `CancelToken::waiters` (strict leaf lock, released before `wake()`).
  2. Never hold LLM admission permits across tool execution or child waves.
  3. Zero unbounded queues, payloads, partial outcomes, or retry loops.
  4. Cancellation wakeups exclusively via `CancelToken::cancel()` (`cancel_no_unwind()` in `Drop`/shutdown).
  5. **Honest limitations:** Cannot guarantee upstream exactly-once execution or external side-effect reversal, instant physical socket FIN across proxies/OSes, control over Bifrost internal retry counts, instantaneous abort of blocking HTTP MCP calls prior to Phase 6, or zero admission-permit hold during a stalled/minimized UI until cancel/stall timeout (`HR5-7`).

---

## 13. Dependency-Aware 12-Slice Implementation Plan (Reordered — Zero Forward Deps, `HR1-3`)

*(Every slice compiles cleanly and has independent tests; `4.1–4.5` are hard prerequisites before traffic cutover.)*

1. **4.1 Execution identity, `CancelHandle`, `GatewayRuntimeHandle`, `ExecutionMode` & turn signature** — core opaque facade (`gateway/handle.rs`; `probe_*`/`discover_models` added in `4.11`), `CancelHandle::{cancel, cancel_no_unwind, is_cancelled, observer}` + `CancelObserver` + crate-private `legacy_flag_ref()` (**P3**), `FreehandTurnConfig`/`run_freehand_turn` handle + `ExecutionMode` snapshot, `ToolExecutionKey` (`agent_scope`), provider-scoped `active_model_cfg`/`resolve_context_limit`/`sync.rs`, `stream_reasoning` decoupling, `workspace.rs` order fix, `automations.rs` `CancelHandle`.
2. **4.2 Windows process & `PipedProcess` Job Object safety (`R3`)** *(moved before MCP kill handles!)* — `run_with_cancel_relay` drop guard, `PipePair::new_stdin` (clear `HANDLE_FLAG_INHERIT`), `ChildProcess` armed `Drop`, `spawn_host_in_job`, unconditional `job.terminate(1)`, safe `PipedStdin`/`PipedStdout`, `PipedProcess` Windows migration, bounded `wait_millis`, `ProcessError::Spawn`, `validate_request` + `cmd.cwd` NUL check, delete dead `#[cfg]`.
3. **4.3 Transcript durability & `AttemptState` Migration v4 (`R1`, `R4`, `D6`)** *(moved before MCP `OutcomeUnknown`!)* — unified `AttemptState` (`failed_pre_dispatch`, `can_transition_to`, `allows_automatic_retry`), table-rebuild Migration v4 (`APP_SCHEMA_VERSION = 4`, `agent_scope`, `dispatch_count`, CAS retry `UPDATE`, `MIGRATION_1_SQL` untouched), fail-closed `prepare_and_dispatch_attempt`, explicit `outcome`+`attempt_id`+`name`+`is_error` on `append_tool_message`, startup attempt reconciliation, T0–T5 per-tool incremental persistence + per-child wave sink (zero direct writes, zero `let _ =`), `pre_bash_node_snapshot` + whitelisted `repair_untrusted_system_messages` diff, cached `(revision, bundle_id)`, compact JSON, Windows `5|32|33` rename retry before unlink, safe `repair.rs` quarantine, `M-12`, `M-14`, `M4`/`M6`/`M7`, `subagent/runner.rs` checked writes, atomic backups, `is_transcript_storage_path` narrowed to `transcript.json`.
4. **4.4 Permission, MCP & tool-dispatch safety (`R3`, `D9`)** — `PermissionRequest`/`PermissionResponse` 6-field identity (`args_digest`) + single-use `PendingApprovalSlot` (runtime type here; UI wiring in `4.10`) + `== Some(pinned)`, literal bash grants (no `*`-strip, drop `bash:{first}*`), per-call + post-`PreToolUse` + pre-`PostToolUse` + pre-`PlanUpdate` revocation check, `hooks.rs:88` `&CancelToken`, `Plan`-mode `spawn_subagent(mode:"write")` hard deny, `resolver.rs` `trusted_appcontainer_enabled` split + threaded `WorkspaceTrust`/`PolicyGeneration` in `hooks.rs`/`mcp/stdio.rs` + `AllowDomains` `Err(Unavailable)`, unconditional `!Plan` lease, two-pass batch validation + `EventAccumulator` synth ID fix (`ER-C4`), 9-variant `McpRpcError` (remove hidden pool retry after `Dispatched`, `reqwest` error mapping, `next_http_id = 2`, reject mismatched/`null` IDs) + `4/16 MiB` + depth `64` + redirect/retry + Job Object kill handles (from `4.2`!) + `mcp/config.rs` env scoping, hook exact matcher, skill `WorkspaceFs` bounds + `allowed_tools` deferral warning + `load_skill` logging.
5. **4.5 `GatewayClient` production prerequisites (`R6`)** — `auth_header` fail-closed, `GatewayError::Status.retry_after`, `PartialStreamSnapshot` (incl. `InlineError` in **both** `emit.rs` and `run_complete`!), `TargetSpec` + `ProviderConnection.connection_id: Option<String>` + `ProviderFallbackTarget.{source_kind, connection_id}` + `ContinuationState.connection_id`, `charge_extension -> Result` + `max_extension_events` explicit `LimitExceeded`, `compile_checked` cloned-map alias merge, `stateless_responses: true`, `CompletionResult` dedup.
6. **4.6 Canonical transcript & native multimodal `ToolResultContent` (`D4`, `D8`)** — `ContentBlock::Refusal(RefusalBlock)` across all 5 match sites, additive `canonical_blocks`, `convert.rs` `isError`/empty-id/oversized fixes, `ToolResultContent` Option A + custom strict `Deserialize` (rejects `[]`) + `as_text()` helper + verified Anthropic/Responses/**Gemini 3+**-gated compilers + OpenAI Chat text-preserving diagnostic + `256 KiB` text-only / `6 MiB` base64 wire caps + MIME/depth/SSRF/telemetry bounds + `validate_content` multimodal bounds.
7. **4.7 `RecoveryCoordinator` & retry/resource budgets (`R2`, `D2`)** — retire automatic post-tool rollback, formal `replay_unsafe_boundary_crossed`, Coordinator `overall_deadline`, `compile_checked` before budget bump, `SelfHostedGateway` schema/compaction recovery fix, strict `is_context_overflow_error`/`is_reasoning_content_error`, cancel-aware `try_emergency_compact` (preserving active tool batch), `LogicalRequestBudget` (`4`/cap `6`), `RunRecoveryBudget`, `RunBudgetLedger` + RAII `BudgetReservation`, `RETRY_AFTER` header extraction before drop + IMF-fixdate/past-date + clamp-after-jitter, single `MessageStart`/`MessageEnd`, pre-scrub `http.rs:151` log.
8. **4.8 Main-agent migration onto `Unified` mode (`R5`)** — behind `ExecutionMode` (default stays `Legacy` with `4.2–4.4` mandatory invariants enforced), `turn_timeout_secs` → `overall_deadline`, `AgentEvent::Refusal`, edge-triggered `StateChange`, remove `#[allow(dead_code)]` on `gateway/mod.rs:11`.
9. **4.9 Subagent migration onto `Unified` mode (`D3`)** — shared `GatewayClient::complete()` + `RecoveryCoordinator` + `RunBudgetLedger`, hook-free + immediate revocation abort, `wave.rs` cancel/revoke/panic `sub_id` retention (fix `filter_map`), billing hygiene (`policy_run_id`, `attempt`, `UsageSource::Estimated`, `ER-I1`, `child.estimated`, pricing), inner bash char cap, full secret scrubbing.
10. **4.10 Bounded GPUI event bridge (`D5`)** — `RunEventBridge` (dedicated `approval` slot + `OnceTerminalSlot` + display-only `ToolUpdate` truncation + `MessageEnd` reconcile), `RunEnvelope` + `run_id` `Finished` fencing + `applied_run_ids`, `ER-C8` `pending-delete`/`pending-restore` + timeout refusal, disconnect-without-terminal fallback, `catch_unwind` worker wrapper, UI-thread I/O removal + `StoreWriter`, trim `streaming_presentation.rs` ≥1 line.
11. **4.11 Discovery, D7 health & ordered shutdown** — `probe_provider_liveness` (`/healthz` | `{root}/health`) vs `probe_provider_readiness` (`/v1/health`), `managed.rs:161,266` bounded reads, `supported_parameters` & `run_discover` fixes, GPUI quit hook + ordered shutdown (gated `StoreWriter` teardown).
12. **4.12 End-to-end integration, regression & controlled cutover (`R5`, `R6`)** — `crates/openagent-runtime/tests/phase4_integration.rs` + `apps/desktop/src/app/tests/` target, 11/11 `DecoderLimits` paired fixtures, v3→v4 migration fixture test, historical `OpaqueBlock` + real `freehand` `continuation.json` + v1→v2 backup tests, fix `ER-I9` subagent mock, NTFS latency/`MAX_PATH` benchmark, opt-in live Bifrost e2e smoke, isolated desktop smoke, **flip default `ExecutionMode` to `Unified` only after all gates pass**.

---

## 14. Complete 91-Finding Traceability Matrix

| Slice | Baseline (54: `C1..C11`, `I1..I21`, `M1..M16`, `N1..N6`) | Eng-Review (37: `ER-C1..C8`, `ER-I1..I19`, `ER-M1..ER-M8`, `ER-N1..ER-N2`) |
| --- | --- | --- |
| **4.1** | `I1`, `M9`, `M10`, `N1`, `N2`, `N3` | `ER-I18` (facade), `ER-M6`, `ER-M7` |
| **4.2** | `I7`, `I8`, `M1`, `M2`, `M3` | — |
| **4.3** | `C1`, `C2`, `I3`, `I9`, `I11`, `I18` (`UNIQUE`/fail-open), `I19`, `M4`, `M5`, `M6`, `M7` | `ER-C1`, `ER-C2`, `ER-C3`, `ER-I15`, `ER-I16`, `ER-M2` (path), `ER-M3` |
| **4.4** | `C4`, `C5`, `I2` (core & `PendingApprovalSlot` type), `I18` (MCP/batch), `I21`, `M12`, `M13` (`subagent/bash`) | `ER-C4`, `ER-C5`, `ER-C6`, `ER-I11`, `ER-I12`, `ER-I13`, `ER-I14`, `ER-M1`, `ER-M8` (`batch.rs`) |
| **4.5** | `C6`, `I4` (`GatewayClient`), `I5`, `I6`, `I14` | `ER-I7`, `ER-I8`, `ER-I10`, `ER-I18` (`aliases`/`conn`), `ER-M5` (`CompletionResult`) |
| **4.6** | `I10`, `N6` (D4 wire) | `ER-I17`, `ER-M2` (`validate_content`) |
| **4.7** | `C3`, `C7`, `C11`, `M13` (`http.rs:151`), `N4` | `ER-I2`, `ER-I3`, `ER-I4`, `ER-I5`, `ER-I6`, `ER-M4` (`Retry-After`/sleep), `ER-N1`, `ER-N2` |
| **4.8** | `C6` (wired), `M8`, `M14`, `N2` (`mod.rs:11`) | — |
| **4.9** | `C8`, `I16`, `I17`, `N5` | `ER-I1`, `ER-M4` (subagent body) |
| **4.10** | `C9`, `C10`, `I2` (UI approval slot wiring), `M15` | `ER-C7`, `ER-C8`, `ER-I19` (`catch_unwind`/sync I/O/timeout) |
| **4.11** | `I12`, `I13`, `I15` (bypassed), `M11` | `ER-I18` (`Drop`), `ER-I19` (quit), `ER-M5` (`run_discover`) |
| **4.12** | `I20` (11/11 `DecoderLimits`), `M16` | `ER-I9`, `ER-M8` (integration binary) |

*Total unique findings verified: **11+21+16+6 = 54** baseline + **8+19+8+2 = 37** eng-review = **91/91** (19 Critical, 40 Important, 24 Minor, 8 Informational).*

---

## 15. Integration & Acceptance Test Strategy

Four strictly separated tiers (never conflate isolated fixtures with live runtime proof):

- **Tier (a) — Unit & Decoder Fixtures (`src/**/tests/`):** 11/11 `DecoderLimits` exact-cap + cap+1 fixtures (incl. `max_extension_events` `LimitExceeded`); D4 MIME/wire-byte/depth/SSRF/strict-serde (`[]` rejected)/Gemini 3+ gate/Chat text-preserving diagnostic; `ContentBlock::Refusal` all 5 match sites; `ToolAliasMap` clone-merge; `repair.rs` quarantine keyed on `outcome`+`attempt_id`; `auth_header`; `Retry-After` int+IMF-fixdate+past-date+clamp-after-jitter; `AttemptState`; `LogicalRequestBudget` & `BudgetReservation::drop`.
- **Tier (b1) — Runtime Integration Binary (`crates/openagent-runtime/tests/phase4_integration.rs`, `-j 1` to avoid Windows `os error 1455`):** Real main-agent & subagent execution via `GatewayClient` across all 4 `ApiKind`s (streaming & non-streaming multi-turn); approval/deny/revoke/`None`/single-use/`args_digest`/post-`PreToolUse` re-check; `Plan`-mode `spawn_subagent(mode:"write")` hard deny; parallel subagent `agent_scope` uniqueness + CAS retry vs duplicate `UNIQUE` abort; **v3→v4 migration upgrade fixture** with legacy `'failed'`/`'dispatched'` rows, backup verification, `CHECK` enforcement, and `NULL` preservation (`HR5-8`); MCP post-write `OutcomeUnknown` & ASCII case-insensitive `Content-Length` & mismatched `id`; crash injection at every T0–T5 boundary + per-child wave sink + `pre_bash_node_snapshot` + whitelisted `repair_untrusted_system_messages`; historical `OpaqueBlock` + real `freehand` `continuation.json` + v1→v2 backup; D4 multimodal + Chat downgrade; refusal & signed/encrypted reasoning replay; partial output persistence (`stream()` + `complete()` `InlineError`); retry/fallback/run-wide budgets (`4`/cap `6`, Bifrost `0` transport while schema/compaction works); concurrent subagent `RunBudgetLedger` + `8/32` saturation; `RunEventBridge` bounds/dedicated approval slot/disconnect-without-terminal; `run_with_cancel_relay` panic unwind (`<1s`); `PipedProcess` grandchild tree kill (`<2s`); fixed `ER-I9` subagent mock asserting `SubagentStatus::Completed`; NTFS D6 persistence/`5|32|33` rename/`MAX_PATH` benchmark.
- **Tier (b2) — Desktop Integration Tests (`apps/desktop/src/app/tests/`, `HR5-4`):** Real `OpenAgentShell` tests for `ER-C7` (`Finished` fencing with Run A/Run B `run_id` + `applied_run_ids`), `ER-C8` (`pending-delete`/`pending-restore` rejecting `send_prompt` + timeout refusal), `HookExecuted` `(session_id, run_id)` scoping, and ordered shutdown (incl. timed-out worker teardown gate).
- **Tier (c) — Direct HTTP Probes (local TCP mocks):** slow-drip error-body timeout, stalled SSE (zero thread leak), `Retry-After` header extraction before drain, redirect rejection, header denylist, D7 `/healthz` vs `/v1/health`.
- **Tier (d) — Authenticated Live Bifrost E2E Smoke (`#[ignore]`, `OPENAGENT_LIVE_BIFROST_SMOKE=1`):** Loopback `BIFROST_VIRTUAL_KEY` executing real `run_freehand_turn` (streaming + tool call + subagent `complete()`), zero secret leakage, clean cancel, observed retries. Plus isolated `cua-driver` desktop smoke test (temp `APPDATA`, real user data untouched). **Direct vendor-native BYOK remains a mandatory Phase 8 gate.**

---

## 16. Independent Hostile Design Review Results & Dispositions

All **5** independent read-only hostile design reviews completed and were cross-checked directly against repository source (**48 findings: 9 Blockers, 17 High, 16 Medium, 6 Low**). Zero Blocker or High findings remain open.

| Track | Reviewer | Counts (B/H/M/L) | Finding Dispositions |
| --- | --- | --- | --- |
| **1 — Runtime Arch & Ordering** | `Hostile Reviewer 1R` | 2 / 4 / 3 / 1 | **RESOLVED:** `HR1-1` (B) → §3 `FreehandTurnConfig`/`run_freehand_turn`/`CancelHandle` (`CancelObserver` + crate-private `legacy_flag_ref()`, tightened by **P3**); `HR1-2` (B) → §5 `TargetSpec.connection_id: Option<String>` + `ProviderConnection`/`ContinuationState`; `HR1-3` (H) → §13 reordered `4.2`/`4.3`/`4.4` + reconciled `PendingApprovalSlot` & `probe_*`; `HR1-4` (H) → §4 `cancel_no_unwind()` + `drop(rt)` note + gated `StoreWriter` teardown; `HR1-5` (H) → §3 6 public types + `Option<BearerToken>` + §12 `liveness_endpoint`/`readiness_endpoint`; `HR1-6` (H) → §2 `R5` explicit `Legacy` invariants; `HR1-7` (M) → §5 `run_complete` `InlineError` + `event_rx` drop note; `HR1-8` (M) → §5 clone/extend `&ToolAliasMap`; `HR1-9` (M) → §12 full lock order; `HR1-10` (L) → §5 `wave.rs:46,65` + §12 `limits.rs:87`. |
| **2 — Tool Safety, MCP & Win32** | `Hostile Reviewer 2R` | 2 / 3 / 2 / 1 | **RESOLVED:** `HR2-1` (B) → §7/§8 `agent_scope` + CAS retry `UPDATE`; `HR2-2` (B) → §5/§7 `Plan`-mode hard-deny `SubagentMode::Write` + `wave.rs:80,107` revoke/cancel check; `HR2-3` (H) → §7 `resolver.rs` `trusted_appcontainer_enabled` split + threaded `hooks.rs`/`mcp/stdio.rs` + `AllowDomains` `Err(Unavailable)`; `HR2-4` (H) → §7 `PermissionRequest`+`args_digest` + literal bash grants + drop `bash:{first}*` + post-`PreToolUse`/pre-`PostToolUse` checks + `hooks.rs:88` cancel; `HR2-5` (H) → §9 remove pool retry post-`Dispatched` + `reqwest` mapping + `next_http_id=2` + reject mismatched/`null` IDs + blocking HTTP MCP cancel disclaimer; `HR2-6` (M) → §9 armed `ChildProcess::Drop` + bounded `wait_millis` + `validate_request` `\0` + `HANDLE_FLAG_INHERIT`; `HR2-7` (M) → §7 3 skill fns `WorkspaceFs` + `allowed_tools` deferral warning + `PlanUpdate` check + `load_skill` logging; `HR2-8` (L) → updated line refs + "arbitrary ASCII case-insensitive". |
| **3 — Durability, Migrations & Crash** | `Hostile Reviewer 3R` | 3 / 3 / 4 / 1 | **RESOLVED:** `HR3R-B1` (B) → §8 table-rebuild Migration v4 + `APP_SCHEMA_VERSION = 4` + preserve `MIGRATION_1_SQL`; `HR3R-B2` (B) → §8 CAS retry `UPDATE` vs duplicate `UNIQUE` abort; `HR3R-B3` (B) → §8/§10 explicit `outcome`+`attempt_id` fields on tool messages (legacy optional); `HR3R-H1` (H) → §8 reconcile reads `outcome`, never `is_error` alone; `HR3R-H2` (H) → §8 per-tool commit inside `batch.rs` loop + per-child wave sink; `HR3R-H3` (H) → §10 `256 KiB` text-only vs `6 MiB` base64 wire cap; `HR3R-M1` (M) → §8 `pre_bash_node_snapshot`; `HR3R-M2` (M) → §8 whitelist `repair_untrusted_system_messages`; `HR3R-M3` (M) → §10 `repair.rs` keyed on `outcome`+`attempt_id`; `HR3R-M4` (M) → §8 named `can_transition_to`/`allows_automatic_retry`; `HR3R-L1` (L) → §8 `atomic_write_bytes` for corrupt backups. |
| **4 — Recovery, Wire & Budgets** | `Hostile Reviewer 4R` | 1 / 4 / 3 / 2 | **RESOLVED:** `HR4-1` (B) → §6 budget table + `BudgetReservation` RAII guard; `HR4-2` (H) → §6 schema/compaction decoupled from `SelfHostedGateway` transport stop; `HR4-3` (H) → §10 reconciled `256 KiB` vs `6 MiB` wire budget; `HR4-4` (H) → §6 formal `replay_unsafe_boundary_crossed` + Coordinator `overall_deadline` + exclude `Timeout(Admission\|Overall)`; `HR4-5` (H) → §6 `RETRY_AFTER` before drain + past-date `0` + skip if `> remaining` + clamp after jitter; `HR4-6` (M) → §6 `compile_checked` before budget bump; `HR4-7` (M) → §10 `RefusalBlock` 5 match sites + reject `[]` + `as_text()` + Chat keeps `Text` parts; `HR4-8` (M) → §10 Gemini 3+ gate + keep `response`; `HR4-9` (L) → §6 narrowed `is_reasoning_content_error` + compaction active-batch invariant; `HR4-10` (L) → §5 `Option<String>` refusal + `charge_extension -> Result`. |
| **5 — GPUI Bridge, Win32 & Tests** | `Hostile Reviewer 5R` | 1 / 3 / 4 / 1 | **RESOLVED:** `HR5-1` (B) → §8 table-rebuild Migration v4 (corroborates `HR3R-B1`); `HR5-2` (H) → §11 `run_id` fencing on `Finished` + `applied_run_ids`; `HR5-3` (H) → §11 dedicated `approval` slot + display-only `ToolUpdate` truncation + `pending-delete`/`pending-restore` + timeout refusal; `HR5-4` (H) → §15 split Tier `(b1)` runtime vs Tier `(b2)` `apps/desktop/src/app/tests/`; `HR5-5` (M) → §8 rename retry before unlink + `5\|32\|33` + `MAX_PATH`; `HR5-6` (M) → §9 unconditional `job.terminate(1)`; `HR5-7` (M) → §11 permit-hold disclaimer + disconnect fallback + `MessageEnd` reconcile; `HR5-8` (M) → §15 v3→v4 migration upgrade fixture; `HR5-9` (L) → §8 narrow `is_transcript_storage_path` to exact `transcript.json`. |

---

## 17. Phase 5 / 6 / 7 / 8 Carry-Forwards

- **Phase 5 (Billing & Pricing):** Accurate provider-aware token estimation & advanced context optimization (**G1**); SQLite `billed_usage` migration (`cached_read_tokens`, `cache_write_tokens`, `reasoning_tokens`, `cost_basis`, first-class `subagent_id`) sharing Phase 4's single `SqliteWriter` actor (**G3**); `ModelPricing` cache rates; `CostBasis::MissingPricingExplicitZero` (`"Unpriced"` vs `"$0.00"`); integer micro-dollar cleanup; fallback-target estimated attribution (`M-13`); partial/cancelled/stalled ledger accounting (`I-13`, `I-17b`); storage and writer performance optimization.
- **Phase 6 (Legacy Retirement):** Delete `turn/stream/{http,sse}.rs`, `gateway/transport/{stream,events}.rs`, `use_gateway_transport`, `build_stream_client()`, blocking `apply_auth`, `parse_openai_sse_data`, legacy `compile_request` shims, `limits.rs:33`, `alias.rs:174`, `pub mod gateway` internal leaks (`lib.rs:14`), blocking `discovery::*`, `CancelHandle::legacy_flag_ref()`, temporary compatibility bridges, obsolete blocking persistence paths, and `reqwest` `blocking` feature (migrating `mcp/http.rs` off blocking `reqwest`).
- **Phase 7 (Managed Backend Production Security & Governance):** Production auth, TLS, token expiry/revocation, quotas for `backend/server.mjs`; **mandatory SSRF & DNS-rebinding prevention (`G7`):** IPv4/IPv6 private, loopback, link-local, cloud-metadata, and IPv4-mapped IPv6 blocking, DNS-resolution-to-connection-address pinning, redirect revalidation/rejection, egress allowlists, proxy safety, bounded DNS/connect timeouts, distinguishing managed server-side outbound requests from intentional desktop `http://127.0.0.1:8080` self-hosted Bifrost access; tenant isolation; credential-origin binding; **skill `allowed_tools` enforcement**; centralized security auditing; advanced outbound data-governance controls.
- **Phase 8 (Production Certification):** Authorized direct vendor BYOK compatibility; live vendor-native reasoning/signature/multimodal (incl. Gemini 3+) replay; **authenticated third-party MCP interoperability (`G2`)**; extended crash/forced-termination/reboot stress testing (**G4**); long-running coding-task evaluations; load, memory, latency, and disk-growth benchmarks; **provider-connection-scoped circuit breaker tuning (deferred from Phase 4 per `G5` — measurable re-entry trigger: `>= 5` consecutive `first_byte_timeout`/`5xx` failures on one `connection_id` within `5 minutes` or `>= 3` consecutive turns stalling `> 60s` p95 on direct BYOK — `GRD-4`!)**; security and secret-leakage regression certification.

---

## 18. Remaining Decisions Requiring Explicit Approval

**None.** All `D1–D9`, `R1–R6`, `P1–P8`, `G1–G8`, and hostile review items are resolved and confirmed:

1. **Legacy `outcome`-less tool messages:** **APPROVED** — additive `#[serde(default)]` optional `outcome` on `transcript.json`; legacy rows stay readable as `legacy_unknown_outcome` and are never automatically retryable.
2. **Skill `allowed_tools`:** **APPROVED** — temporary deferral with explicit **user-visible `HarnessNotice`** (not merely a hidden log warning); cannot expand effective permissions; existing sandbox/trust/lease/permission checks remain authoritative; tracked as a mandatory **Phase 7** security carry-forward.

---

## 19. Final Architecture Gap-Closure Contracts (`G1–G8` & Audits `A–F`)

### `G1` — Context Engineering & Large Tool Outputs
- **Proactive compaction:** Trigger before outbound dispatch when conservative estimated tokens reach configurable `proactive_compact_ratio` (default **`0.82`**, range `0.50..=0.95`, validated in `FreehandConfig`) of usable capacity: `usable = context_limit.saturating_sub(reserved_output_tokens + tool_schema_overhead + image_token_overhead + reasoning_overhead)`. **Exclude raw base64 image payloads from char-based `estimate_tokens` (`GRA-4`!)**; charge explicit `image_token_overhead` instead. Uses conservative estimates until Phase 5 tokenizers.
- **Durable history vs model-facing projection (`GRA-2`, `GRA-3`):** Proactive and reactive compaction build a **separate model-facing compacted projection** and **NEVER** overwrite `transcript.json` (reserving `guard_compacted_transcript` + `transcript.json` replacement strictly for explicit user compaction!). `session/context/compact.rs` takes `cancel: &CancelToken`, explicit `protected_tail_start`, and a guard rejecting mutation/elision of cryptographically signed reasoning, `opaque_blocks`, or committed `outcome`+`attempt_id` results; handles ID-less calls explicitly. Counts within `RunRecoveryBudget.compactions` (`3`) via threaded `&mut RunRecoveryBudget`.
- **Large outputs & artifact retrieval:** Bounded capture + full artifact persisted into content-addressed store (**G3**) where permitted. Model-facing tool result carries deterministic head/tail excerpt (`head_bytes = 16 KiB`, `tail_bytes = 16 KiB`), `original_bytes`, `truncated: true`, and scoped `artifact_id` — **never** unrestricted absolute filesystem paths! Controlled retrieval via authorized `read_artifact { artifact_id, offset, max_bytes }` inside existing workspace/session/agent authorization (cap `64 KiB`/read; checks `CancelToken` + `PolicyEpochGate` + applies **G6** redaction on text read-back; rejects binary artifacts in text reads — `GRC-3`, `GRC-7`!). Structured JSON never silently truncated (`registry.rs` / `formatting.rs::cap_tool_result_content` bypass for lossless JSON — `GRA-6`!).

### `G2` — Provider-Aware MCP JSON Schema Normalization
- **Extends `gateway/schema.rs` (zero competing sanitizer!).** **Exact pipeline (`GRA-1`):** (1) enforce `MAX_SCHEMA_DEPTH = 32` (0-indexed `0..=32`, rejecting `33`), `MAX_SCHEMA_NODES = 512`, `MAX_SCHEMA_SERIALIZED_BYTES = 64 KiB` *during and after* expansion (`GRA-7` — prevents billion-laughs!), reject remote `$ref` and cycles → (2) expand local `#/$defs/...` & `#/definitions/...` and strip resolved definition maps → (3) **then** invoke `translate_schema_for_gemini` / per-API rules across all 4 adapters (`gemini.rs:268,271,333`, `anthropic.rs:402`, `openai_chat.rs:206`, `openai_responses.rs:207`).
- **Pre-approval argument validation & dependency gap (`GRA-5`):** Validate canonical (pre-alias) tool arguments against the **original supported schema** *before* approval and dispatch. **Explicit dependency gaps:** no `jsonschema` **or `regex`** crate exists in `openagent-runtime/Cargo.toml` — Phase 4 implements a bounded built-in validator covering `type`, `properties`, `required`, `enum`, `additionalProperties`, `items`, `min*`/`max*`, `anyOf`/`oneOf`/`allOf` w/ cycle cap; schemas using `pattern`, boolean schemas, `strict: true` rewrites, `if`/`then`/`else`, or `unevaluatedProperties` fail explicitly rather than weakening validation or silently adding a dependency. `ToolAliasMap` identity preserved throughout compilation and dispatch.

### `G3` — SQLite Contention & Content-Addressed Artifact Storage
- **Single bounded shared `SqliteWriter` actor (extends Slice 4.3, `GRB-1`, `GRB-3`, `GRB-7`):** Explicitly sets `PRAGMA synchronous = FULL` for `file_backed` DBs alongside `WAL`, `foreign_keys = ON`, `secure_delete = ON`, `busy_timeout = 5s` (`storage/db/migrations.rs:260-273`). Bounded channel `MAX_SQLITE_WRITER_QUEUE = 128`, backpressure, cancel-aware reply `oneshot`, zero DB txn held across external tool/network I/O, zero blocking SQLite on GPUI or Tokio threads. Migrate **all** `Arc<Mutex<SqliteStore>>` callers (`config.rs:83`, `lease.rs`, `attempt.rs`, `usage.rs`, `turn.rs:399`, desktop `sessions.rs`, `checkpoints.rs`, `workspace.rs`, `automations.rs`, `catalog.rs`) to `SqliteWriterHandle`! `RunLeaseGuard::drop` uses non-blocking `try_send` (falling back to startup stale-lease reclaim — zero deadlock!). **Authoritative rule:** a queued write is **never** sufficient authorization — durable T2 dispatch ACK must return `Ok(AttemptClaim)` before external execution! Clean shutdown drains pending ACKs with bounded wait; actor panic returns typed `SqliteError::WriterStopped`.
- **Content-addressed artifact store (extends Slice 4.6, zero extra DB migration!, `GRC-3`, `GRB-6`):** `<data_dir>/artifacts/<sha2[0..2]>/<sha2>` using existing `sha2` crate (`Sha256`), written temp → `sync_all` → atomic rename (with `5|32|33` retry in `project/workspace_fs/ops.rs:146-149`!), read/verified via `cap-std`/`WorkspaceFs` (symlink/path-traversal rejected, Unix `0o700`/`0o600`, Windows inherited user-profile ACL — zero `unsafe`!). **Ownership binding (`GRC-3`):** per-`(session_id, agent_scope)` ownership index file binds `(workspace, session_id, agent_scope, sha256)`; validate `artifact_id` as strict 64 lowercase hex (no `..`), derive workspace from `TurnRunContext` (never model input), scrub `<data_dir>` from errors. Quotas: `MAX_ARTIFACT_BYTES = 4 MiB`, `MAX_ARTIFACTS_PER_RUN = 16 MiB`, `MAX_ARTIFACTS_PER_SESSION = 64 MiB`, `MAX_ARTIFACTS_APP_WIDE = 256 MiB`. **Publication order (Audit C):** (1) temp→`sync_all`→rename artifact + update ownership index, (2) T4 `transcript.json` commit referencing `{ artifact_id, sha256, mime, bytes }`, (3) T5 finalize `attempt_records`. **GC scan roots (`GRB-6`):** `freehand/*/transcript.json`, `subagents/*/transcript.json`, `.bak`, `pre-compact.*`, `quarantine.*` — **never** GC any artifact still referenced by durable history! Historical inline base64/text remains readable. All D4 wire caps unchanged.

### `G4` — Extended Startup Crash Reconciliation & Audit B (`GRB-4`)
- **Corrupt-DB fail-closed (`GRB-4`):** Run `integrity_check_conn` on existing non-empty DBs *before* mutating pragmas or `CREATE TABLE IF NOT EXISTS schema_migrations` (`storage/db/mod.rs:85-90`)! In `OpenAgentShell` (`apps/desktop/src/app/bootstrap.rs:42-54,185`), block mutating runs when integrity check or existing-DB open fails (never proceed with `sqlite_store = None`!).
- Extends T0–T5 matrix to cover: **Windows reboot**, **SQLite finalized but referenced artifact missing** (explicit `ArtifactMissing` diagnostic via injectable `ArtifactExists` trait seam in `4.3.5`, bound to `ArtifactStore` in `4.6.4` — never fake image/output, no auto-re-exec!), **interrupted subagent waves**, and **idempotent repeated startup reconciliation**.
- **Audit B (Migration vs Operational Rollback):** Pre-migration backup restoration applies **exclusively** when a migration itself fails before committing new rows. Post-migration operational rollback uses `OPENAGENT_EXECUTION_MODE=legacy` for new runs only — **never** restores an older DB backup over newer durable execution evidence!

### `G5` — 10-State Recovery Taxonomy (Reconciled w/ §6, `GRD-3`) & Circuit-Breaker Deferral (`GRD-4`)
1. **Proven local pre-send failure:** `CompileError` → hard stop (`0` attempts, `100%` `PreDispatch` token refund); `PreWriteConnect` → retryable within `LogicalRequestBudget` (`100%` `PreDispatch` token refund; consumes attempt + `total_sends`).
2. **Sent-no-response / stream stall (`Timeout(FirstByte | Idle)` or `5xx`):** `PostDispatch` uncertainty risk; transport retry only when `!replay_unsafe_boundary_crossed` and target allows (`0` on `SelfHostedGateway`).
3. **HTTP rejection before semantic output:** `400/422` (`stream_options`, `reasoning_content`, `context_overflow`) → `reconcile_observed(0)` + outbound recovery (except `post_tool_reject` → `HardStopPostTool`); `401/403/404/410` → `reconcile_observed(0)` + `NextTarget`/`HardStopPartial`; `429` → `TransportRetry` respecting `P4` `Retry-After`.
4. **SSE transport metadata/keepalive only:** does **not** latch `replay_unsafe_boundary_crossed` (unlike `ContinuationUpdate`, which *does* latch!). EOF/error here follows `PostDispatch` uncertainty + `SelfHostedGateway` `0`-retry rule.
5. **Meaningful text/reasoning/refusal/tool output:** **unsafe boundary crossed**, hard stop preserving partial.
6. **Incomplete tool-call fragments:** `Blocked`, never executed.
7. **Valid terminal outcome:** reconcile & commit.
8. **Disconnect after meaningful output:** preserve partial, hard stop.
9. **Cancellation:** `PreDispatch` → `100%` token refund; `PostDispatch` → `reconcile_partial`/`outstanding_uncertain_tokens` + preserve partial, hard stop.
10. **Uncertain external tool execution:** `OutcomeUnknown`, never auto-retry.
- **Circuit breaker decision:** **DEFERRED to Phase 8** (Bifrost handles upstream routing/circuit breaking; measurable Phase 8 re-entry: `>= 5` consecutive `first_byte_timeout`/`5xx` on one `connection_id` in `5 min` or `>= 3` consecutive turns stalling `> 60s` p95 on direct BYOK). Run-wide `total_sends = 48` (configurable) with graceful stop preserving history.

### `G6` — 6-Layer Tool-Output Secret Protection & Structured Local Tracing (`GRC-1`, `GRC-2`, `GRC-4`, `GRC-5`, `GRC-8`)
- **Layers across all 11 exact call sites** (`bash.rs:189` `Ok` path, `subagent/bash.rs:112` `Ok` path, env output, `mcp_call.rs:351,369`, `skill_call.rs:51-85`, `hooks.rs:97-105`, `extensions.rs:66,256`, `artifacts.rs`, `compaction.rs`, outbound HTTP `unified.rs`/`gateway/client/`, and `http.rs:151`/error/`Debug`): shared helper backed by process `redaction_registry` + scoped/env values + PEM/AWS `AKIA`/JWT patterns (documenting `MIN_EXACT_SCRUB_LEN = 6` floor).
- **Integrity & `BlockOutbound` rule (`GRC-2`):** Encrypted/signed reasoning and binary images are governed by provenance/permission gates + exact-canary checks (never silently mutated). When `BlockOutbound { reason }` fires on an unsafe payload, return a **non-retryable** typed error (omitting the offending block only where protocol-safe while preserving `transcript.json` untouched) + explicit `HarnessNotice`.
- **Structured local tracing** (`logging.rs` typed `TraceEvent` helper emitted from `unified.rs`, `gateway/client/runner/`, `turn/tool/`, `attempt.rs`, `mcp/pool.rs`): `session_id`, `run_id`, `logical_turn_id`, `agent_scope`, `attempt_id`, `tool_call_id`, `connection_id`, `phase`, `error_class`, `retry_decision`, `duration_ms`, `usage_summary`. Default logs **never** contain raw prompts, credentials, full args, raw results, auth headers, or base64 images. **Retention reconciled (`GRC-4`):** `14` days age prune (startup + roll, oldest-first, skipping locked/non-`openagent.log.*` files), **`16 MiB` total cap matching `MAX_DIAGNOSTICS_LOG_TOTAL_BYTES` (`telemetry/mod.rs:50`)** (or `64 MiB` on disk with `16 MiB` exported zip cap — explicitly `16 MiB` exported / `64 MiB` on-disk rolling!), Unix `0700`/`0600`, Windows profile ACL.

### `G8` — Incremental Vertical Integration Checkpoints (`V1–V9`) & Audits `D–F`
- Post-`4.3`: foundation check (identity, process safety, durability — no new external dispatch enabled yet). Post-`4.5`: isolated `GatewayClient` transport check. Post-`4.7`: canonical context, recovery, budgets, artifacts, redaction check.
- Inside `4.8`: **V1** (plain stream/non-stream), **V2** (single harmless tool w/ T0–T5), **V3** (multi-tool, approval, deny, revoke), **V4** (cancel pre-dispatch, mid-stream, mid-tool), **V5** (multi-turn replay, proactive compaction, `read_artifact`).
- Inside `4.9` (sequential after `4.8` per **Audit E**!): **V6** (single subagent), **V7** (parallel subagents, shared budgets, isolated artifacts), **V8** (child cancel, panic, `OutcomeUnknown`, reconciliation).
- Inside `4.10–4.11`: **V9** (bounded GPUI bridge, approval identity, stale-event fencing, discovery, shutdown).
- **Audit D:** Compile-safe stubs returning legacy/wrong behavior first so RED proves broken behavior.
- **Audit F:** Re-run full workspace suite, Clippy, fmt, guardrails, unified integration, and isolated desktop smoke **after** flipping `#[default]` to `Unified` (with `OPENAGENT_EXECUTION_MODE` **unset**!).
