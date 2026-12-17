import { Database } from "bun:sqlite"
import type { ConnectionStore, ProviderConnectionRecord } from "./connection-contracts.ts"
import { parseRecord } from "./connection-schemas.ts"

interface ConnectionRow {
  id: string
  provider_id: string
  payload: string
}

const decodeRow = (row: ConnectionRow): ProviderConnectionRecord => {
  const record = parseRecord(JSON.parse(row.payload))
  if (record.id !== row.id || record.providerId !== row.provider_id) {
    throw new Error("Connection identity mismatch")
  }
  return record
}

export class SqliteConnectionStore implements ConnectionStore {
  private readonly db: Database

  constructor(databasePath: string) {
    this.db = new Database(databasePath)
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS provider_connections (
        id TEXT PRIMARY KEY,
        provider_id TEXT NOT NULL UNIQUE,
        payload TEXT NOT NULL
      )
    `)
  }

  get(id: string): ProviderConnectionRecord | undefined {
    const row = this.db
      .query<ConnectionRow, [string]>("SELECT * FROM provider_connections WHERE id = ?")
      .get(id)
    return row ? decodeRow(row) : undefined
  }

  list(): Array<ProviderConnectionRecord> {
    const rows = this.db
      .query<ConnectionRow, []>("SELECT * FROM provider_connections")
      .all()
    return rows.map(decodeRow)
  }

  insert(record: ProviderConnectionRecord): void {
    const serialized = JSON.stringify(parseRecord(record))
    this.db
      .query("INSERT INTO provider_connections (id, provider_id, payload) VALUES (?, ?, ?)")
      .run(record.id, record.providerId, serialized)
  }

  update(record: ProviderConnectionRecord): void {
    const serialized = JSON.stringify(parseRecord(record))
    const result = this.db
      .query("UPDATE provider_connections SET payload = ? WHERE id = ? AND provider_id = ?")
      .run(serialized, record.id, record.providerId)

    if (result.changes !== 1) {
      throw new Error("Provider connection not found")
    }
  }

  delete(id: string): void {
    const result = this.db.query("DELETE FROM provider_connections WHERE id = ?").run(id)
    if (result.changes !== 1) {
      throw new Error("Provider connection not found")
    }
  }

  close(): void {
    this.db.close()
  }
}
