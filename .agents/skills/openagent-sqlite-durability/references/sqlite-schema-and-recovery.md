# OpenAgent `bun:sqlite` Schema, Transactions, and Recovery

Derived from `apps/sidecar/src/sessions/store.ts` and `apps/sidecar/src/gateway/connections/store.ts`.

## 1. Safe Initialization & `user_version` Migration

```typescript
import { Database } from "bun:sqlite"

export const openDurableSqlite = (databasePath: string): Database => {
  const db = new Database(databasePath, { strict: true })
  try {
    db.exec(
      "PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA secure_delete = ON",
    )
    db.transaction(() => {
      const row = db.query<{ user_version: number }, []>("PRAGMA user_version").get()
      const version = row?.user_version ?? 0
      if (version === 1) {
        return
      }
      if (version !== 0) {
        throw new Error(`Unsupported database schema version: ${version}`)
      }
      db.exec(`
        CREATE TABLE items (
          id TEXT PRIMARY KEY,
          status TEXT NOT NULL,
          revision INTEGER NOT NULL DEFAULT 0,
          updated_at INTEGER NOT NULL
        );
        PRAGMA user_version = 1;
      `)
    }).immediate()
    return db
  } catch (error: unknown) {
    db.close()
    throw error
  }
}
```

## 2. Atomic Optimistic State Transition

```typescript
import type { Database } from "bun:sqlite"

export const advanceRevision = (
  db: Database,
  id: string,
  expectedRevision: number,
  nextStatus: string,
): boolean => {
  return db
    .transaction(() => {
      const result = db
        .query("UPDATE items SET status = ?, revision = revision + 1, updated_at = ? WHERE id = ? AND revision = ?")
        .run(nextStatus, Date.now(), id, expectedRevision)
      return result.changes === 1
    })
    .immediate()
}
```

## 3. Crash Recovery & Checksum Rules

- **Startup reconciliation:** Mark any non-terminal runs (`starting`, `queued`, `running_model`, `running_tools`, `cancelling`) as `interrupted` inside an `.immediate()` transaction at startup before serving HTTP routes.
- **Checkpoints:** Store `schema_version`, redact secrets with `redactText` before writing, and compute/verify a SHA-256 `checksum` over canonicalized fields on every read.
- **Cross-store order (SQLite ↔ Vault ↔ Bifrost):** Persist pending/connecting metadata in SQLite *before* calling Bifrost or the Rust vault; remove the tracking row only *after* remote credentials are cleanly revoked.
