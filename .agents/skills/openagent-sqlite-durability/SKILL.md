---
name: openagent-sqlite-durability
description: Use when designing, migrating, or querying bun:sqlite schemas in apps/sidecar (LifecycleStore, SqliteConnectionStore). Covers strict mode, WAL/FK/secure_delete PRAGMAs, prepared statements, immediate transactions, user_version migrations, state machines, checkpoints, crash recovery, and cross-store consistency.
license: OpenAgent-Internal
---

# OpenAgent SQLite & Durability (`bun:sqlite`)

## Scope and Non-Scope

- **In scope:** `bun:sqlite` schema design, constraints, PRAGMAs, prepared statements, transactions, `PRAGMA user_version` migrations, durable state transitions (`runs`, `sessions`, `approvals`, `checkpoints`, `events`, `provider_connections`), idempotency, crash recovery (`reconcile()`), and consistency across SQLite, OS Keychain Vault, and Bifrost.
- **Out of scope:** External ORMs (prohibited without architectural approval), desktop non-secret preferences (`apps/desktop/native/src/platform/preferences.rs`), and secret persistence (never stored in SQLite).

## Core Engineering Concepts

1. **Strict connection & safety PRAGMAs (`lifecycle-store.ts`):** Open `new Database(path, { strict: true })` and immediately execute inside `try / catch` (closing the DB on initialization failure):
   - `PRAGMA foreign_keys = ON;`
   - `PRAGMA busy_timeout = 5000;`
   - `PRAGMA journal_mode = WAL;`
   - `PRAGMA synchronous = FULL;`
   - `PRAGMA secure_delete = ON;`
2. **File permissions & symlink/hardlink checks (`ensureLifecycleStorage` in `server.ts`):** Before opening `lifecycle.sqlite`, verify `lstatSync` confirms regular files with `nlink === 1` across `lifecycle.sqlite`, `-wal`, `-shm`, and `approval.key`, and enforce restrictive permissions (`chmod 0o600` on POSIX; `icacls /reset` on Windows).
3. **Prepared statements & `.immediate()` transactions:** Always use parameterized `.query<Row, Params>(sql)` or `.run(sql, params)` — never string interpolation of user values into SQL. Wrap multi-step read-modify-write state transitions in `this.db.transaction(() => { ... }).immediate()` so SQLite acquires a `RESERVED` write lock up front and avoids `SQLITE_BUSY` upgrade deadlocks.
4. **Durable lifecycle & crash recovery:**
   - Unfinished runs (`starting`, `queued`, `running_model`, `running_tools`, `cancelling`) after an unclean exit are reconciled at startup (`lifecycle.reconcile()`) to `interrupted` with `session-state-change` / `run-interrupted` events so no run remains permanently wedged.
   - Checkpoints carry `version`, `schema_version`, redacted payloads (`redactText`), and a SHA-256 `checksum` over `[id, runId, version, schemaVersion, payload]` verified on read.

## Mandatory Architectural Rules

- **Zero raw secrets in SQLite:** Redact drafts, messages, tool inputs/outputs, and parameters via `redactText` before persistence; credentials belong solely in the Rust OS Keychain (`dev.openagent.desktop`).
- **Schema migrations via `PRAGMA user_version`:** Check `user_version` inside an `.immediate()` transaction at startup; use additive expand/contract migrations (see `deprecation-and-migration`) and fail closed on unknown future `user_version` values.
- **Optimistic concurrency & atomic state transitions:** Enforce legal transition tables (`transitions[from].includes(to)`), revision increments (`WHERE id = ? AND revision = ?`), and `result.changes === 1` assertions.
- **Cross-store consistency (SQLite ↔ Vault ↔ Bifrost):** Record `connecting` / `pending` intent in SQLite *before* remote gateway/vault writes; never delete the SQLite tracking row until owned remote keys and vault entries are cleanly revoked.

See [references/sqlite-schema-and-recovery.md](references/sqlite-schema-and-recovery.md) for verified `bun:sqlite` PRAGMA, prepared query, `.immediate()` transaction, checkpoint digest, and migration patterns.

## Implementation Workflow

1. **Design constraints & indexes first:** Model `PRIMARY KEY`, `REFERENCES ... ON DELETE CASCADE`, `UNIQUE`, and targeted indexes (`approvals_pending_expiry`, `events_session_position`).
2. **Initialize safely:** Apply PRAGMAs + `user_version` check inside `try / catch` with `this.db.close()` on error.
3. **Write atomic transitions:** Use `.transaction(...).immediate()` for every state change + audit event append (`events` table).
4. **Verify durability & recovery:** Test startup `reconcile()`, interrupted transitions, checksum mismatch rejection, and `EXPLAIN QUERY PLAN` for hot queries.

## Security & Failure Recovery

- Reject rows whose decoded identity (`record.id !== row.id`) or checkpoint SHA-256 checksum fails verification.
- Never silently swallow SQLite errors; wrap startup `lifecycle.reconcile()` and `expireApprovals()` and handle failures explicitly.
- Keep `approval.key` (32 bytes) separate from SQLite data and validate length before computing HMAC approval fingerprints.

## Production Acceptance Checklist

- [ ] `foreign_keys = ON`, `busy_timeout = 5000`, `journal_mode = WAL`, `synchronous = FULL`, `secure_delete = ON` set on lifecycle DB.
- [ ] All SQL statements use parameterized bindings (`?` / `$param`); zero SQL string concatenation.
- [ ] All multi-statement mutations use `.transaction(...).immediate()` and validate `result.changes`.
- [ ] Startup recovery (`reconcile()`, `expireApprovals()`) and checksum verification tested in `bun test`.

## Authoritative References

- [references/sqlite-schema-and-recovery.md](references/sqlite-schema-and-recovery.md)
- Sidecar stores: `apps/sidecar/src/lifecycle-store.ts`, `apps/sidecar/src/gateway/connection-store.ts`, `apps/sidecar/src/server.ts`
- Bun SQLite docs: https://bun.sh/docs/api/sqlite
- SQLite WAL & PRAGMA docs: https://www.sqlite.org/wal.html , https://www.sqlite.org/pragma.html
