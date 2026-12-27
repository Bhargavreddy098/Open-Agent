# Open-Agent Refactor Plan

Final revised plan with the fourteen architectural corrections applied. No code changes are part of this document.

## Principles applied

- **Attack the Premise** changed the sandbox order. The assumption that a backend design can be fixed in code before evidence is replaced by working per-OS prototypes with adversarial fixtures and an explicit fail-closed unsupported state.
- **Model the Domain** and **Type System Discipline** changed security and identity shapes. Trust, policy generation, write leases, recovery transaction IDs, billed ledger entries, content origin, and provider opaque state are typed values with one authority each.
- **Boundary Discipline** removed the trust and sandbox cycle. A pure policy resolver produces `EffectivePolicy`. The sandbox backend consumes only that policy and never reads trust or settings.
- **Make Operations Idempotent** changed crash recovery and billing. Database-backed transaction IDs and hash-verified recovery steps converge after crashes. Billed usage rows are append-only and never rewritten by restore.
- **Separate Before Serializing Shared State** changed concurrency handling. Each session owns its run state and transcript, the workspace write lease is the single serialized resource, and the store actor is the only SQLite writer.
- **Migrate Callers Then Delete Legacy APIs**, **Laziness Protocol**, and **Minimize Reader Load** cut speculative work. No generic provider or sandbox abstraction before two real implementations exist. Tracing and documentation move into Phase 0. Windows releases do not wait on unvalidated platforms.
- **Test Behavior, Not Implementation** and **Prove It Works** changed gates. Tests assert observable security outcomes, file bytes, billed totals, rendered terminal cells, and crash recovery states.
- **Encode Lessons in Structure** changed documentation and guardrails. Doc link checks, test inventory checks, redaction checks, and feature I/O bans run in CI from Phase 0.

## Correction map

| Correction | Affected section | Decision |
| --- | --- | --- |
| Prototype sandbox feasibility first | Phase 0 and Phase 2 | Backend work is gated on prototype results. Unvalidated backends report Unsupported and deny execution. |
| Trust and sandbox circular dependency | Phase 1 and Phase 2 | Pure policy resolver owns trust to policy mapping. Sandbox consumes `EffectivePolicy` only. Runs pin a policy generation. |
| TOCTOU containment and precedence | Phase 1 | Capability-handle filesystem prototype using `cap-std` or equivalent handle-relative operations. Deterministic precedence table with truth-table tests. |
| Workspace write leases | Phase 3 and Phase 4 | One exclusive write lease per workspace stored in SQLite, heartbeat, crash expiry, inherited by subagents. |
| DB-backed commit IDs and idempotent recovery | Phase 4 | `recovery_transactions` table is authoritative. File journal is diagnostic only. Every step is hash-checked and repeatable. |
| Immutable billed usage | Phase 4 and Phase 5 | Append-only `billed_usage` table with SQLite update and delete triggers. Restore never rewinds session or global billed totals. |
| Trusted instructions separate from transcript | Phase 1, Phase 4, Phase 6 | Immutable `InstructionBundle` is injected at request time. Editable transcript stores conversation messages only. |
| Provider-specific state preservation | Phase 5 | Opaque provider blocks, reasoning signatures, tool IDs, and continuation state round-trip intact and never cross providers. |
| No unsafe automatic retries | Phase 3, Phase 5, Phase 6 | Explicit retry classification. Non-idempotent tool and MCP calls are never auto-retried after dispatch. Provider replay stops after first streamed delta. |
| Complete terminal emulation | Phase 7 | PTY plus VT parser and screen model with golden fixture tests. |
| User, agent, external file change origins | Phase 7 | Every review item carries base and observed hashes and origin. Revert refuses to overwrite user or external changes. |
| Cross-platform credential storage | Phase 2 | OS keychain service with Windows DPAPI import. No PowerShell secrets. Unavailable keychain denies persistence with clear state. |
| Tracing, diagnostics, docs in Phase 0 | Phase 0 and Phase 9 | Observability and doc checks start in Phase 0. Phase 9 keeps only release, signing, and update work. |
| No speculative abstraction or arbitrary targets | All phases | Concrete enums first, abstracts only after two real uses. Benchmarks record baselines and review regressions without invented thresholds. Windows is the only blocking CI platform until other platforms are validated. |

## Phase 0. Foundations, observability, documentation, feasibility spikes

Size M.

### Changes

1. Add CI with Windows as the blocking platform. Run fmt, Clippy with warnings denied, workspace tests, guardrails, doc checks, and redaction checks. Add Linux and macOS compile jobs as advisory until their security backends pass prototypes. They do not block Windows releases.
2. Add tracing and diagnostics now.
   - Tracing subscriber with rolling file logs in the data directory, spans for app startup, runs, provider requests, tool calls, store commands, and recovery.
   - Redaction layer tested against every stored secret value and token pattern. No secret in logs, errors, or crash reports.
   - Panic hook writes a redacted crash report with app version, schema version, active recovery transaction IDs, and log path.
   - Diagnostics export copies redacted logs, versions, capability probe results, and database integrity status.
3. Make documentation continuous.
   - Every phase updates affected docs, `docs/known-gaps.md`, and source comments in the same change.
   - CI runs a doc path and symbol checker. It verifies linked files exist and referenced Rust symbols exist.
   - Replace hardcoded test counts and line counts in docs with either current values checked by script or wording that does not rot.
4. Add feasibility spikes under a clearly temporary `spikes/` area. Each spike has a short result note and adversarial fixture tests. Delete spikes after their decisions land in code.
   - Sandbox spike for Windows AppContainer and restricted token, Linux bubblewrap or Landlock, macOS sandbox-exec. Measure whether each blocks writes outside mounts, reads outside mounts, network under Deny, escaping child processes, and process tree cleanup. Record required privileges, packaging impact, and failure modes. This decides whether Windows needs one narrowly scoped unsafe leaf crate or a container-runtime backend.
   - Filesystem containment spike for `cap-std` or equivalent capability handles. Test symlink, junction, reparse point, hard link, case-variant path, 8.3 short name, UNC path, and swap-after-check attacks.
   - Credential spike for OS keychain APIs on each target OS and migration from the current DPAPI file.
   - Terminal emulator spike comparing safe crates such as `vt100` or `alacritty_terminal` against the needed emulation scope.
5. Add benchmark baseline harness with deterministic fixtures for transcript parse and validate, token estimation, compaction summary, provider SSE parse, store transaction, and diff hunk apply. No fixed latency target is invented. CI records results and flags large deviations for review using run variance.
6. Add foundational types only where Phase 1 uses them. `WorkspaceRoot`, `WorkspaceTrust`, `CapabilitySet`, `NetworkPolicy`, `EnvPolicy`, `EffectivePolicy`, `PolicyGeneration`, `InstructionBundle`, `ContentOrigin`. Defer provider adapters, leases, and journal types to the phase that first consumes them.
7. Add the cua-driver desktop smoke script and extend guardrails to ban new `std::fs`, `std::process`, and network clients in feature crates, with a shrinking grandfather list.

### Failure scenarios

Prototype fails on one OS. Mark backend Unsupported and keep that platform advisory. Keychain unavailable in CI. Use a test backend for unit tests and skip OS integration tests with an explicit skip notice, never a fake pass. Doc checker has false positives. Use explicit symbol tables and fail closed on missing referenced source files.

### Rollback

Logging and panic hook have a config off switch. Doc checker and benchmarks can be reverted independently. Prototype code is deleted after decisions. No runtime behavior changes.

### Acceptance

Windows CI green. Redaction test proves a canary secret never appears in logs or crash report. Doc checker catches a removed linked file. Each spike produces a written go or no-go with reproducible commands. Benchmark baselines recorded.

## Phase 1. Trust policy, precedence, TOCTOU containment, trusted instructions, prompt injection

Depends on Phase 0. Size L.

### Policy layering to remove the cycle

- `TrustStore` reads and writes workspace trust records. It knows nothing about sandboxes.
- `PolicyResolver::resolve(trust, user_settings, session_grants, permission_mode, sandbox_capabilities)` is a pure function returning `EffectivePolicy { generation, fs_read_roots, fs_write_roots, network, env, host_execution, sandbox_required }`.
- `SandboxBackend` consumes `EffectivePolicy` and has no access to trust or settings.
- Active runs pin a `PolicyGeneration`. A trust or policy change creates a new generation. Runs whose policy is no longer consistent with the new generation are cancelled at the next boundary, and tools requiring the revoked capability are denied immediately.

### Deterministic precedence from highest to lowest

1. Hard deny. Protected paths such as app data, secret vault, and OS system roots, plus unavailable mandatory sandbox. Never overridable.
2. Explicit deny rule. User deny patterns always win.
3. Workspace trust ceiling. Cannot be exceeded by allow rules, session grants, or Bypass.
4. Explicit session grant. One run or one command approval, scoped and expiring.
5. Persistent allow rule.
6. Permission mode default. Plan, Ask, AcceptEdits, Auto, Bypass only choose a default within the ceiling.
7. Default ask.

Truth-table tests cover every pair of conflicting sources, especially Bypass against trust ceiling, Allow against explicit deny, and grant against hard deny.

### TOCTOU-safe containment

- `WorkspaceFs` operates on capability handles rooted at workspace directories. Use the Phase 0 `cap-std` spike if it passes all adversarial tests. Otherwise implement handle-relative traversal in the leaf sandbox crate or deny operations that cannot be proven contained.
- No path is canonicalized and then reopened by name. Directory handles are opened once and used for relative reads, writes, metadata, and renames. Writes use temp file plus rename in the same directory handle. `FileVersion` hash is checked before replace and stored in recovery records.
- Tests perform a real swap race where a checked directory is replaced with a symlink or junction between validation and write, and verify the write is refused or stays inside the original handle.

### Trusted instructions separate from editable transcript

- `InstructionBundle { bundle_id, version, content_hash, system_prompt, global_memory, workspace_instructions with trust origin, pinned_skills, policy_summary }` is immutable once created. Stored in SQLite or a hash-addressed sidecar. Request compiler prepends it as system messages at request time.
- `transcript.json` format v2 stores conversation messages only. System entries found during migration are extracted into a bundle, backed up, and verified. Editable transcript no longer contains trusted system or memory blocks.
- Model edits to transcript cannot modify trusted instructions. Validation rejects or reports unexpected system roles instead of sending them. Memory changes create a new bundle version without rewriting the transcript.
- Instructions from untrusted workspaces are wrapped and labeled untrusted workspace guidance. They are not treated as system authority.

### Prompt-injection boundary

- Tool outputs, MCP resources, file contents, and subagent output carry `ContentOrigin` and are wrapped as untrusted data.
- Permission prompts show origin, exact operation, cwd, policy generation, effective sandbox, requesting run, and subagent chain. Model text never grants permission. Allow rules proposed from untrusted content require explicit confirmation and are never auto-persisted.
- Workspace hooks, plugin scripts, and skills from an untrusted workspace stay inactive until trust is granted.

### Failure scenarios

Trust revoked while a command is pending. Policy generation changes, pending grant is denied, running sandboxed process receives cancel. Transcript v1 contains model-edited system prompt. Migration records it as tampered and does not adopt it as trusted instruction. Filesystem op sees swapped parent. Refused.

### Rollback

Policy resolver is pure. Trust records have revoke all. Transcript migration keeps `transcript.json.v1.bak`. Reverting to v1 reader requires restoring backup. New system prompt injection is request-time, so disabling the bundle version falls back to prior stored instructions.

### Acceptance

Precedence truth tables pass. TOCTOU swap tests refuse writes. Adversarial repo cannot read canary env, reach denied network, or alter trusted instructions through transcript edits. Request sent to mock provider contains trusted bundle even after model rewrites transcript. Untrusted workspace guidance is labeled untrusted.

## Phase 2. OS sandbox, runtime security services, cross-platform credentials

Depends on Phase 0 spikes and Phase 1. Size L.

### Backend admission

- Only sandbox backends that passed their Phase 0 prototype and adversarial suite are enabled. Unsupported platforms run with `HostTrusted` only for explicitly trusted workspaces or deny sandboxed work. No silent downgrade.
- Use concrete enum backends per validated platform first. Introduce a trait only when a second backend exists.
- Windows prototype decides between an audited sandbox leaf crate with narrowly scoped unsafe OS calls or container-runtime backend. The decision is recorded before coding. All other workspace crates keep `unsafe_code = "forbid"`.

### Changes

- Implement the validated sandbox backend, sandboxed process launcher, process tree kill, mounts under `WorkspaceRoot`, network policy enforcement, env allowlist construction, and resource limits.
- Move all runtime process spawning into `ProcessService`, including bash, git, hooks, plugin helpers, DPAPI replacement, and MCP stdio servers. Every request carries `EffectivePolicy`, timeout, cancellation, and output cap.
- Remove all `std::fs` and `std::process` from `features/inspector/src/inspector_view.rs` through callback ports wired to `WorkspaceFs`, `ProcessService`, and later PTY service. Delete owner functions and grandfather entries in the same wave.
- Read-only subagents run under a read-only sandbox profile. Write subagents run under sandbox with write roots limited to their worktree and session directory. Worktrees remain VCS layout, not security.
- Credential service for all platforms.
  - Windows uses Windows Credential Manager or existing DPAPI envelope with timeout and fail-closed behavior. Prefer Credential Manager for consistency; import current `provider-secrets.json` once, keep encrypted backup, delete migrated file only after verification.
  - macOS uses Keychain. Linux uses Secret Service or KWallet through a safe crate. If no secret service is available, persistent credential save is denied with a clear message. Session-only entry is allowed with an explicit non-persistent warning.
  - No PowerShell child for secrets. Tests assert secrets never appear in store, logs, crash reports, or sandbox env unless explicitly referenced.

### Failure scenarios

Sandbox start fails or backend is Unsupported. Tool returns Denied or Unavailable, never runs on host. Secret service locked or unavailable. Save denied or session-only, provider requests without key fail cleanly. Keychain lookup slow. It runs off the UI thread with timeout and error state.

### Rollback

Disable a platform backend through capability probe so work is denied. Existing encrypted backup restores Windows DPAPI file. Credential service reads legacy backend when present. Feature I/O removal is permanent with no bypass restored.

### Acceptance

Adversarial sandbox suite passes only on admitted platforms. Unsupported platform denies sandboxed execution. File and terminal inspector flows work through runtime callbacks. Secret tests pass on each admitted OS. Guardrail grandfather list is empty.

## Phase 3. Session run ownership, bounded pipelines, write leases, retry safety

Depends on Phases 1 and 2. Size L.

### Changes in addition to the approved run supervisor and bounded queue design

- Workspace write leases.
  - `WorkspaceWriteLease { lease_id, workspace_id, owner_session_id, owner_run_id, owner_process_id, boot_id, acquired_at, heartbeat_at, state }`.
  - SQLite table has a partial unique index enforcing one active lease per workspace. Acquisition is a single immediate transaction. Heartbeat updates only the owning lease every few seconds.
  - Any run that can mutate the workspace acquires the lease before its first mutating tool, terminal write, review apply, or revert. Read-only sandboxed runs do not need it. Subagents inherit the parent lease and never acquire another.
  - A second session requesting a write lease is blocked with a clear message naming the owner and offering cancel owner or run read-only. No silent queue.
  - Crash recovery marks a lease stale when the database shows no heartbeat and the recorded process and boot are gone. A stale lease is reclaimed only inside the store transaction that records the reclaim. If another process still owns it, the lease is not stolen.
  - The UI shows the write lease owner per workspace and session.
- Policy pinning and cancellation. Each run stores its `policy_generation`. Approval decisions include run ID, permission ID, and generation. Stale generation is rejected. Trust or policy changes revoke leases only when write capability is removed.
- Retry and attempt classification shared types.
  - `RetryClass { Safe, Idempotent, NonIdempotent, Unknown }`.
  - `AttemptRecord { attempt_id, run_id, tool_call_id, target, class, state: Prepared | Dispatched | Confirmed | OutcomeUnknown | Failed }`.
  - State transition to Dispatched happens before any bytes reach a tool or MCP server. Once Dispatched, automatic retry is forbidden unless class is Safe or Idempotent with a server-supported idempotency mechanism. Unknown outcome is shown to the user and never replayed automatically.
- Terminal and feature process calls are run-owned too. A terminal session opened by a user is not a model run but still must hold the workspace write lease for its workspace to prevent agent and terminal concurrent writes.

### Failure scenarios

Two sessions start edit runs on same workspace. Second waits or runs read-only. Lease owner crashes. Startup releases stale lease only after process liveness check. Lease owner session gets deleted. Lease release is transactional with session deletion. Policy generation changes mid-run. Tools denied at next boundary.

### Rollback

Lease acquisition can be disabled only by config for single-session diagnostic mode, and UI clearly shows unprotected mode. Attempt records are additive. Run supervisor flags keep prior behavior available through config for one release, then deleted.

### Acceptance

Concurrent session test proves only one writer at a time and second receives lease owner message. Crash recovery test releases stale lease after owner death and does not steal live lease. Attempt test simulates transport failure after dispatch and proves exactly one execution of non-idempotent tool and MCP call.

## Phase 4. SQLite migrations, transcript authority, immutable billing, DB-backed recovery

Depends on Phase 3. Size L.

### Deterministic ownership

- SQLite owns settings, trust, policies, workspaces, leases, sessions, runs, attempt records, billed usage, checkpoints, recovery transactions, UI message projection, and instruction bundle metadata.
- `transcript.json` v2 owns editable conversation history only. Trusted instructions live in `InstructionBundle` outside it.
- UI projection is derived from store commits. Run completion emits `TranscriptCommitted` with revision and projection in one transaction. Startup reconciliation compares transcript revision by generation and SHA-256, and never lets an older projection overwrite a newer valid transcript.

### Immutable billed usage

- `billed_usage` append-only table keyed by request ID with run ID, session ID, provider, model, token counts, cost, source, occurred time, and raw provider usage JSON.
- SQLite triggers reject UPDATE and DELETE on `billed_usage`. Only inserts through store API. Duplicate request ID insert is ignored idempotently.
- `SessionUsage` and `UsageSummary` are derived aggregates with revision, updated in the same transaction as ledger insert. Checkpoint restore does not change ledger rows, session billed totals, or global totals.
- Checkpoint restores conversation state, workspace files, plan, and projection. Runs remain in history and are marked `discarded_by_restore` for display only. Session budget checks always use billed totals.
- Restore test asserts ledger count and sums unchanged, session total unchanged, restored messages and workspace match checkpoint, and a new run appends normally.

### DB-backed recovery transactions

- Table `recovery_transactions { txn_id, kind, state: Prepared | FilesStaged | FilesApplied | Committed | RolledBack | NeedsManual, manifest_json, created_at, updated_at }`.
- A txn row is inserted and committed before any file mutation. State transitions are written with compare-and-swap on state. Final domain update and `Committed` state are committed in one SQLite transaction.
- File operations use txn-scoped staging and backup directories and hash-verified before and after images. The file journal is an advisory copy for diagnosis only.
- Recovery on startup reads `recovery_transactions`. Prepared or FilesStaged rows roll back any applied files whose current hash matches recorded after hash. FilesApplied rows roll back if DB domain state was not committed. Committed rows roll forward cleanup. Repeating recovery is idempotent and hash-checked. Mismatched hashes move to `NeedsManual` and preserve all files.
- Migrations use pre-migration database backup, checksummed migration rows, integrity check, and a bootstrap marker file because SQLite is not yet usable before first migration. Failed upgrade restores backup automatically.

### Versioned migrations

- `schema_migrations` with version, name, checksum, applied timestamp. Forward-only ordered migrations. Refuse opening database newer than app. Settings, transcript format, plugin manifests, and update manifest each carry their own version and parser.

### Failure scenarios

Crash after txn row before files. Recovery sees Prepared and cleans staged files. Crash after file apply before DB commit. Recovery restores backups. Crash after commit before cleanup. Recovery completes cleanup. Reused txn ID. Rejected. Restore while another session holds write lease. Refused before journal starts. Disk full during backup. Txn rolls back, original DB remains.

### Rollback

Restore database backup for migration failure. Recovery transactions provide per-operation rollback to prior file state. Transcript migration keeps v1 backup. Billing triggers protect ledger from code rollback mistakes.

### Acceptance

Fault injection at every transaction state boundary converges to old or new complete state. Repeating recovery twice yields identical hashes and DB counts. Restore never changes `billed_usage`. Migration v1 to v2 to v3 fixture passes and newer schema is refused. Tampered migration checksum aborts.

## Phase 5. Provider capabilities, native adapters, continuation state, usage and retry rules

Depends on Phase 4. Size L.

### Provider-specific state preservation

- Canonical transcript message has blocks such as text, image, tool call, tool result, reasoning, and `OpaqueBlock { provider_id, api_kind, block_type, raw_json }`.
- Provider request adapters receive canonical messages plus a `ContinuationState` stored per run, such as response IDs and encrypted reasoning context. They round-trip Anthropic thinking signatures, redacted thinking, OpenAI reasoning items, provider tool call IDs, tool result IDs, cache control markers, and response continuation tokens without reconstruction.
- Opaque blocks are sent only to the same provider and API kind unless an adapter explicitly declares compatibility. Switching provider omits incompatible blocks with a visible notice and preserves them for switching back. Unknown blocks survive transcript edits verbatim.
- Transcript validation checks required fields and preserves unknown JSON fields. Golden fixtures assert byte-equivalent round-trip of stored opaque blocks and exact tool identifier stability across turns.

### Capability and adapter scope

- Add `ProviderCapabilities` probe and user overrides. Start with concrete OpenAI-compatible adapter already present and one native second adapter only when a real configured provider exists for it, such as Anthropic Messages. No generic multi-vendor framework before two adapters are implemented and tested.
- Per-provider model catalog with context window, max output, modalities, pricing, and capability overrides. Session stores provider ID and model ID. Fetching merges per provider. Deleting a provider cleans its models and references with warning.
- Model-specific context limits resolved from catalog, provider config, user override, conservative fallback. Missing pricing warns and marks cost estimated or zero explicitly.

### Usage and retry

- Usage inserts into immutable `billed_usage` per provider request with request ID. Deduped by request ID. Streaming without usage stores estimated flag. Retries that reached the provider are distinct attempts and each billed request is recorded.
- Provider retry classification. Retry only before any streamed delta or tool call and only for connect failure, 429, or 5xx without response body side effects, using cancel-aware backoff. Once any content or reasoning delta is emitted, a failure preserves partial text and stops without replay. Never replay a request whose response contained a tool call.
- `AttemptRecord` captures provider attempts and tool attempts. Tool call execution retry rules are enforced in Phase 6.

### Failure scenarios

Anthropic signature block missing on replay. Adapter refuses request and surfaces error instead of stripping signature silently. Provider switch. Incompatible blocks omitted with notice. Stream disconnects after ten tokens. Partial message preserved, no automatic replay. Model limit unknown. Conservative limit with warning.

### Rollback

Adapter selection is per provider kind and can be changed by explicit config, never silent runtime fallback. Transcript format upgrade keeps v1 backup. Opaque state stored losslessly, so reader rollback can ignore new envelope. Billing ledger stays intact.

### Acceptance

Fixtures round-trip signatures, reasoning items, tool IDs, and continuation state. Usage invariants hold under retries, omitted usage, duplicate usage chunks, and restore. Provider selection test covers two providers and deletion cleanup.

### Managed Bifrost gateway (Phase 5 extension)

Bifrost is treated as internal, centrally managed backend infrastructure rather
than a desktop-configurable provider. The gateway plan lives in
[`gateway-implementation-plan.md`](gateway-implementation-plan.md): Dockerized
Bifrost plus an authenticated Node proxy own the Bifrost URL, virtual key, and
upstream provider keys; the desktop enrolls a device token in the OS keychain,
syncs the managed model catalog automatically, routes managed requests through
the backend proxy, and removes legacy Bifrost provider UI and stored entries.
Direct/custom BYOK providers remain optional with OS-keychain credentials.

## Phase 6. Harness, immutable instructions, context, MCP capabilities, retry safety

Depends on Phases 4 and 5. Size L.

### Changes in addition

- Harness request compiler builds each provider request from immutable `InstructionBundle`, current conversation from transcript v2, tool schemas, and origin tags. Transcript system messages are not trusted. Compaction preserves conversation and never moves trusted instructions into transcript.
- Context cache keyed by transcript revision and bundle version. No disk reads in UI sync.
- MCP concurrency and retries.
  - Parse `initialize` capabilities and tool annotations. Advertise tools only when tools capability exists. Resource and prompt calls only when declared and implemented.
  - Pool dispatches responses by JSON-RPC request ID on a reader thread. Default max in-flight per server is one. Concurrency higher than one only when server config or plugin explicitly enables it and a concurrency test fixture exists. Never infer concurrency from transport type alone.
  - Any MCP call transitioned to Dispatched is not auto-retried on timeout or transport error. It becomes `OutcomeUnknown` and is shown as such. Retry only if server or config declares safe idempotent behavior with a stable idempotency key. For stdio, a dead pipe before write can retry safely because nothing was dispatched.
- Non-idempotent tool retries. Bash never auto-retries after dispatch. `update_plan` safe. `spawn_subagent` never retried. Tool-call repair or HTTP 400 revert only repairs transcript and never re-executes the tool. Retry button in UI creates a new attempt after explicit user action and shows prior outcome unknown.
- Context compaction uses recovery transactions and validates before replace. Keep model-first behavior.

### Failure scenarios

MCP server executes tool then network drops. Recorded as OutcomeUnknown with no second execution. Server ignores concurrent requests. Config cap of one prevents overlap. Server advertises only tools. No resource calls attempted. Transcript edited to inject system message. Ignored or flagged, trusted bundle still injected.

### Rollback

MCP concurrency caps in config. Tool retry defaults are safe without a flag. Compaction keeps backups and recovery transaction rollback. Harness split keeps tests beside code.

### Acceptance

Spawn count test proves non-idempotent MCP tool called once after injected failure. Capability fixtures test missing tools, tools present, concurrency opt-in, and list changed. Harness tests cover cancel phases, mid-stream save, compaction failure rollback, and trusted bundle injection after transcript tampering.

## Phase 7. PTY terminal emulation, change origins, hunk review, workspace operations

Depends on Phases 2, 4, and 6. Size L.

### Terminal

- `TerminalService` owns a real PTY (ConPTY on Windows, openpty on Unix) and a terminal emulator state machine chosen by the Phase 0 spike. Use a safe crate if it meets the scope, otherwise implement the minimum VT parser.
- Required emulation scope: screen grid with rows, columns and cursor, scrollback with cap, UTF-8 and wide characters, SGR 16, 256, and truecolor, cursor movement and erase, alternate screen, line wrap, tab stops, key encoding for arrows, function keys, modifiers and bracketed paste, resize, selection and copy. Unsupported sequences are recorded, not silently corrupting the screen. Raw byte log is bounded and retained for diagnostics.
- Render from emulator cell snapshots or dirty rows, not raw output. Tests cover golden byte sequences, split UTF-8 across reads, alternate screen restore, 256-color output, cursor addressing, resize, Ctrl-C, and process tree kill. Terminal holds workspace write lease and sandbox profile.
- Remove the old blocking shell executor permanently.

### Change origins and review

- Every diff item carries `FileChange { path, kind, base_hash, observed_hash, origin, hunks }`.
- Origins are `UserEditor`, `AgentTool { run_id, tool_call_id }`, `Subagent { run_id }`, `External`, `Git`. App writes record origin at save. Agent mutations discovered by baseline comparison after a tool run attribute to that run and tool. Unknown differences detected between snapshots are `External`. Git staging or checkout is `Git`.
- Review state compares current file hash to `observed_hash` and `base_hash` before any apply or revert. If current file changed by user or external process, operation is blocked and the UI shows the conflict. Agent changes can be reverted only onto bytes that still match the agent-observed version.
- Hunk apply uses context match plus hash check. Mixed user and agent changes in one file are split per hunk where possible and never overwritten wholesale. Every applied revert runs through a recovery transaction.
- Tests cover user editing after agent, external edit between diff and revert, agent then external, mixed hunks, file delete vs edit, rename, and non-git workspace.

### Acceptance

PTY and emulator golden tests pass. Resize and Unicode fixtures match expected cell grids. Review test refuses to clobber user or external change and applies clean agent hunk with exact byte result. Cua-driven Windows review flow passes.

## Phase 8. UI truth, performance without invented targets, accessibility

Depends on Phases 3 and 7. Size M.

### Changes in addition

- Keep inert control remove or wire decisions from the approved plan. No SSH or Cloud. Effort only when adapter and model support it. OS theme. Palette navigation. Side question separate. Permission mode persists. Preview truthfulness. Automation command executes. Binary attachment policy explicit.
- Performance work measures before and after using Phase 0 harness on fixed fixtures. Track allocation counts, CPU time, and frame durations for 1,000 and 10,000 message sessions, streaming 100,000 delta batches, and hunk apply on large files. Gates compare to recorded baseline with run variance and require explanation for regression. No arbitrary millisecond or memory target is invented. Virtualize transcript, tool cards, sessions, files. Replace polling with frame-driven event drain. Move blocking git and scan work off UI thread.
- Accessibility. AccessKit roles, labels, focus order, focus traps, visible focus, contrast checks on both themes, reduced motion. Automated GPUI accessibility-tree tests plus cua UIA audit for sidebar, composer, transcript, palette, settings, permissions dialog, terminal, and review.

### Failure scenarios

Virtualization breaks scroll anchoring. Test asserts bottom pin and selection survival. View regression on large transcript. Benchmark reports. Missing accessible name caught by tree test.

### Rollback

Per-view virtualization and perf changes can revert independently. Labels additive. Removed controls have settings migration that keeps old stored values readable but hidden.

### Acceptance

Control audit proves every visible control changes runtime state. Benchmarks report baseline comparisons without hardcoded invented thresholds. Accessibility tests pass and cua audit finds labeled controls on all primary views.

## Phase 9. Release engineering, signing, secure updates

Depends on all phases. Tracing, diagnostics, and documentation already landed in Phase 0. Size M.

### Changes

- Release pipeline packaging. Windows signed installer and portable build first. Linux and macOS packages only after their sandbox and credential backends pass admission tests. No Windows release is blocked by unsolved platform sandbox work.
- SBOM, SHA-256 checksums, platform signatures. Windows Authenticode, macOS Developer ID and notarization, Linux detached signature.
- Signed update manifest with version, channel, artifact hashes, minimum version, and rollback protection. Pinned public key in app. Signature and hash verification before staging. Atomic swap with recovery record. Interrupted update leaves old version usable. Key rotation uses overlapping signatures. First release can ship manual signed download with updater disabled until verification tests pass.
- Docs cover trust model, sandbox admission matrix, credential backend per OS, transcript format and migration, recovery transactions, billing immutability, and update verification.

### Failure scenarios

Tampered artifact rejected. Downgrade rejected. Crash during staging leaves old version. Key rotation window.

### Rollback

Previous signed installer retained. Update record lets app roll back after failed first launch check. Unsupported platform packages are not published.

### Acceptance

Unsigned or tampered manifest and artifact rejected in tests. Interrupted update recovery test passes. Signed Windows release verifies and launches from clean machine. Docs and admission matrix match tested backends.

## Implementation start order

Plan-only response. No code changed in this document. Once implementation begins, the first verifiable units are these, each a small commit with its own test.

1. Phase 0.1. Add tracing, redaction layer, panic report, and diagnostics export with tests.
2. Phase 0.2. Add doc path and symbol checker plus CI on Windows with existing Clippy cleanup.
3. Phase 0.3. Add sandbox and containment spikes with adversarial fixtures and written go or no-go notes.
4. Phase 0.4. Add benchmark baseline harness and cua smoke script.
5. Phase 1.1. Implement pure policy resolver and precedence truth-table tests with no runtime enforcement change yet.

No further phase starts until its predecessor acceptance gate is green.

## Implementation status (start-order tranche)

Status of the five start-order slices as of this revision. Evidence commands were run from `d:\craft\code-desktop`. Detailed references: [`development/observability.md`](../development/observability.md), [`development/policy.md`](../development/policy.md), [`development/benchmarks.md`](../development/benchmarks.md), [`development/guardrails-and-testing.md`](../development/guardrails-and-testing.md), and the `spikes/*/README.md` matrices.

| Slice | Status | Evidence and notes |
| --- | --- | --- |
| 1. Phase 0.1 telemetry | Done | `crates/openagent-runtime/src/telemetry.rs` with rolling-file subscriber, redaction registry wired to `SecretStore`, panic-hook crash reports, and diagnostics export. `cargo test -j 1 -p openagent-runtime telemetry` and `-p openagent-runtime secrets` pass; `cargo check -p openagent-desktop --all-targets` clean. The wall-clock-flaky redaction test was replaced with a correctness-only large-log test. Gaps recorded in [`known-gaps.md`](../known-gaps.md): recovery transaction IDs and store schema version wait on Phase 4. |
| 2. Phase 0.2 doc checker and CI | Done | `scripts/guardrails/doc-check.mjs` (link, symbol, stale-count checks with a shrink-only escape hatch), `doc-symbols.json`, `feature-io-check.mjs` with a shrinking grandfather list, and `.github/workflows/ci.yml` with the Windows blocking gate plus advisory Linux/macOS compile jobs. Negative tests proved the checker catches broken links, missing sources, undefined symbols, stale counts, unlisted feature I/O, and count drift. The Clippy cleanup to `-D warnings` landed in the same tranche (see below). |
| 3. Phase 0.3 feasibility spikes | Done | Four standalone spikes under `spikes/` with written decisions: `fs-containment` GO (`cap-std` with caller-side validation and a hard-link policy), `terminal-emulator` PARTIAL GO (`vt100` output screen model; in-house input/selection/reflow), `credentials` GO (Windows Credential Manager via `keyring` 3.6.3, verified DPAPI migration plan), `sandbox-windows` GO (AppContainer + `CreateProcessW` attributes + Job Object in an audited `unsafe` leaf crate; restricted tokens alone NO-GO). Unvalidated platforms and untested probe areas are recorded in [`known-gaps.md`](../known-gaps.md). Spikes are deleted once their decisions land in code. |
| 4. Phase 0.4 benchmark harness and cua smoke | Done | `crates/openagent-runtime/benches/baseline.rs` (six deterministic cases, fixed-seed LCG fixtures, no invented latency targets), `scripts/bench/gate.mjs` (3-sigma variance gate, zero-dependency, `--record` support), `scripts/bench/baseline-recorded.json` recorded on the reference machine, and `scripts/cua-smoke.ps1` (explicit SKIP when `cua-driver` is absent, never a fake pass). A fresh `cargo bench` run passes the gate with every case inside 3 combined standard deviations, and the gate's REVIEW/error paths were proven with synthetic documents (exit 1 on inflated medians, exit 2 on missing files, bad schema, and case-set mismatch). The smoke script passed end to end on this machine: it launched the built app, found and labelled the GPUI window, and captured a non-empty screenshot. The CI step is advisory (`continue-on-error`). Caveat: `diff_hunk_apply` measures a bench-local reference implementation until a public hunk-apply API exists (Phase 7). |
| 5. Phase 1.1 pure policy resolver | Done | `crates/openagent-protocol/src/policy.rs` (workspace roots, trust, capability set, network/env policy, generation, `EffectivePolicy`, `InstructionBundle` with hash-verified deserialization, `ContentOrigin`) and `crates/openagent-runtime/src/policy.rs` (pure resolver with the seven-level precedence table and truth-table tests). Protocol and runtime policy test filters pass. No runtime enforcement change: `evaluate_permission` and `evaluate_mcp_permission` remain authoritative, per the slice contract. |

Tranche gate status: workspace Clippy now reaches zero warnings under `cargo clippy -j 1 --workspace --all-targets -- -D warnings`. The cleanup fixed roughly 95 mechanical warnings with real code changes (no public item renamed or removed; one pass-by-value signature tightened to a reference) and suppressed only two structural lints workspace-wide with justification comments in `Cargo.toml`: `too_many_lines` (giant legacy modules are monitored by `scripts/guardrails/file-size.mjs` instead) and `struct_excessive_bools` (config/settings/UI-state structs carry boolean flags by design). `cognitive_complexity` and `too_many_arguments` never fired and were not suppressed. With this, all five start-order slices and the Clippy gate are green.

Phase 1 follow-on slices (trust, handle-based filesystem containment, trusted-instruction core): landed after the start-order tranche. `crates/openagent-runtime/src/trust.rs` is the IO-free trust store over `PersistedData::workspace_trust` (missing records fail closed to `Untrusted`, Windows keys match case-insensitively), resolved into `FreehandTurnConfig::workspace_trust` by `apps/desktop/src/app.rs`; the resolver's `TrustCeiling` and hard-deny paths now read the real record, so an untrusted workspace hard-denies host execution even in Bypass until the user clicks **Trust workspace** in the chat banner (`features/chat/src/chat_view.rs`, wired via `set_on_trust_workspace` to `trust_active_workspace`). `crates/openagent-runtime/src/workspace_fs.rs` implements the Phase 1 TOCTOU-safe `WorkspaceFs` on `cap-std` (handle-relative reads/writes/list/mkdir/rename/remove, strict relative-path validation, version-checked temp-plus-rename writes, hard-link refusal where the link count is available, and adversarial tests including symlink/junction escapes and a swap race); the inspector editor read/write callbacks now route through it (`shell_exec::read_text_file_in` / `write_text_file_in` wired in `apps/desktop/src/app.rs`, with the inspector callbacks carrying the workspace root), while Freehand tool paths and the file listing do not use it yet. `crates/openagent-runtime/src/instructions.rs` implements the trusted-instruction core (bundle assembly, per-session persistence in `PersistedData::instruction_bundles` with version bump and bounded history, transcript v2 envelope, v1 migration with tamper recording, conversation-role validation, and request compilation with untrusted-guidance labeling), but Freehand still writes format v1 transcripts and does not call it yet. Persistent deny rules are also live: `PersistedData::deny_rules` is loaded into `FreehandTurnConfig::deny_rules`, mapped into `UserPolicySettings::deny_rules` (explicit deny beats grants, allow rules, and Bypass), and editable from the Permissions settings section's Saved Deny Rules list (remove callback wired in `app.rs`). Still open from Phase 1: Freehand wiring of transcript v2 and request-time bundle injection, trust revoke/management UI, `PolicyGeneration` pinning and cancellation, per-run trust change behavior (a trust grant applies to the next run), and routing Freehand tool file operations through `WorkspaceFs`. Verification for this tranche: workspace `cargo fmt --check`, Clippy `-D warnings`, all guardrails, the focused `trust`, `instructions`, `workspace_fs`, `shell_exec`, `policy`, and `resolver` test filters, and a full `cargo test -j 1 --workspace` run.

Follow-on tranche (P0 safety, per [`audit-and-roadmap.md`](audit-and-roadmap.md) Phase 0): completed in the same working tree. Session grants are scoped (`bash:<command>`, never the bare tool name); the five previously dead `AppSettings` loop guards (`max_agent_turns`, `max_consecutive_tool_failures`, `max_repeated_tool_calls`, `max_turn_tokens`, `turn_timeout_secs`) are enforced in `run_freehand_turn` with visible stop reasons and copied from `AppSettings` into `FreehandConfig` at run start; a token-aware head+tail cap (`max_tool_result_chars`) limits bash/MCP results entering the transcript; the streaming client lost its total 180 s timeout in favor of a connect timeout plus a last-chunk stall watchdog; model edits of transcript `system` messages are repaired back to the trusted harness region; every `git` invocation has a wall-clock timeout and `read_git_inspector_snapshot` runs a single `git status`; and all direct `std::fs`/`Command::new` usage in `features/inspector` was removed behind `openagent-runtime::shell_exec` callbacks, shrinking `feature-io-grandfather.json` to a single `chat_view.rs` metadata stat. The composer effort pill is honestly inert pending a persistence callback. This partially advances Phase 1's trusted-instructions goal (repair boundary landed; `InstructionBundle` persistence, request-time injection, `TrustStore`, handle-based `WorkspaceFs`, and resolver enforcement remain) and clears the audit roadmap's Phase 0 except its interactive-UI check. Full gate re-verified after the tranche: fmt, Clippy `-D warnings`, workspace tests, redaction canary, all five guardrails, and the benchmark gate are green.

## Implementation status (module-layer tranche, Phases 2 to 9)

This tranche lands the tested runtime modules for Phases 2, 3, 4, 6, 7, and 9, and repairs the working tree back to a green gate. It does **not** yet wire those modules into the desktop shell, the Freehand run loop, the inspector, or a release pipeline; the rows below state exactly what is live and what is module-only. Detailed contracts live in [`development/runtime-services.md`](../runtime/services.md), and every unwired surface is recorded in [`known-gaps.md`](../known-gaps.md).

| Slice | Status | Evidence and notes |
| --- | --- | --- |
| Phase 1 follow-on wiring (transcript v2, bundle injection, keychain) | Done in the working tree | `freehand.rs` now writes transcript format v2 (conversation messages only) and keeps a `transcript.json.v1.bak` backup when migrating format v1; the trusted instruction bundle is persisted per session as `instruction-bundle.json` and compiled into each provider request via `instructions::compile_request_messages`. `apps/desktop/src/app.rs` passes raw workspace `AGENTS.md` text through `FreehandTurnConfig::workspace_instructions` (so the bundle labels it trusted or untrusted) instead of duplicating it in the memory block. `secrets.rs` is backed by the OS keychain through `keyring` (Credential Manager, Keychain, Secret Service) and degrades to session-only memory with a visible warning when the keychain is unavailable; legacy `provider-secrets.json` is detected and left untouched, never decrypted by PowerShell. |
| Phase 2 OS sandbox and process service | Module only | `crates/openagent-runtime/src/process_service.rs`: fail-closed `SandboxAdmission` (every platform currently reports `Unsupported`; no admitted backend yet), `ProcessService::run` gated on `EffectivePolicy` (`HostExecution`, `SandboxRequirement`), env construction only from `EnvPolicy` via pure `build_env`, stdin null, capped stdout/stderr with truncation flag, timeout and pre-set cancellation kill, best-effort process-tree kill (`taskkill /T /F` on Windows, terminate/kill elsewhere), relative cwd rejected and cwd checked against `fs_read_roots`. Network and `fs_write_roots` enforcement remain sandbox-backend work and are documented as limitations. Not yet consumed by `HostShellExecutor`, hooks, git, or MCP stdio. |
| Phase 3 write leases and retry classification | Module only | `crates/openagent-runtime/src/lease.rs` is a clock-free in-memory lease state machine (`Active`, `Released`, `Expired`, `Stale`, `Reclaimed`) where heartbeat expiry alone never steals a lease and reclaim requires dead-owner liveness evidence; `db.rs` holds the SQLite `workspace_write_leases` table with a partial unique index, immediate-transaction acquisition, heartbeat, release, and stale reclaim. `crates/openagent-runtime/src/attempt.rs` adds the pure `AttemptRecord` state machine (`mark_dispatched` before bytes reach a target, `OutcomeUnknown` after a dispatch failure, retry only for `Safe` or `Idempotent` with a stable key and server support, `ReplaySupport` instead of bool pairs). Neither the run loop nor the terminal holds a lease yet. |
| Phase 4 SQLite authority, immutable billing, DB-backed recovery | Module only | `crates/openagent-runtime/src/db.rs`: forward-only versioned migrations with checksum verification, pre-migration backup, newer-schema refusal, `schema_migrations`, `workspace_write_leases`, `attempt_records`, append-only `billed_usage` with UPDATE/DELETE rejection triggers, and `recovery_transactions` with compare-and-swap transitions. `billing.rs` is the billing service over that ledger: priced or explicitly zero/estimated cost, idempotent duplicate request IDs, revisions bumped in the same immediate transaction as an insert, derived session/global aggregates, and restore invariance. `recovery.rs` is the recovery engine: txn-scoped staging/backup directories, SHA-256 before/after images, atomic temp-plus-rename apply, CAS state transitions, domain commit and `Committed` in one SQLite transaction, and idempotent hash-checked startup recovery that moves externally edited files to `NeedsManual` without overwriting them. The desktop app still persists `store.json`; the SQLite store is not yet the shell's authority. |
| Phase 5 provider state preservation | Types only | `crates/openagent-protocol/src/messages.rs` defines canonical messages and blocks (`text`, `image`, `tool_call`, `tool_result`, `reasoning`, `OpaqueBlock`), provider compatibility rules, `prepare_conversation_for_provider` with typed `OmittedBlock` notices, replay validation, and `ContinuationState` with lossless round-trip tests for signatures, reasoning items, tool IDs, and continuation tokens. No provider adapter, capability probe, model catalog merge, or provider retry classification is wired into `freehand.rs` or `agent.rs` yet. |
| Phase 6 harness request compiler and context cache | Module only | `crates/openagent-runtime/src/harness.rs` compiles a provider request from an immutable `InstructionBundle`, a transcript v2 envelope, and tool schemas: trusted bundle messages first, tampered transcript system roles reported/stripped and never forwarded, tool content labeled untrusted as data, an in-memory context cache keyed by transcript revision plus bundle version and content hash with bounded eviction, and a compaction guard that rejects smuggled system roles. Freehand still calls `instructions::compile_request_messages` directly. MCP capability parsing, per-server in-flight caps, and non-idempotent retry rules are not implemented. |
| Phase 7 terminal emulation and change review | Module only | `crates/openagent-runtime/src/terminal.rs` wraps the `vt100` screen model in an explicit-size emulator with bounded raw byte log, cell snapshot rendering, SGR 16/256/truecolor, alternate screen, wide cells and split UTF-8, bracketed paste, and in-house key encoding. `review.rs` is the pure change-origin and hunk layer: `FileChange { path, kind, base_hash, observed_hash, origin, hunks }`, snapshot attribution to `AgentTool`/`Subagent`/`External`/`Git`, context-plus-hash hunk apply, and revert that refuses to overwrite user or external edits. No PTY service, no inspector wiring, and the editor still uses `shell_exec`. |
| Phase 8 UI truth, performance, accessibility | Partially started | The Settings Providers and About surfaces now report real credential storage: `SettingsView::set_credential_storage` is fed `SecretStore::is_keychain_active()` and `SecretStore::storage_warning()` from `apps/desktop/src/app.rs`, replacing hardcoded DPAPI labels (and the Windows-only `cfg!` guess) with keychain or session-only wording. The inert-control audit, virtualization, frame-driven drain work, accessibility tree tests, and the remaining control audit remain open. |
| Phase 9 signed update verification | Module only | `crates/openagent-runtime/src/update.rs`: schema-versioned signed update manifest, Ed25519 verification through `ring` with key rotation support, artifact SHA-256 verification, downgrade refusal, crash-safe staging with an update record so an interrupted update leaves the old version usable. No packaging, signing, SBOM, or release pipeline is wired. |

Tranche gate status: `cargo clippy -j 1 --workspace --all-targets -- -D warnings` is clean, `cargo test -j 1 --workspace` is green, `sh scripts/guardrails.sh` passes all five checks, and the runtime and protocol libraries carry the module tests listed above. The workspace baseline was repaired on the way: `FreehandTurnConfig::workspace_instructions` is populated by the desktop shell, three protocol golden round-trip tests now compare re-serialized bytes from the reparsed struct instead of a sorted-key `Value`, two review diff-parser defects were fixed, and five Freehand tests were reconciled with the transcript v2/bundle and trust-ceiling contract.


## Implementation status (Phase 2 process-wiring tranche)

This tranche wires the Phase 2 process service into the Freehand host shell executor, empties the feature-I/O grandfather list, and adds the Phase 1 trust revoke surface. It still does not admit a sandbox backend and does not move git, hook, MCP stdio, plugin helper, or inspector shell spawning into `ProcessService`.

| Slice | Status | Evidence and notes |
| --- | --- | --- |
| Phase 2 host shell wiring | Done | `BashExecutor` gained defaulted `execute_with_policy` and `execute_in_context_with_policy` methods (existing mock executors are unchanged). `HostShellExecutor` now runs all four methods through `ProcessService::run`: `bash -lc <command>` as `program`/`args`, `cwd` = workspace root, `FREEHAND_SESSION` passed as request-scoped `extra_env`, timeout clamped to 1..=86_400 s, `output_cap_bytes` from `max_output_bytes`, and the cancel flag forwarded so timeout, cancellation, output cap, and best-effort process-tree kill come from the service. `execute`/`execute_in_context` build a default host policy (roots = workspace root, baseline env allowlist, `HostExecution::Allowed`, `SandboxRequirement::NotRequired`); the production call sites (main loop bash tool and subagent bash path) resolve the run's `EffectivePolicy` with `resolve_policy` and pass it in, with the subagent worktree and session directory added to the read/write roots so the lexical cwd check admits them. `ProcessRequest` gained `extra_env` (literal request-scoped variables that override allowlisted parent values). |
| Phase 2 baseline host env allowlist | Done | `crates/openagent-runtime/src/policy.rs` adds `baseline_host_env_allowlist() -> EnvPolicy` (PATH, PATHEXT, HOME, USERPROFILE, HOMEDRIVE, HOMEPATH, USER, LOGNAME, SHELL, LANG, LC_ALL, TERM, TMPDIR, TEMP, TMP, SYSTEMROOT, COMSPEC, WINDIR, APPDATA, LOCALAPPDATA, PROGRAMDATA, PROGRAMFILES, OS) and `build_policy_request` now carries it in `UserPolicySettings::env_allowlist`, so host commands keep PATH while provider key variables stay excluded. Tests cover ordinary names allowed, credential-like names rejected, and the resolver carrying the allowlist into `EffectivePolicy::env`. |
| Phase 2 feature-I/O grandfather list emptied | Done | The last grandfathered direct I/O (`AttachedFile::from_path` `std::fs::metadata` in `features/chat/src/chat_view.rs`) is replaced by the `ChatWorkspaceView::set_on_file_size` callback port wired in `apps/desktop/src/app.rs` to the new `openagent_runtime::shell_exec::file_size_bytes` helper. `scripts/guardrails/feature-io-grandfather.json` is `{}` and `feature-io-check` reports zero grandfathered usages. |
| Phase 1 trust revoke UI | Done | Settings -> Permissions now renders a **Trusted Workspaces** list (`SettingsView::set_trusted_workspaces`, fed from `trust::records` filtered by `is_trusted` in `sync_views`) with a per-workspace **Revoke** button (`set_on_revoke_trust`) wired in `apps/desktop/src/app.rs` to `openagent_runtime::trust::set_untrusted`, store save, notice, and `sync_views` refresh. Revocation applies to the next run and updates the chat banner immediately. |

Still open after this tranche:

- **Sandbox backend.** `SandboxAdmission` still reports `Unsupported` on every platform; no AppContainer/Job Object leaf crate exists, so sandboxed execution fails closed.
- **Remaining direct spawn sites.** `agent.rs` hooks, `git.rs`, `mcp.rs` stdio servers, `plugins.rs`/`openai_plugins.rs` git helpers, and `shell_exec.rs` inspector shell commands still call `std::process::Command` directly and do not consume `EffectivePolicy`.
- **Phase 1 residuals.** `PolicyGeneration` pinning and cancellation at run boundaries, Freehand tool file operations through `WorkspaceFs`, permission-prompt metadata (origin, cwd, generation, effective sandbox, subagent chain), and plugin `allow_network`/`allow_shell_hooks` mapping.
- **Phases 3 to 9 wiring.** The module layer remains module-only except for the Freehand pieces described above; the desktop shell still persists `store.json`.

Tranche gate status: `cargo test -j 1 --workspace` green, `cargo clippy -j 1 --workspace --all-targets -- -D warnings` clean, `cargo fmt --all -- --check` clean, and `sh scripts/guardrails.sh` passes all five checks with zero grandfathered feature I/O.


## Implementation status (Phase 1 residual tranche)

This tranche closes two Phase 1 residual items. It does not start Phase 2's remaining acceptance items (Windows sandbox backend, `ProcessService` wiring for git/hooks/MCP stdio/plugin helpers/inspector shell, credential import), and it does not implement `PolicyGeneration` pinning and cancellation at run boundaries.

| Slice | Status | Evidence and notes |
| --- | --- | --- |
| Permission prompt metadata | Done | `PermissionRequest` in `crates/openagent-protocol/src/models.rs` gains `origin: Option<ContentOrigin>`, `cwd: Option<String>`, `policy_generation: Option<PolicyGeneration>`, `effective_sandbox: Option<String>`, `run_id: Option<String>`, and `subagent_chain: Vec<String>` (all `#[serde(default)]`). Both `PermissionNeeded` emission sites in `freehand.rs` (main-loop bash and MCP tool calls) populate them: origin is `ContentOrigin::AgentTool { run_id, tool_call_id }`, cwd is the absolute workspace root, generation is the resolved `EffectivePolicy::generation`, effective sandbox is labeled from `sandbox_required` (`host-process (no OS sandbox admitted)` or `sandbox required (unavailable - no admitted backend)`), run id is the requesting run, and the subagent chain is empty because subagents fail closed on `Ask` and never prompt interactively. The chat approval card in `features/chat/src/chat_view.rs` renders the present values in muted text and omits absent ones. |
| Handle-relative workspace file listing | Done | `WorkspaceFs` gains `WorkspaceEntryKind` (`File`, `Directory`, `Symlink`, `Other`), `WorkspaceEntry`, `list_root_entries()`, and `list_entries(rel)` that enumerate an already-open directory handle (`Dir::entries` + `DirEntry::file_type`) without reopening entries by name; symlinks, junctions, and reparse points classify as `Symlink` and are never followed. `shell_exec::list_workspace_files` now walks handle-relative entries only, skips `SKIP_DIRS`, emits regular files only, sorts before applying `limit`, and returns `(forward-slash relative path, root-joined path)`. Tests cover nested dirs with skipped VCS/build dirs, a junction/symlink escape that must not be listed, and sort-before-limit ordering. |

Still open from Phase 1:

- `PolicyGeneration` pinning on active runs, cancellation at the next boundary, and stale-approval rejection when trust or policy changes mid-run.
- `ContentOrigin` wrapping of tool outputs, MCP resources, file contents, and subagent output before they reach the model (the `harness.rs` origin labels are still not called by Freehand).
- Untrusted workspace hooks, plugin scripts, and skills staying inactive until trust is granted (plugin `allow_network`/`allow_shell_hooks` flags are also unmapped).
- Model-proposed rules from untrusted content requiring explicit confirmation; rules are only created by the user's own approval action today.

Tranche gate status: `cargo fmt --all -- --check` clean, `cargo clippy -j 1 --workspace --all-targets -- -D warnings` clean, `cargo test -j 1 --workspace` green, `cargo test -j 1 -p openagent-runtime telemetry` green, and `scripts/guardrails` pass all five checks with zero grandfathered feature I/O.


## Implementation status (Phase 1 completion tranche)

All four Phase 1 residual deliverables are implemented, tested, and documented. This closes the Phase 1 acceptance gate on this host; the visual light/dark check of the permission card metadata is recorded as unverified in [`known-gaps.md`](../known-gaps.md).

| Deliverable | Status | Evidence and notes |
| --- | --- | --- |
| 1. `PolicyGeneration` pinning, boundary cancellation, stale-approval rejection | Done | `openagent_protocol::PermissionResponse { decision, policy_generation, confirmed }` (`crates/openagent-protocol/src/models.rs`) carries the generation an approval answered. `FreehandTurnConfig` gains `pinned_policy_generation: Option<PolicyGeneration>` and `live_policy_generation: Option<Arc<AtomicU64>>`. At run start Freehand pins the generation (using the shell's pinned value when supplied) by seeding `PolicyRequest::previous_policy`, so every `resolve_policy` call in the run reports the pinned generation and every `PermissionRequest.policy_generation` carries it. `policy_generation_is_current` compares the shared live generation with the pinned one; the run checks it at tool boundaries (main loop and subagent bash path) and before executing an approved tool. An approval whose `policy_generation` differs from the pinned generation, or whose live generation was revoked, is treated as denied with explicit stale/revoked feedback and the run stops with `Policy changed: workspace trust or permissions were revoked.`. The shell owns the generation counter (`live_policy_generation` in `app.rs`), bumps it through `bump_policy_generation` on trust grant/revoke, workspace switch, allow/deny rule changes, settings updates, plugin/MCP policy changes, permanent-rule additions, and the composer permission-mode pill (new `set_on_permission_mode_change` callback), cancelling any active run at the next boundary. Tests: mid-run revoke, pending-grant denial, stale-generation approval rejection. |
| 2. `ContentOrigin` wrapping into the model request | Done | `freehand.rs::compiled_request_messages` now compiles the provider request through `harness::compile_request_with_revision` on a v2 envelope of the conversation. Tool-role messages are wrapped in the untrusted-origin marker with a `MessageOrigin`: `AgentTool { run_id, tool_call_id }` for tool calls (including MCP calls), `Subagent { run_id: tool_call_id }` for `spawn_subagent` results, and `ContentOrigin::External` for unmatched tool output; tool outputs, MCP results, file contents (read through tools), and subagent output therefore reach the model labeled untrusted data, never trusted system authority. Smuggled `system`/`developer` transcript roles are stripped and reported before compilation; the trusted `InstructionBundle` system messages stay first. Tests: tool output wrapped with the AgentTool canonical label, subagent output wrapped with the Subagent label, smuggled v2 system role dropped while the bundle prefix remains, existing bundle-preference test unchanged. |
| 3. Untrusted-workspace gating for hooks, plugins, skills | Done | Runtime (`freehand.rs`): `hooks_active_for_trust` disables all PreToolUse/PostToolUse/OnTurnEnd hook execution when `workspace_trust` is `Untrusted`; `skill_usable_for_trust` hides `scope == "workspace"` skills from `load_skill` and from the `has_enabled_skills` tool-definition gate (global and plugin skills stay available). Shell (`app.rs`, `extensions.rs`): `active_workspace_trusted` (fail-closed on missing record), `rescan_skills` filters workspace-scope skills out of `discovered_skills` when untrusted (so the skills prompt and catalog inherit the filter), `build_freehand_extensions` applies `skills_for_workspace_trust` and `hooks_for_workspace_trust` (no hooks for an untrusted workspace), and session-start hooks in the shell are gated on `active_workspace_trusted`. Tests: untrusted workspace hook does not run and no `HookExecuted` is emitted, trusted workspace hook writes its marker and emits `HookExecuted`, untrusted workspace skill is not advertised or loadable and its body never reaches a tool result, trusted workspace skill loads normally, plus extensions.rs unit tests for the two pure filters. |
| 4. Model-proposed-rule gating | Done | Permanent allow rules reach `PersistedData::allow_rules` only through the `Finished` event's `new_permanent_rules`, and the Freehand `AllowAlways` branches push to that list only when `PermissionResponse.confirmed` is `true` (the shell sets `confirmed: true` only from the approval card click via `PermissionResponse::user_confirmed`; `stop_streaming` and drop paths send unconfirmed `Deny`). An unconfirmed `AllowAlways` degrades to a session-only grant and never persists. Nothing in the runtime parses rules from model or tool text. Tests: unconfirmed `AllowAlways` adds no permanent rule, confirmed `AllowAlways` persists the suggested rule, and untrusted content impersonating a rule/permission grant in a tool result leaves `persistent_rules`, `new_permanent_rules`, and session grants unchanged. |

Phase 1 acceptance gate status on this host: precedence truth tables and TOCTOU swap-race tests remain green; an untrusted workspace is denied host execution (cannot reach host env or trusted instructions) because the trust ceiling hard-denies bash at rank 1 and transcript system edits cannot override the bundle; the mock-provider request contains the trusted bundle and untrusted-labeled tool output after transcript edits; untrusted workspace guidance is labeled untrusted. Gate commands run after the last edit: `cargo fmt --all -- --check`, `cargo clippy -j 1 --workspace --all-targets -- -D warnings`, `cargo test -j 1 --workspace`, `cargo test -j 1 -p openagent-runtime telemetry`, `scripts/guardrails.ps1`, and `scripts/cua-smoke.ps1` (explicit outcome recorded in the session report). Remaining caveats recorded in [`known-gaps.md`](../known-gaps.md): the permission card metadata and the mode-pill callback were verified by compile/clippy/unit tests only (no running-app visual check), `subagent_chain` is empty at every prompt site because subagents fail closed on `Ask`, and plugin `allow_network`/`allow_shell_hooks` flags are still unmapped.

## Implementation status (Phase 2 completion tranche)

Phase 2 is complete on Windows (Linux and macOS OS sandboxes and keychain backends remain `Unsupported` / `UNVERIFIED-EXTERNAL` until validated on those hosts).

| Deliverable | Status | Evidence and notes |
| --- | --- | --- |
| Audited Windows sandbox & DPAPI leaf crate | Done | `crates/openagent-sandbox-windows/` isolates all Win32 `unsafe` (`#![deny(unsafe_op_in_unsafe_fn)]`, `// SAFETY:` on every block, RAII `Drop` wrappers): `AppContainer` profile (`openagent.sandbox.v1`) behind a process-wide mutex, `CreateProcessW` + `STARTUPINFOEXW` (`SECURITY_CAPABILITIES` + `HANDLE_LIST`), direct Win32 DACL grants/revokes with refcounting and broad-root rejection, `JobObject` (`KILL_ON_JOB_CLOSE`), isolated UTF-16 env block, capped pipe drains, and `dpapi_unprotect_current_user` (zero PowerShell, 20-byte header check, volatile-zero `Drop`). Adversarial tests pass on Windows 11. |
| `ProcessService` sandbox admission & spawn consolidation | Done | `crates/openagent-runtime/src/process_service.rs` admits `SandboxAdmission::WindowsAppContainer` on Windows when `probe()` succeeds and all five capabilities are present (`Unsupported` fail-closed on incomplete probes, `HostProcess`, Linux, and macOS), routes mandatory-sandbox `run()` calls through `openagent_sandbox_windows::run_scoped` (filling container scratch env vars without leaking parent profile paths; `AllowDomains` fails closed), sets `CREATE_NO_WINDOW` on Windows host spawns, and adds `spawn_piped` / `PipedProcess` (fail-closed for mandatory sandboxes). All remaining runtime spawns (`agent.rs` hooks, `git.rs`, `plugins.rs`, `openai_plugins.rs`, `shell_exec.rs` inspector shell, `mcp.rs` stdio) now route through `ProcessService`. |
| Legacy DPAPI one-time migration | Done | `crates/openagent-runtime/src/secrets.rs` adds pure strict base64 decoding, envelope validation, one-time migration via `openagent_sandbox_windows::dpapi_unprotect_current_user` (zero PowerShell), read-back verification, rollback on failure leaving `provider-secrets.json` untouched with a scrubbed warning, encrypted backup (`provider-secrets.json.migrated.bak`), and migration marker (`credentials.migration.json`) before deleting the legacy file. |
| Feature I/O zero & landed spikes deleted | Done | `scripts/guardrails/feature-io-grandfather.json` is empty (`{}`). Landed spikes `spikes/sandbox-windows`, `spikes/fs-containment`, and `spikes/credentials` were deleted; only `spikes/terminal-emulator` remains until Phase 7. |

## Implementation status (Phase 3 completion tranche)

Phase 3 is complete in the working tree: exclusive SQLite-backed workspace write leases, terminal write-lease guard, lease-owner UI indicator, and persisted `AttemptRecord` dispatch safety are wired and tested.

| Deliverable | Status | Evidence and notes |
| --- | --- | --- |
| SQLite lease handle & shell wiring | Done | `apps/desktop/src/app.rs` opens `<data_dir>/openagent.sqlite` via `SqliteStore::open` (degrading cleanly with a startup warning on error), generates a per-process `boot_id`, passes both into `FreehandTurnConfig`, releases active leases owned by a deleted session in `delete_session()`, acquires/releases an exclusive lease around `run_inspector_terminal()` (failing closed on conflict and naming the owner), and feeds `ChatWorkspaceView::set_write_lease_owner()` from `sync_views()` (`features/chat/src/chat_view.rs` renders a compact `Write lock: <owner>` pill using `cx.theme()` tokens only). |
| Freehand lease guard & subagent inheritance | Done | `crates/openagent-runtime/src/freehand.rs` adds `RunLeaseGuard` (Unix-second `heartbeat()` at turn/tool boundaries, `Drop` releases), lazily acquires an exclusive lease on the first mutating action (`bash`, write-mode `spawn_subagent`, MCP call; `Plan` and read-only actions skip lease acquisition), lets subagents inherit the parent lease without re-acquiring, and fails closed on `LeaseConflict` naming `owner_session_id`, `owner_run_id`, and `lease_id` (no silent queue). Workspace keys match the shell (`WorkspaceRoot` string, lowercased on Windows). |
| `AttemptRecord` dispatch safety | Done | `freehand.rs` classifies `update_plan` as `Safe` and `bash`/`spawn_subagent`/MCP calls as `NonIdempotent`, commits `Prepared -> Dispatched` in SQLite (dropping the mutex) before executing any tool or MCP call, and finalizes to `Confirmed`, `Failed`, or `OutcomeUnknown` (timeout, cancel, transport/spawn error, missing exit code) with zero automatic retry after dispatch. |
| Phase 3 acceptance tests | Done | `freehand.rs` adds `write_lease_blocks_second_session_and_names_owner`, `write_lease_stale_reclaim_vs_live_owner`, `non_idempotent_tool_records_dispatched_before_exec_and_outcome_unknown_on_transport_err`, and `mcp_dispatch_error_marks_outcome_unknown_and_executes_once`. |

## Implementation status (Phase 4 completion tranche — partial SQLite authority)

Immutable `billed_usage` recording, live crash-context telemetry, SQLite startup integrity/recovery inspection, non-destructive transcript v2 verification, and restore-invariant billing are wired and tested. **Still open from Phase 4:** migrating settings/sessions/checkpoints/UI projections from `store.json` to SQLite as the single persistence authority, and running `RecoveryEngine::recover_on_startup` per workspace root during startup.

| Deliverable | Status | Evidence and notes |
| --- | --- | --- |
| Telemetry live schema & recovery txn IDs | Done | `crates/openagent-runtime/src/telemetry.rs` adds `set_crash_schema_version`, `crash_schema_version`, `set_active_recovery_transactions`, and `active_recovery_transactions`; `install_panic_hook` and `export_diagnostics` consume them instead of hardcoded empty lists. `CURRENT_SCHEMA_VERSION` stays exported as fallback. |
| Immutable `billed_usage` in Freehand | Done | `freehand.rs` inserts append-only `BilledUsage` rows via `SqliteStore::insert_billed_usage` after every completed provider turn (`UsageSource::Provider` or `UsageSource::Estimated`, deterministic `request_id` including retry attempt, idempotent duplicates), and floors `effective_initial_session_usage` against `usage_totals_for_session` so checkpoint restore never resets budget enforcement. Tests: `billed_usage_records_every_provider_request_and_dedupes_request_id`, `billed_usage_survives_checkpoint_restore_unchanged`, `billed_usage_records_estimated_row_when_usage_omitted`. |
| Shell startup integrity, recovery inspection & restore invariance | Done | `apps/desktop/src/app.rs` runs `integrity_check()`, registers `schema_version()` and incomplete `recovery_transactions` IDs with `telemetry`, checks `transcript.json` v2/v1 non-destructively at startup (warning on corruption without overwriting), and clamps restored session totals against SQLite `billed_usage` totals in `restore_checkpoint`. |
| Full `store.json` -> SQLite authority migration | Open | `store.json` still coexists with `openagent.sqlite` for settings/sessions/checkpoints. |

## Implementation status (Phase 5 completion tranche — partial)

Provider retry classification (no post-delta or post-tool-call replay), per-provider model catalog merging, delete cleanup with warning, and owner-matched provider selection are live and tested. **Still open from Phase 5:** wiring `openagent_protocol::messages` `OpaqueBlock`/`ContinuationState` into a native second adapter (e.g., Anthropic Messages), `ProviderCapabilities` probing, and adding an unambiguous `provider_id` field to `ModelConfig`.

| Deliverable | Status | Evidence and notes |
| --- | --- | --- |
| Provider retry classification & replay guard | Done | `crates/openagent-runtime/src/agent.rs` adds `ProviderRetryDecision` and `classify_provider_retry` (`StopAfterToolCall` > `StopAfterDelta` > `Retry` for connect errors / 429 / 5xx > `StopNonRetryable`). `freehand.rs` enforces it in both the main streaming loop and subagent loop, including stall/stream-error paths, preserving partial text and never replaying after any delta or tool call. Tests: `classify_provider_retry_handles_all_variants_and_edge_cases`, `mid_stream_disconnect_after_delta_preserves_partial_without_replay`, `stream_disconnect_after_tool_call_never_replays`, `pre_delta_503_retries_with_distinct_billed_attempts`. |
| Per-provider model catalog & provider selection | Done | `apps/desktop/src/app.rs` merges models per provider in `fetch_models_for_provider()` (`merge_provider_models`), guards against stale fetches after delete/rename, prunes deleted provider models and warns on affected sessions in `delete_provider()` (`prune_models_for_deleted_provider`), falls back orphaned models cleanly, and resolves the owning provider in `send_prompt()` (`resolve_provider_for_model`). Covered by unit tests under `provider_catalog_tests`. |
| `OpaqueBlock` / native second adapter / capability probe | Open | `crates/openagent-protocol/src/messages.rs` types and golden round-trip tests pass; no native second provider adapter or capability probe is wired yet. |

## Implementation status (Phase 6 completion tranche)

Phase 6 is complete in the working tree: `harness::ContextCache` and `guard_compacted_transcript` are live in Freehand, MCP `initialize` capabilities and default `max_in_flight = 1` are enforced, and the Phase 3 `PreWriteTransport` fix already guarantees zero post-write auto-retry for stdio MCP calls.

| Deliverable | Status | Evidence and notes |
| --- | --- | --- |
| Harness `ContextCache` & compaction guard | Done | `freehand.rs` creates one bounded `harness::ContextCache` per run keyed by `(transcript_revision, bundle_version, content_hash)`, tracks revision bumps across retries/compaction/revert/batch completion, and runs `harness::guard_compacted_transcript` in `try_emergency_compact` before backup/write so smuggled `system`/`developer` roles cannot survive compaction. Tests: `context_cache_reuses_entry_for_same_revision_and_invalidates_on_change`, `compaction_guard_rejects_smuggled_system_role`. |
| MCP `initialize` capability parsing & concurrency cap | Done | `crates/openagent-runtime/src/mcp.rs` adds `McpCapabilities`, `parse_initialize_capabilities`, `DEFAULT_MAX_IN_FLIGHT = 1`, `effective_max_in_flight`, and `McpConnectionPool::{max_in_flight_for, session_capabilities}`. Both stdio and HTTP probes skip `tools/list` when `capabilities.tools` is absent; no `resources/*` or `prompts/*` calls are issued. Tests: `initialize_missing_tools_capability_advertises_no_tools`, `initialize_with_tools_and_list_changed_parses_capabilities`, `effective_max_in_flight_defaults_to_one_and_honors_explicit_opt_in`. |
| Non-idempotent tool & MCP retry safety | Done | Landed across Phases 3 and 6 (`PreWriteTransport` in `mcp.rs`, `AttemptRecord` in `freehand.rs`, `mcp_dispatch_error_marks_outcome_unknown_and_executes_once`). |

## Implementation status (Phases 7–9 targeted completion tranche)

| Phase | Slice landed | Evidence & remaining open items |
| --- | --- | --- |
| Phase 7 (partial) | `diff_hunk_apply` benchmark wired to `openagent_runtime::review` | `crates/openagent-runtime/benches/baseline.rs` now measures `review::parse_git_diff` + `FileChange::apply_hunks` with SHA-256 hash guards instead of the bench-local copy (all six case names unchanged). **Open:** ConPTY / openpty `TerminalService` + cell-grid inspector UI, removing `shell_exec::run_terminal_command`, wiring `review.rs` conflict-guarded hunk apply/revert into the inspector, deleting `spikes/terminal-emulator`. |
| Phase 8 (partial) | Command Palette keyboard navigation + `AutomationKind::Command` direct execution + credential storage labels | `apps/desktop/src/dialogs/palette.rs` adds `selected_index`, Up/Down arrow navigation with wrap-around, `scroll_to_item`, `list_active` highlight (`cx.theme()` only), and `Enter` executing the selected item. `apps/desktop/src/app.rs` runs `AutomationKind::Command` directly through `ProcessService::run` off the UI thread (gated on workspace trust + exclusive SQLite write lease, scrubbed output, exit code surfaced). **Open:** `System` OS theme detection, inert-control cleanup (`ExecutionEnv` pills, effort pill, embedded `Preview`, separate `SideQuestion`), transcript/session/file virtualization, frame-driven drain, AccessKit/a11y tree tests, and cua UIA audit. |
| Phase 9 (partial) | Windows release staging, CycloneDX 1.5 SBOM, SHA-256 sums, signing hook | `scripts/release/package-windows.ps1` (PS 5.1) builds/stages `openagent-windows-x64`, generates a deterministic CycloneDX 1.5 `sbom.cdx.json` from `cargo metadata --locked`, zips the portable archive, writes `SHA256SUMS.txt`, and exposes an Authenticode signing hook (logs `UNVERIFIED-EXTERNAL` when cert/`signtool.exe` are absent). **Open:** wiring `update.rs` into the app update flow, Authenticode/Developer ID/Linux signing certs, clean-machine installer test, and platform packages for unvalidated OSes. |
