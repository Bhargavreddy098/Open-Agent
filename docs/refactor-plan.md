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

Status of the five start-order slices as of this revision. Evidence commands were run from `d:\craft\claude-code-desktop`. Detailed references: [`development/observability.md`](development/observability.md), [`development/policy.md`](development/policy.md), [`development/benchmarks.md`](development/benchmarks.md), [`development/guardrails-and-testing.md`](development/guardrails-and-testing.md), and the `spikes/*/README.md` matrices.

| Slice | Status | Evidence and notes |
| --- | --- | --- |
| 1. Phase 0.1 telemetry | Done | `crates/openagent-runtime/src/telemetry.rs` with rolling-file subscriber, redaction registry wired to `SecretStore`, panic-hook crash reports, and diagnostics export. `cargo test -j 1 -p openagent-runtime telemetry` and `-p openagent-runtime secrets` pass; `cargo check -p openagent-desktop --all-targets` clean. The wall-clock-flaky redaction test was replaced with a correctness-only large-log test. Gaps recorded in [`known-gaps.md`](known-gaps.md): recovery transaction IDs and store schema version wait on Phase 4. |
| 2. Phase 0.2 doc checker and CI | Done | `scripts/guardrails/doc-check.mjs` (link, symbol, stale-count checks with a shrink-only escape hatch), `doc-symbols.json`, `feature-io-check.mjs` with a shrinking grandfather list, and `.github/workflows/ci.yml` with the Windows blocking gate plus advisory Linux/macOS compile jobs. Negative tests proved the checker catches broken links, missing sources, undefined symbols, stale counts, unlisted feature I/O, and count drift. The Clippy cleanup to `-D warnings` landed in the same tranche (see below). |
| 3. Phase 0.3 feasibility spikes | Done | Four standalone spikes under `spikes/` with written decisions: `fs-containment` GO (`cap-std` with caller-side validation and a hard-link policy), `terminal-emulator` PARTIAL GO (`vt100` output screen model; in-house input/selection/reflow), `credentials` GO (Windows Credential Manager via `keyring` 3.6.3, verified DPAPI migration plan), `sandbox-windows` GO (AppContainer + `CreateProcessW` attributes + Job Object in an audited `unsafe` leaf crate; restricted tokens alone NO-GO). Unvalidated platforms and untested probe areas are recorded in [`known-gaps.md`](known-gaps.md). Spikes are deleted once their decisions land in code. |
| 4. Phase 0.4 benchmark harness and cua smoke | Done | `crates/openagent-runtime/benches/baseline.rs` (six deterministic cases, fixed-seed LCG fixtures, no invented latency targets), `scripts/bench/gate.mjs` (3-sigma variance gate, zero-dependency, `--record` support), `scripts/bench/baseline-recorded.json` recorded on the reference machine, and `scripts/cua-smoke.ps1` (explicit SKIP when `cua-driver` is absent, never a fake pass). A fresh `cargo bench` run passes the gate with every case inside 3 combined standard deviations, and the gate's REVIEW/error paths were proven with synthetic documents (exit 1 on inflated medians, exit 2 on missing files, bad schema, and case-set mismatch). The smoke script passed end to end on this machine: it launched the built app, found and labelled the GPUI window, and captured a non-empty screenshot. The CI step is advisory (`continue-on-error`). Caveat: `diff_hunk_apply` measures a bench-local reference implementation until a public hunk-apply API exists (Phase 7). |
| 5. Phase 1.1 pure policy resolver | Done | `crates/openagent-protocol/src/policy.rs` (workspace roots, trust, capability set, network/env policy, generation, `EffectivePolicy`, `InstructionBundle` with hash-verified deserialization, `ContentOrigin`) and `crates/openagent-runtime/src/policy.rs` (pure resolver with the seven-level precedence table and truth-table tests). Protocol and runtime policy test filters pass. No runtime enforcement change: `evaluate_permission` and `evaluate_mcp_permission` remain authoritative, per the slice contract. |

Tranche gate status: workspace Clippy now reaches zero warnings under `cargo clippy -j 1 --workspace --all-targets -- -D warnings`. The cleanup fixed roughly 95 mechanical warnings with real code changes (no public item renamed or removed; one pass-by-value signature tightened to a reference) and suppressed only two structural lints workspace-wide with justification comments in `Cargo.toml`: `too_many_lines` (giant legacy modules are monitored by `scripts/guardrails/file-size.mjs` instead) and `struct_excessive_bools` (config/settings/UI-state structs carry boolean flags by design). `cognitive_complexity` and `too_many_arguments` never fired and were not suppressed. With this, all five start-order slices and the Clippy gate are green.

Phase 1 follow-on slices (trust, handle-based filesystem containment, trusted-instruction core): landed after the start-order tranche. `crates/openagent-runtime/src/trust.rs` is the IO-free trust store over `PersistedData::workspace_trust` (missing records fail closed to `Untrusted`, Windows keys match case-insensitively), resolved into `FreehandTurnConfig::workspace_trust` by `apps/desktop/src/app.rs`; the resolver's `TrustCeiling` and hard-deny paths now read the real record, so an untrusted workspace hard-denies host execution even in Bypass until the user clicks **Trust workspace** in the chat banner (`features/chat/src/chat_view.rs`, wired via `set_on_trust_workspace` to `trust_active_workspace`). `crates/openagent-runtime/src/workspace_fs.rs` implements the Phase 1 TOCTOU-safe `WorkspaceFs` on `cap-std` (handle-relative reads/writes/list/mkdir/rename/remove, strict relative-path validation, version-checked temp-plus-rename writes, hard-link refusal where the link count is available, and adversarial tests including symlink/junction escapes and a swap race); the inspector editor read/write callbacks now route through it (`shell_exec::read_text_file_in` / `write_text_file_in` wired in `apps/desktop/src/app.rs`, with the inspector callbacks carrying the workspace root), while Freehand tool paths and the file listing do not use it yet. `crates/openagent-runtime/src/instructions.rs` implements the trusted-instruction core (bundle assembly, per-session persistence in `PersistedData::instruction_bundles` with version bump and bounded history, transcript v2 envelope, v1 migration with tamper recording, conversation-role validation, and request compilation with untrusted-guidance labeling), but Freehand still writes format v1 transcripts and does not call it yet. Persistent deny rules are also live: `PersistedData::deny_rules` is loaded into `FreehandTurnConfig::deny_rules`, mapped into `UserPolicySettings::deny_rules` (explicit deny beats grants, allow rules, and Bypass), and editable from the Permissions settings section's Saved Deny Rules list (remove callback wired in `app.rs`). Still open from Phase 1: Freehand wiring of transcript v2 and request-time bundle injection, trust revoke/management UI, `PolicyGeneration` pinning and cancellation, per-run trust change behavior (a trust grant applies to the next run), and routing Freehand tool file operations through `WorkspaceFs`. Verification for this tranche: workspace `cargo fmt --check`, Clippy `-D warnings`, all guardrails, the focused `trust`, `instructions`, `workspace_fs`, `shell_exec`, `policy`, and `resolver` test filters, and a full `cargo test -j 1 --workspace` run.

Follow-on tranche (P0 safety, per [`audit-and-roadmap.md`](audit-and-roadmap.md) Phase 0): completed in the same working tree. Session grants are scoped (`bash:<command>`, never the bare tool name); the five previously dead `AppSettings` loop guards (`max_agent_turns`, `max_consecutive_tool_failures`, `max_repeated_tool_calls`, `max_turn_tokens`, `turn_timeout_secs`) are enforced in `run_freehand_turn` with visible stop reasons and copied from `AppSettings` into `FreehandConfig` at run start; a token-aware head+tail cap (`max_tool_result_chars`) limits bash/MCP results entering the transcript; the streaming client lost its total 180 s timeout in favor of a connect timeout plus a last-chunk stall watchdog; model edits of transcript `system` messages are repaired back to the trusted harness region; every `git` invocation has a wall-clock timeout and `read_git_inspector_snapshot` runs a single `git status`; and all direct `std::fs`/`Command::new` usage in `features/inspector` was removed behind `openagent-runtime::shell_exec` callbacks, shrinking `feature-io-grandfather.json` to a single `chat_view.rs` metadata stat. The composer effort pill is honestly inert pending a persistence callback. This partially advances Phase 1's trusted-instructions goal (repair boundary landed; `InstructionBundle` persistence, request-time injection, `TrustStore`, handle-based `WorkspaceFs`, and resolver enforcement remain) and clears the audit roadmap's Phase 0 except its interactive-UI check. Full gate re-verified after the tranche: fmt, Clippy `-D warnings`, workspace tests, redaction canary, all five guardrails, and the benchmark gate are green.
