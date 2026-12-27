# Runtime service modules (Phases 2, 3, 4, 6, 7, 9)

This page documents the `openagent-runtime` modules added for the refactor plan's later phases. Each module is implemented and unit-tested, and each is currently **module-only**: the desktop shell, the Freehand run loop, the inspector, and a release pipeline do not call it yet. [`../known-gaps.md`](../known-gaps.md) tracks every unwired surface, and [`../refactor-plan.md`](../plans/refactor-plan.md) carries the status table.

## `db.rs` - SQLite authority

`SqliteStore` (aliased `Db`) is the single durable authority for workspace write leases, attempt records, billed usage, and recovery transactions.

- **Schema and migrations.** Forward-only, checksummed rows in `schema_migrations`, a pre-migration database backup, an integrity check, refusal to open a database newer than the app (`APP_SCHEMA_VERSION`), and a tampered-checksum abort.
- **Write leases.** `workspace_write_leases` has a partial unique index enforcing one active lease per workspace. `acquire_lease` is one immediate transaction, `heartbeat_lease` touches only the owning lease, `release_lease` requires the owner, and `reclaim_stale_lease` only reclaims stale rows inside the transaction that records the reclaim. Callers supply timestamps, so lease behavior is deterministic.
- **Attempt records.** `prepare_attempt`, `dispatch_attempt`, `confirm_attempt`, `fail_attempt`, and `mark_attempt_outcome_unknown` store the attempt lifecycle; `attempts_for_run` reads it back.
- **Immutable billing.** `billed_usage` is append-only: SQLite triggers reject UPDATE and DELETE, `insert_billed_usage` dedupes by `request_id` and returns `Ok(false)` for a duplicate, and totals are derived with `usage_totals_for_session` / `usage_totals_global`.
- **Recovery transactions.** `insert_recovery_transaction`, `cas_recovery_transition` (compare-and-swap on the expected state), `commit_with_recovery_transaction` (final domain update and `Committed` in one transaction), `expect_recovery_state`, and list queries for incomplete, committed, and by-state rows.

## `billing.rs` - append-only ledger service

`BillingService` wraps `SqliteStore` and turns provider usage into ledger rows plus derived aggregates.

- `ModelPricing` and `priced_cost` compute cost in millionths of a US dollar; missing pricing produces an explicit zero with `CostBasis::MissingPricingExplicitZero`, never a silent priced default.
- `BillingRequest` carries `request_id`, run/session/provider/model, token counts, raw provider usage JSON, source, and caller-supplied `occurred_at`.
- `record_request` returns `RecordOutcome`: a new insert bumps the session and global revisions in the same immediate SQLite transaction as the ledger insert; a duplicate `request_id` is ignored and bumps nothing.
- `session_totals` and `global_totals` derive aggregates from the ledger; `snapshot` and `check_restore_invariance` prove that a checkpoint restore leaves rows, totals, and revisions unchanged and that a later run appends normally.

## `recovery.rs` - DB-backed recovery transactions

`RecoveryEngine` binds a `SqliteStore` to a caller-supplied recovery root that holds txn-scoped `staging/<txn_id>/` and `backup/<txn_id>/` directories.

- `RecoveryManifest` holds `RecoveryFileEntry` rows with a validated workspace-relative path, `RecoveryFileKind`, SHA-256 before and after hashes, and staged/backup names. Absolute paths, drive or UNC prefixes, `.`/`..`, empty components, and NUL are rejected.
- A transaction row is committed in `Prepared` before any file mutation. Staging hashes the after-bytes, applies atomic temp-plus-rename writes in the target directory while saving backups, and every transition uses compare-and-swap on the recorded state.
- `recover_on_startup` converges by state: `Prepared`/`FilesStaged` roll back any applied file whose current hash matches the recorded after-hash, `FilesApplied` rolls back because the domain state was not committed, `Committed` completes cleanup. A file whose current hash matches neither recorded hash moves the transaction to `NeedsManual` with all files preserved. Running recovery twice yields identical file hashes and database rows.

## `process_service.rs` - policy-scoped process service and sandbox admission

- `SandboxAdmission` is fail-closed: `current_sandbox_admission` and `admission_from_capability_probe` report `Unsupported` with a reason on every platform until a backend passes its Phase 0 prototype and adversarial suite. Admission never downgrades to host execution.
- `ProcessService::run` takes a `ProcessRequest` (program, args, cwd, timeout, output byte cap) and an `EffectivePolicy`. A policy that requires a sandbox returns `ProcessError::Unavailable` without spawning; a policy that forbids host execution returns `ProcessError::Denied`; a relative cwd or empty program is rejected and cwd must sit under `fs_read_roots` when those are declared.
- Child processes receive only environment variables allowed by `EnvPolicy`, built by the pure `build_env`, plus literal request-scoped `ProcessRequest::extra_env` entries (which override allowlisted parent values of the same name and are never read from the parent). stdin is null, stdout and stderr are captured up to the configured combined cap with a `truncated` flag, timeouts and cancellation kill the child (best-effort tree kill: `taskkill /PID <pid> /T /F` on Windows, terminate then kill on Unix), and `ProcessOutcome` reports exit code, output, elapsed time, and the truncation/timeout/cancelled flags.
- **Wired:** `HostShellExecutor` in `freehand.rs` runs every `bash -lc` execution through `ProcessService` under the run's resolved `EffectivePolicy` (baseline host env allowlist from `crates/openagent-runtime/src/policy.rs` `baseline_host_env_allowlist()` plus explicit `FREEHAND_SESSION`). **Not wired:** hooks, git, MCP stdio, plugin helpers, and inspector shell commands.
- Documented limitations: `fs_write_roots` mounting and `NetworkPolicy` enforcement belong to an admitted sandbox backend, and the job-object tree kill arrives with the Windows backend.

## `lease.rs` and `attempt.rs` - concurrency and retry safety

- `WorkspaceLeaseManager` is a clock-free in-memory lease state machine (`LeaseState`: `Active`, `Released`, `Expired`, `Stale`, `Reclaimed`). Heartbeat expiry alone never steals a lease: stale marking and reclaim require dead-owner liveness evidence, and a poisoned lock is reported instead of panicking. Heartbeats on an expired lease are rejected.
- `AttemptRecord` in `attempt.rs` records `RetryClass` (`Safe`, `Idempotent`, `NonIdempotent`, `Unknown`), dispatches with `mark_dispatched` before bytes reach the target, records a post-dispatch failure as `OutcomeUnknown`, and allows a retry of an unknown outcome only when the class is `Safe`, or `Idempotent` with a stable idempotency key and a server that declares support (`ServerIdempotency`). A failure before dispatch stays `Failed` with a zero dispatch count.

## `harness.rs` - request compiler and context cache

- `compile_request` builds a `CompiledRequest` from an immutable `InstructionBundle`, a transcript v2 envelope, `ToolSchema` values, and `MessageOrigin` entries: trusted bundle system messages first, conversation messages next. A transcript that is not a valid v2 envelope is rejected with `HarnessError`; any `system` or `developer` role smuggled into the transcript is reported in the notices and stripped, never forwarded as a system message.
- Non-user content is labeled with the untrusted-origin marker (`UNTRUSTED_ORIGIN_PREFIX`/`UNTRUSTED_ORIGIN_SUFFIX`), `MessageOrigin` labels each message (`User` is the only trusted authority), and `starts_with_bundle_system_messages` verifies bundle-first ordering.
- `ContextCache` keys compiled requests by transcript revision plus bundle version and content hash, evicts oldest entries past `DEFAULT_CONTEXT_CACHE_CAPACITY`, and never reads disk.
- `guard_compacted_transcript` accepts a compacted transcript only if it still validates as conversation-only v2, so compaction cannot move trusted instructions into the transcript.

## `messages.rs` - canonical messages and continuation state

`crates/openagent-protocol/src/messages.rs` is the Phase 5 protocol layer: canonical messages (`CanonicalMessage`) with portable content blocks (text, image, tool call, tool result, reasoning) plus `OpaqueBlock { provider_id, api_kind, block_type, raw_json }` that preserves provider-specific payloads verbatim (Anthropic thinking signatures and redacted thinking, OpenAI reasoning items, unknown block types). `ProviderCompatibility` controls when opaque blocks may cross providers, `prepare_conversation_for_provider` omits incompatible blocks with typed `OmittedBlock` notices while leaving stored messages untouched, `validate_replay` refuses malformed provider state instead of stripping required fields, and `ContinuationState` round-trips response IDs, encrypted reasoning, cache control markers, and unknown top-level fields. No provider adapter in `freehand.rs` or `agent.rs` consumes these types yet.

## `terminal.rs` and `review.rs` - terminal emulation and change review

- `TerminalEmulator` wraps the `vt100` screen model with `TerminalSnapshot` cell rendering, a bounded raw byte log, UTF-8 and wide cells (including sequences split across reads), SGR 16/256/truecolor, alternate screen save and restore, bracketed paste mode, and in-house key encoding for arrows, function keys, modifiers, and bracketed paste. DECAWM-off and custom tab stops remain recorded as out of scope.
- `review.rs` is pure and IO-free: `FileChange` carries `path`, `FileChangeKind`, `base_hash`, `observed_hash`, `ChangeOrigin`, and `Hunk` values; snapshot attribution assigns `AgentTool`, `Subagent`, `External`, or `Git` origins; hunk apply checks context and hashes; revert refuses to overwrite a user or external edit and reports the conflict.

## `update.rs` - signed update verification

`update.rs` defines `SignedUpdateManifest`, the schema-versioned signed update manifest, verifies Ed25519 signatures through `ring` (including key rotation with overlapping signatures), verifies artifact SHA-256 hashes, refuses downgrades below the minimum version, and stages updates crash-safely with an update record so an interrupted update leaves the existing version usable.

## Verification

From the workspace root:

```powershell
cargo test -j 1 -p openagent-runtime --lib billing::
cargo test -j 1 -p openagent-runtime --lib recovery::
cargo test -j 1 -p openagent-runtime --lib process_service::
cargo test -j 1 -p openagent-runtime --lib harness::
cargo test -j 1 -p openagent-runtime --lib attempt::
cargo test -j 1 -p openagent-runtime --lib lease::
cargo test -j 1 -p openagent-runtime --lib db::
cargo test -j 1 -p openagent-runtime --lib review::
cargo test -j 1 -p openagent-runtime --lib terminal::
cargo test -j 1 -p openagent-runtime --lib update::
cargo test -j 1 -p openagent-protocol --lib messages::
cargo clippy -j 1 --workspace --all-targets -- -D warnings
sh scripts/guardrails.sh
```

## Related reading

- [`../refactor-plan.md`](../plans/refactor-plan.md) for the phase contracts and the current status table.
- [`../known-gaps.md`](../known-gaps.md) for the unwired surfaces.
- [`policy.md`](../development/policy.md) for `EffectivePolicy`, trust, and precedence.
- [`../runtime/persistence-and-security.md`](../runtime/persistence-and-security.md) for the JSON store and secret vault that the desktop shell still uses.
