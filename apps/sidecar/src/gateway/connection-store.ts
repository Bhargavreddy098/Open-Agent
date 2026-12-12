import { Database } from "bun:sqlite"
import type { ConnectionStore, ProviderConnectionRecord } from "./connection-contracts.ts"
import { parseRecord } from "./connection-schemas.ts"

interface ConnectionRow { id: string; provider_id: string; payload: string }

function decode(row: ConnectionRow) {
  const record = parseRecord(JSON.parse(row.payload))
  if (record.id !== row.id || record.providerId !== row.provider_id) throw new Error("Connection identity mismatch")
  return record
}

export class SqliteConnectionStore implements ConnectionStore {
  private readonly db: Database

  constructor(databasePath: string) {
    this.db = new Database(databasePath)
    this.db.exec(`CREATE TABLE IF NOT EXISTS provider_connections (
      id TEXT PRIMARY KEY, provider_id TEXT NOT NULL UNIQUE, payload TEXT NOT NULL
    )`)
  }

  get(id: string) {
    const row = this.db.query<ConnectionRow, [string]>("SELECT * FROM provider_connections WHERE id = ?").get(id)
    return row ? decode(row) : undefined
  }

  list() {
    return this.db.query<ConnectionRow, []>("SELECT * FROM provider_connections").all().map(decode)
  }

  insert(record: ProviderConnectionRecord) {
    this.db.query("INSERT INTO provider_connections (id, provider_id, payload) VALUES (?, ?, ?)")
      .run(record.id, record.providerId, JSON.stringify(parseRecord(record)))
  }

  update(record: ProviderConnectionRecord) {
    const result = this.db.query("UPDATE provider_connections SET payload = ? WHERE id = ? AND provider_id = ?")
      .run(JSON.stringify(parseRecord(record)), record.id, record.providerId)
    if (result.changes !== 1) throw new Error("Provider connection not found")
  }

  close() { this.db.close() }
}
