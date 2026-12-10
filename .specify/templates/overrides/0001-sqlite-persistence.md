# ADR-001: SQLite Backend for Session State Persistence

**Status**: Proposed
**Context**: Need durable state persistence for sessions, runs, checkpoints, and approvals
**Date**: 2026-12-10

## Decision

Use Bun's native SQLite driver (`bun:sqlite`) for the sidecar's durable state storage.

## Rationale

1. **Zero Dependencies**: Bun has built-in SQLite support, no npm install required
2. **ACID Compliance**: SQLite with WAL mode provides atomic transactions
3. **Type Safety**: Bun's SQLite has TypeScript bindings
4. **Cross-Platform**: Works on Windows, macOS, Linux where Tauri supports them
5. **File-Based**: Simple deployment, no external database required

## Alternatives Considered

### PostgreSQL
- **Pros**: Full-featured, robust, proven
- **Cons**: External dependency, heavier, requires separate process, connection management
- **Outcome**: Too heavy for local sidecar use case

### JSON Files (Incremental)
- **Pros**: Matches existing pattern in `SidecarDataStore`
- **Cons**: No atomic transactions, no queries, race conditions
- **Outcome**: Insufficient for ACID requirements

### better-sqlite3
- **Pros**: Mature, well-tested
- **Cons**: External npm package, C bindings, compilation issues on some platforms
- **Outcome**: Unnecessary dependency when Bun native SQLite is available

## Trade-offs

- **File Permissions**: SQLite file must be restricted to sidecar ownership
- **Migration Complexity**: Schema migrations needed (but simpler than JSON format changes)
- **Disk I/O**: WAL journaling adds some overhead but ensures integrity

## Consequences

- Sidecar owns single SQLite file (default: `OPENAGENT_DATA_DIR/state.db`)
- All state persistence follows SQLite schema with migrations
- No credentials ever stored in SQLite (separated to Rust vault)

## Related

- [FR-001: Durable Persistence Scope](../specs/006-durable-state-persistence/spec.md#1-functional-requirements)
- [Data Model](../specs/006-durable-state-persistence/data-model.md)