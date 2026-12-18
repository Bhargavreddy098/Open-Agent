import { Database } from "bun:sqlite"
import { createHash, createHmac, timingSafeEqual } from "node:crypto"

type RunStatus = "starting" | "queued" | "running_model" | "running_tools" | "cancelling" |
  "completed" | "cancelled" | "error" | "timeout" | "max_turns" | "interrupted"

const transitions: Record<RunStatus, readonly RunStatus[]> = {
  starting: ["queued", "running_model", "cancelling", "error", "interrupted"],
  queued: ["cancelled", "timeout", "running_model", "cancelling", "error", "interrupted"],
  running_model: ["cancelled", "queued", "running_tools", "cancelling", "completed", "max_turns", "timeout", "error", "interrupted"],
  running_tools: ["cancelled", "queued", "running_model", "cancelling", "max_turns", "timeout", "error", "interrupted"],
  cancelling: ["cancelled", "timeout", "error", "interrupted"],
  completed: [], cancelled: [], error: [], timeout: [], max_turns: [], interrupted: [],
}

const unfinished = "('starting','queued','running_model','running_tools','cancelling')"
const digest = (value: string): string => createHash("sha256").update(value).digest("hex")
const schemaVersion = 1

const redactText = (text: string): string => text
  .replace(/\bBearer[ \t]+[A-Za-z0-9._~+/=-]+/gi, "Bearer [redacted]")
  .replace(/\b(?:sk-[a-z0-9_-]{8,}|gh[pousr]_[a-z0-9]{12,}|github_pat_[a-z0-9_]{12,})\b/gi, "[redacted]")
  .replace(/\b(api[ _-]?key|password|access[ _-]?token|refresh[ _-]?token|secret)\s*[:=]\s*("[^"]*"|'[^']*'|[^\s,;]+)/gi, "$1=[redacted]")
  .replace(/-----BEGIN [^-]*PRIVATE KEY-----[\s\S]*?-----END [^-]*PRIVATE KEY-----/g, "[redacted]")

type SessionStatus = "starting" | "active" | "paused" | "interrupted" | "completed" | "cancelled" | "error"
export type SessionStatusPublic = SessionStatus

export interface SessionListOptions {
  readonly query?: string
  readonly includeArchived?: boolean
  readonly trashed?: boolean
}

export interface SessionMetadataPatch {
  readonly title?: string | null
  readonly pinned?: boolean
  readonly archived?: boolean
}

export interface SessionForkOptions {
  readonly title?: string
  readonly messageCount?: number
}

export interface WorkspaceSnapshotRecord {
  readonly id: string
  readonly sessionId: string
  readonly runId: string
  readonly phase: string
  readonly digest: string
  readonly files: ReadonlyArray<WorkspaceSnapshotFile>
  readonly createdAt: number
}

export interface WorkspaceSnapshotFile {
  readonly path: string
  readonly sha256: string
  readonly size: number
}

const SESSION_TITLE_MAX_CHARS = 120
const AUTO_TITLE_MAX_CHARS = 80
const FREEHAND_SESSION_ID_PATTERN = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/

const clipTitle = (value: string, limit: number): string =>
  Array.from(value.replace(/\s+/g, " ").trim()).slice(0, limit).join("").trim()

const deriveSessionTitle = (messages: readonly Message[]): string | null => {
  const first = messages.find((message) => message.role === "user")
  if (!first) return null
  const title = clipTitle(redactText(first.content), AUTO_TITLE_MAX_CHARS)
  return title.length > 0 ? title : null
}

const buildSearchQuery = (query: string): string | null => {
  const terms = query
    .split(/\s+/)
    .map((term) => term.replace(/"/g, '""'))
    .filter((term) => term.length > 0)
    .slice(0, 10)
  if (terms.length === 0) return null
  return terms.map((term) => `"${term}"*`).join(" ")
}
const sessionTransitions: Record<SessionStatus, readonly SessionStatus[]> = {
  starting: ["active", "cancelled", "error"],
  active: ["paused", "interrupted", "completed", "cancelled", "error"],
  paused: ["active", "cancelled", "error"],
  interrupted: ["active", "cancelled", "error"],
  completed: [], cancelled: [], error: [],
}

interface RunResult {
  readonly turns: number
  readonly durationMs: number
  readonly usage?: { readonly inputTokens?: number; readonly outputTokens?: number; readonly totalTokens?: number }
}

interface Message {
  readonly role: string
  readonly content: string
}

interface CheckpointState {
  readonly turn: number
  readonly conversation: readonly Message[]
  readonly toolResults: readonly { readonly id: string; readonly name: string; readonly isError: boolean }[]
}

function decodeCheckpoint(value: unknown): CheckpointState | undefined {
  if (typeof value !== "object" || value === null ||
    !("turn" in value) || typeof value.turn !== "number" || !Number.isSafeInteger(value.turn) || value.turn < 0 ||
    !("conversation" in value) || !Array.isArray(value.conversation) ||
    !("toolResults" in value) || !Array.isArray(value.toolResults)) return undefined
  const conversation: Message[] = []
  for (const message of value.conversation) {
    if (typeof message !== "object" || message === null ||
      (message.role !== "user" && message.role !== "assistant") || typeof message.content !== "string") return undefined
    conversation.push({ role: message.role, content: redactText(message.content) })
  }
  const toolResults: CheckpointState["toolResults"][number][] = []
  for (const result of value.toolResults) {
    if (typeof result !== "object" || result === null || typeof result.id !== "string" ||
      typeof result.name !== "string" || typeof result.isError !== "boolean") return undefined
    toolResults.push({ id: result.id, name: result.name, isError: result.isError })
  }
  return { turn: value.turn, conversation, toolResults }
}

interface RunRow {
  readonly id: string
  readonly sessionId: string
  readonly status: RunStatus
  readonly revision: number
  readonly result: RunResult | null
  readonly parameters: unknown
  readonly startedAt: number | null
  readonly finishedAt: number | null
}

interface CheckpointRow {
  readonly id: string
  readonly runId: string
  readonly version: number
  readonly schemaVersion: number
  readonly payload: string
  readonly checksum: string
}

const checkpointDigest = (row: Omit<CheckpointRow, "checksum">): string =>
  digest(JSON.stringify([row.id, row.runId, row.version, row.schemaVersion, row.payload]))

export interface ApprovalBinding {
  readonly workspaceId: string
  readonly sessionId: string
  readonly runId: string
  readonly toolCallId: string
  readonly toolName: string
  readonly version?: number
}

export const DEFAULT_APPROVAL_VERSION = 1
export const SCOPED_RULE_TTL_MS = 60 * 60_000

type ApprovalStatus = "pending" | "approved" | "denied" | "expired" | "cancelled"
type ApprovalRisk = "low" | "medium" | "high"
export type ApprovalRuleScopeKind = "session" | "workspace"

export interface ApprovalRuleScope {
  readonly workspaceId: string
  readonly sessionId: string
  readonly toolName: string
  readonly version: number
  readonly arguments: unknown
}

interface ApprovalRow extends ApprovalBinding {
  readonly id: string
  readonly version: number
  readonly status: ApprovalStatus
  readonly riskLevel: ApprovalRisk
  readonly inputHash: string
  readonly sessionScopeHash: string
  readonly workspaceScopeHash: string
  readonly usedAt: number | null
  readonly sanitizedInput: string
  readonly requestedAt: number
  readonly expiresAt: number | null
  readonly decidedAt: number | null
  readonly decidedBy: string | null
}

function canonicalJson(value: unknown): string {
  if (value === null || typeof value === "string" || typeof value === "boolean" ||
    (typeof value === "number" && Number.isFinite(value))) return JSON.stringify(value)
  if (Array.isArray(value)) return `[${Array.from(value, canonicalJson).join(",")}]`
  if (typeof value === "object" && value !== null &&
    (Object.getPrototypeOf(value) === Object.prototype || Object.getPrototypeOf(value) === null)) {
    const entries = Object.entries(value).sort(([keyA], [keyB]) => {
      if (keyA < keyB) return -1
      if (keyA > keyB) return 1
      return 0
    })
    return `{${entries.map(([key, entry]) => `${JSON.stringify(key)}:${canonicalJson(entry)}`).join(",")}}`
  }
  throw new Error("Tool arguments must be JSON values")
}

function bindingVersion(binding: ApprovalBinding): number {
  return binding.version ?? DEFAULT_APPROVAL_VERSION
}

function approvalFingerprint(binding: ApprovalBinding, args: unknown, key: Uint8Array): string {
  return createHmac("sha256", key).update(canonicalJson([
    binding.workspaceId, binding.sessionId, binding.runId, binding.toolCallId, binding.toolName,
    bindingVersion(binding), args,
  ])).digest("hex")
}

function scopeFingerprint(scope: {
  readonly workspaceId: string
  readonly sessionId: string | null
  readonly toolName: string
  readonly version: number
  readonly args: unknown
}, key: Uint8Array): string {
  return createHmac("sha256", key).update(canonicalJson([
    scope.workspaceId, scope.sessionId, scope.toolName, scope.version, scope.args,
  ])).digest("hex")
}

export interface QueuedMessageRecord {
  readonly id: string
  readonly sessionId: string
  readonly runId: string | null
  readonly text: string
  readonly mode: "steer" | "queue"
  readonly state: "queued" | "delivered" | "withdrawn"
  readonly createdAt: number
  readonly updatedAt: number
}

export interface WorkspaceRecord {
  readonly id: string
  readonly path: string
  readonly name: string
  readonly trusted: boolean
  readonly pinned: boolean
  readonly createdAt: number
  readonly lastOpenedAt: number
}

export interface ActivityRecord {
  readonly id: string
  readonly kind: string
  readonly sessionId: string | null
  readonly runId: string | null
  readonly summary: string
  readonly createdAt: number
  readonly readAt: number | null
}

export interface ChangeCommentRecord {
  readonly id: string
  readonly workspaceId: string
  readonly path: string
  readonly line: number
  readonly body: string
  readonly createdAt: number
  readonly resolvedAt: number | null
}

export interface ProjectScriptRecord {
  readonly name: string
  readonly command: string
  readonly setup: boolean
}

export interface WorkspaceGroupRecord {
  readonly id: string
  readonly name: string
  readonly createdAt: number
  readonly workspaceIds: ReadonlyArray<string>
}

export interface SessionRow {
  readonly id: string
  readonly draft: string
  readonly workspaceId: string
  readonly state: SessionStatus
  readonly providerId: string | null
  readonly modelId: string | null
  readonly title: string | null
  readonly pinned: boolean
  readonly archivedAt: number | null
  readonly trashedAt: number | null
  readonly freehandSessionId: string | null
  readonly createdAt: number
  readonly updatedAt: number
}

export interface McpServerRow {
  readonly id: string
  readonly name: string
  readonly transport: "stdio" | "http"
  readonly command: string | null
  readonly args: ReadonlyArray<string>
  readonly url: string | null
  readonly secretRef: string | null
  readonly allowedTools: ReadonlyArray<string>
  readonly enabled: boolean
  readonly createdAt: number
  readonly updatedAt: number
}

const normalizeMcpRow = (row: McpServerRow): McpServerRow => ({
  ...row,
  args: JSON.parse(typeof row.args === "string" ? row.args : "[]") as ReadonlyArray<string>,
  allowedTools: JSON.parse(typeof row.allowedTools === "string" ? row.allowedTools : "[]") as ReadonlyArray<string>,
  enabled: Boolean(row.enabled),
})

export class LifecycleStore {
  private readonly db: Database

  constructor(path: string) {
    this.db = new Database(path, { strict: true })
    try {
      this.db.exec("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA secure_delete = ON")
      this.db.transaction(() => {
        const migration = this.db.query<{ user_version: number }, []>("PRAGMA user_version").get()
        const version = migration?.user_version ?? 0
        if (version !== 0 && version !== 1 && version !== 2 && version !== 3 && version !== 4 && version !== 5 && version !== 6 && version !== 7 && version !== 8 && version !== 9) {
          throw new Error("Unsupported lifecycle database version")
        }
        if (version === 0) this.db.exec(`
          CREATE TABLE sessions (
            id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL, state TEXT NOT NULL DEFAULT 'starting', draft TEXT NOT NULL DEFAULT '',
            provider_id TEXT, model_id TEXT
          );
          CREATE TABLE runs (
            id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            status TEXT NOT NULL, parameters TEXT NOT NULL, revision INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL, started_at INTEGER, finished_at INTEGER, result TEXT
          );
          CREATE TABLE messages (
            position INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
            role TEXT NOT NULL, content TEXT NOT NULL, timestamp INTEGER NOT NULL
          );
          CREATE TABLE tool_executions (
            run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
            tool_call_id TEXT NOT NULL, tool_name TEXT NOT NULL, is_error INTEGER NOT NULL,
            timestamp INTEGER NOT NULL, sanitized_input TEXT NOT NULL DEFAULT '{}',
            sanitized_output TEXT NOT NULL DEFAULT '{}', PRIMARY KEY(run_id, tool_call_id)
          );
          CREATE TABLE checkpoints (
            id TEXT PRIMARY KEY, run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
            version INTEGER NOT NULL, schema_version INTEGER NOT NULL, payload TEXT NOT NULL,
            checksum TEXT NOT NULL, created_at INTEGER NOT NULL, UNIQUE(run_id, version)
          );
          CREATE TABLE approvals (
            id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL,
            session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
            tool_call_id TEXT NOT NULL, tool_name TEXT NOT NULL, input_hash TEXT NOT NULL,
            sanitized_input TEXT NOT NULL DEFAULT '{}',
            risk_level TEXT NOT NULL, status TEXT NOT NULL, requested_at INTEGER NOT NULL,
            expires_at INTEGER, decided_at INTEGER, decided_by TEXT
          );
          CREATE INDEX approvals_pending_expiry ON approvals(status,expires_at);
          CREATE TABLE events (
            position INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
            session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            run_id TEXT REFERENCES runs(id) ON DELETE CASCADE,
            type TEXT NOT NULL, timestamp INTEGER NOT NULL, payload TEXT NOT NULL
          );
          CREATE INDEX events_session_position ON events(session_id, position);
          PRAGMA user_version = 1;
        `)
        if (version < 2) this.db.exec(`
          ALTER TABLE approvals ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
          ALTER TABLE approvals ADD COLUMN used_at INTEGER;
          ALTER TABLE approvals ADD COLUMN session_scope_hash TEXT NOT NULL DEFAULT '';
          ALTER TABLE approvals ADD COLUMN workspace_scope_hash TEXT NOT NULL DEFAULT '';
          CREATE TABLE approval_rules (
            id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, session_id TEXT,
            tool_name TEXT NOT NULL, version INTEGER NOT NULL, rule_hash TEXT NOT NULL,
            created_at INTEGER NOT NULL, decided_by TEXT NOT NULL, expires_at INTEGER NOT NULL
          );
          CREATE INDEX approval_rules_lookup ON approval_rules(workspace_id, tool_name, expires_at);
          PRAGMA user_version = 2;
        `)
        if (version < 3) this.db.exec(`
          ALTER TABLE sessions ADD COLUMN title TEXT;
          ALTER TABLE sessions ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE sessions ADD COLUMN archived_at INTEGER;
          ALTER TABLE sessions ADD COLUMN trashed_at INTEGER;
          ALTER TABLE sessions ADD COLUMN freehand_session_id TEXT;
          CREATE UNIQUE INDEX sessions_freehand_id ON sessions(freehand_session_id)
            WHERE freehand_session_id IS NOT NULL;
          CREATE INDEX sessions_activity ON sessions(pinned, updated_at);
          CREATE VIRTUAL TABLE session_search USING fts5(session_id UNINDEXED, title, body);
          CREATE TABLE workspace_snapshots (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            run_id TEXT NOT NULL,
            phase TEXT NOT NULL,
            digest TEXT NOT NULL,
            files TEXT NOT NULL,
            created_at INTEGER NOT NULL
          );
          CREATE INDEX workspace_snapshots_session ON workspace_snapshots(session_id, created_at);
          PRAGMA user_version = 3;
        `)
        if (version < 4) this.db.exec(`
          CREATE TABLE queued_messages (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            run_id TEXT,
            text TEXT NOT NULL,
            mode TEXT NOT NULL CHECK(mode IN ('steer','queue')),
            state TEXT NOT NULL DEFAULT 'queued' CHECK(state IN ('queued','delivered','withdrawn')),
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
          );
          CREATE INDEX queued_messages_session ON queued_messages(session_id, state, created_at);
          CREATE TABLE skill_trust (
            path TEXT PRIMARY KEY,
            digest TEXT NOT NULL,
            trusted_at INTEGER NOT NULL
          );
          PRAGMA user_version = 4;
        `)
        if (version < 5) this.db.exec(`
          CREATE TABLE workspaces (
            id TEXT PRIMARY KEY,
            path TEXT NOT NULL UNIQUE,
            name TEXT NOT NULL,
            trusted INTEGER NOT NULL DEFAULT 0,
            pinned INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            last_opened_at INTEGER NOT NULL
          );
          CREATE INDEX workspaces_recent ON workspaces(pinned DESC, last_opened_at DESC);
          CREATE TABLE workspace_groups (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE COLLATE NOCASE,
            created_at INTEGER NOT NULL
          );
          CREATE TABLE workspace_group_members (
            group_id TEXT NOT NULL REFERENCES workspace_groups(id) ON DELETE CASCADE,
            workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            PRIMARY KEY(group_id, workspace_id)
          );
          PRAGMA user_version = 5;
        `)
        if (version < 6) this.db.exec(`
          CREATE TABLE project_scripts (
            workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            position INTEGER NOT NULL,
            name TEXT NOT NULL,
            command TEXT NOT NULL,
            setup INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(workspace_id, position)
          );
          PRAGMA user_version = 6;
        `)
        if (version < 7) this.db.exec(`
          CREATE TABLE change_comments (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            path TEXT NOT NULL,
            line INTEGER NOT NULL CHECK(line >= 1),
            body TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            resolved_at INTEGER
          );
          CREATE INDEX change_comments_workspace ON change_comments(workspace_id, path, line, created_at);
          PRAGMA user_version = 7;
        `)
        if (version < 8) this.db.exec(`
          CREATE TABLE activity_feed (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            session_id TEXT,
            run_id TEXT,
            summary TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            read_at INTEGER
          );
          CREATE INDEX activity_feed_recent ON activity_feed(created_at DESC);
          CREATE INDEX activity_feed_unread ON activity_feed(read_at) WHERE read_at IS NULL;
          PRAGMA user_version = 8;
        `)
        if (version < 9) this.db.exec(`
          CREATE TABLE mcp_servers (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            transport TEXT NOT NULL CHECK(transport IN ('stdio','http')),
            command TEXT,
            args TEXT NOT NULL DEFAULT '[]',
            url TEXT,
            secret_ref TEXT,
            allowed_tools TEXT NOT NULL DEFAULT '[]',
            enabled INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
          );
          PRAGMA user_version = 9;
        `)
      }).immediate()
    } catch (error) {
      this.db.close()
      throw error
    }
  }

  close(): void {
    this.db.close()
  }

  private append(sessionId: string, runId: string | null, type: string, payload: object): void {
    this.db.run("INSERT INTO events (id,session_id,run_id,type,timestamp,payload) VALUES (?,?,?,?,?,?)",
      [crypto.randomUUID(), sessionId, runId, type, Date.now(), JSON.stringify(payload)])
  }

  private refreshSessionSearch(sessionId: string): void {
    this.db.run(
      "DELETE FROM session_search WHERE rowid IN (SELECT rowid FROM session_search WHERE session_id=?)",
      [sessionId],
    )
    const row = this.db.query<{ title: string | null }, [string]>(
      "SELECT title FROM sessions WHERE id=?",
    ).get(sessionId)
    if (!row) return
    const body = this.db.query<{ content: string }, [string]>(
      "SELECT content FROM messages WHERE session_id=? ORDER BY position",
    ).all(sessionId).map((message) => message.content).join("\n")
    this.db.run("INSERT INTO session_search(session_id,title,body) VALUES (?,?,?)", [
      sessionId, row.title ?? "", body,
    ])
  }

  createSession(workspaceId: string): { readonly id: string; readonly workspaceId: string } {
    return this.db.transaction(() => {
      const id = crypto.randomUUID()
      const now = Date.now()
      this.db.run("INSERT INTO sessions(id,workspace_id,created_at,updated_at) VALUES (?,?,?,?)", [id, workspaceId, now, now])
      this.append(id, null, "session-start", { metadata: { workspaceId }, state: "starting" })
      this.refreshSessionSearch(id)
      return { id, workspaceId }
    }).immediate()
  }

  session(id: string): SessionRow | null {
    const row = this.db.query<{
      id: string; draft: string; workspaceId: string; state: SessionStatus; providerId: string | null;
      modelId: string | null; title: string | null; pinned: number; archivedAt: number | null;
      trashedAt: number | null; freehandSessionId: string | null; createdAt: number; updatedAt: number;
    }, [string]>(`SELECT id,draft,state,workspace_id AS workspaceId,provider_id AS providerId,
      model_id AS modelId,title,pinned,archived_at AS archivedAt,trashed_at AS trashedAt,
      freehand_session_id AS freehandSessionId,created_at AS createdAt,updated_at AS updatedAt
      FROM sessions WHERE id=?`).get(id)
    return row ? { ...row, pinned: row.pinned !== 0 } : null
  }

  transitionSession(id: string, state: SessionStatus): boolean {
    return this.db.transaction(() => {
      const session = this.session(id)
      if (!session || !sessionTransitions[session.state].includes(state)) return false
      const active = this.db.query(`SELECT 1 FROM runs WHERE session_id=? AND status IN ${unfinished} LIMIT 1`).get(id)
      if (active && state !== "active") return false
      this.db.run("UPDATE sessions SET state=?,updated_at=? WHERE id=?", [state, Date.now(), id])
      this.append(id, null, "session-state-change", { from: session.state, to: state })
      return true
    }).immediate()
  }

  deleteSession(id: string): boolean {
    return this.db.transaction(() => {
      const deleted = this.db.run(
        `DELETE FROM sessions WHERE id=? AND NOT EXISTS (
          SELECT 1 FROM runs WHERE session_id=? AND status IN ${unfinished}
        )`, [id, id],
      ).changes === 1
      if (deleted) {
        this.db.run(
          "DELETE FROM session_search WHERE rowid IN (SELECT rowid FROM session_search WHERE session_id=?)",
          [id],
        )
      }
      return deleted
    }).immediate()
  }

  private hasUnfinishedRun(sessionId: string): boolean {
    return this.db.query(
      `SELECT 1 FROM runs WHERE session_id=? AND status IN ${unfinished} LIMIT 1`,
    ).get(sessionId) !== null
  }

  updateSessionMetadata(sessionId: string, patch: SessionMetadataPatch): SessionRow {
    if (patch.title === undefined && patch.pinned === undefined && patch.archived === undefined) {
      throw new Error("Session metadata update is empty")
    }
    let title: string | null | undefined
    if (patch.title !== undefined) {
      if (patch.title === null) {
        title = null
      } else {
        const trimmed = clipTitle(patch.title, SESSION_TITLE_MAX_CHARS)
        if (trimmed.length === 0 || Array.from(trimmed).length > SESSION_TITLE_MAX_CHARS ||
          patch.title.trim().length > SESSION_TITLE_MAX_CHARS) {
          throw new Error(`Session title must be 1 to ${SESSION_TITLE_MAX_CHARS} characters`)
        }
        title = trimmed
      }
    }
    return this.db.transaction(() => {
      const current = this.sessionRow(sessionId)
      if (!current) throw new Error("Session not found")
      const nextTitle = title === undefined ? current.title : title
      const nextPinned = patch.pinned ?? current.pinned
      let nextArchived = current.archivedAt
      if (patch.archived === true) nextArchived = current.archivedAt ?? Date.now()
      if (patch.archived === false) nextArchived = null
      this.db.run(
        "UPDATE sessions SET title=?,pinned=?,archived_at=?,updated_at=? WHERE id=?",
        [nextTitle, Number(nextPinned), nextArchived, Date.now(), sessionId],
      )
      if (title !== undefined) this.refreshSessionSearch(sessionId)
      this.append(sessionId, null, "session-update", {
        changes: {
          ...(patch.title !== undefined ? { title: nextTitle } : {}),
          ...(patch.pinned !== undefined ? { pinned: nextPinned } : {}),
          ...(patch.archived !== undefined ? { archived: nextArchived !== null } : {}),
        },
      })
      const updated = this.sessionRow(sessionId)
      if (!updated) throw new Error("Session not found")
      return updated
    }).immediate()
  }

  private sessionRow(id: string): SessionRow | null {
    return this.session(id)
  }

  trashSession(id: string): "ok" | "missing" | "busy" {
    return this.db.transaction(() => {
      const current = this.sessionRow(id)
      if (!current) return "missing" as const
      if (this.hasUnfinishedRun(id)) return "busy" as const
      if (current.trashedAt !== null) return "ok" as const
      const now = Date.now()
      this.db.run("UPDATE sessions SET trashed_at=?,pinned=0,updated_at=? WHERE id=?", [now, now, id])
      this.append(id, null, "session-trashed", { trashedAt: now })
      this.recordActivity("session-trashed", "Session moved to trash", id, null)
      this.withdrawAllQueuedMessages(id)
      return "ok" as const
    }).immediate()
  }

  restoreSession(id: string): "ok" | "missing" | "not-trashed" {
    return this.db.transaction(() => {
      const current = this.sessionRow(id)
      if (!current) return "missing" as const
      if (current.trashedAt === null) return "not-trashed" as const
      const now = Date.now()
      this.db.run("UPDATE sessions SET trashed_at=NULL,updated_at=? WHERE id=?", [now, id])
      this.append(id, null, "session-restored", { restoredAt: now })
      return "ok" as const
    }).immediate()
  }

  forkSession(sourceId: string, options: SessionForkOptions = {}): SessionRow {
    if (options.messageCount !== undefined &&
      (!Number.isSafeInteger(options.messageCount) || options.messageCount < 0)) {
      throw new Error("Session fork messageCount must be a non-negative integer")
    }
    return this.db.transaction(() => {
      const source = this.sessionRow(sourceId)
      if (!source) throw new Error("Session not found")
      if (source.trashedAt !== null) throw new Error("Session is trashed")
      if (this.hasUnfinishedRun(sourceId)) throw new Error("Session has unfinished runs")
      const id = crypto.randomUUID()
      const now = Date.now()
      let title: string | null
      if (options.title !== undefined) {
        const trimmed = clipTitle(options.title, SESSION_TITLE_MAX_CHARS)
        if (trimmed.length === 0 || options.title.trim().length > SESSION_TITLE_MAX_CHARS) {
          throw new Error(`Session title must be 1 to ${SESSION_TITLE_MAX_CHARS} characters`)
        }
        title = trimmed
      } else if (source.title !== null && source.title.length > 0) {
        title = source.title.endsWith("(branch)")
          ? source.title
          : clipTitle(`${source.title} (branch)`, SESSION_TITLE_MAX_CHARS)
      } else {
        title = null
      }
      this.db.run(`INSERT INTO sessions(id,workspace_id,created_at,updated_at,state,draft,provider_id,model_id,title)
        VALUES (?,?,?,?,'starting','',?,?,?)`, [
        id, source.workspaceId, now, now, source.providerId, source.modelId, title,
      ])
      const sourceRuns = this.db.query<{
        id: string; status: RunStatus; parameters: string; created_at: number; started_at: number | null;
        finished_at: number | null; result: string | null;
      }, [string]>(`SELECT id,status,parameters,created_at,started_at,finished_at,result FROM runs
        WHERE session_id=? ORDER BY created_at,id`).all(sourceId)
      const runMap = new Map<string, string>()
      for (const run of sourceRuns) {
        const newRunId = crypto.randomUUID()
        runMap.set(run.id, newRunId)
        this.db.run(`INSERT INTO runs(id,session_id,status,parameters,revision,created_at,started_at,finished_at,result)
          VALUES (?,?,?,?,0,?,?,?,?)`, [
          newRunId, id, run.status, run.parameters, run.created_at, run.started_at, run.finished_at, run.result,
        ])
      }
      const sourceMessages = this.db.query<{
        role: string; content: string; timestamp: number; runId: string;
      }, [string]>(`SELECT role,content,run_id AS runId,timestamp FROM messages
        WHERE session_id=? ORDER BY position`).all(sourceId)
      const copied = options.messageCount === undefined
        ? sourceMessages
        : sourceMessages.slice(0, options.messageCount)
      for (const message of copied) {
        const runId = runMap.get(message.runId)
        if (runId === undefined) continue
        this.db.run("INSERT INTO messages(session_id,run_id,role,content,timestamp) VALUES (?,?,?,?,?)", [
          id, runId, message.role, message.content, message.timestamp,
        ])
      }
      this.append(id, null, "session-forked", { sourceSessionId: sourceId, messages: copied.length })
      this.refreshSessionSearch(id)
      const forked = this.sessionRow(id)
      if (!forked) throw new Error("Session not found")
      return forked
    }).immediate()
  }

  bindFreehandSession(sessionId: string, freehandSessionId: string): SessionRow {
    if (!FREEHAND_SESSION_ID_PATTERN.test(freehandSessionId)) {
      throw new Error("Invalid Freehand session id")
    }
    return this.db.transaction(() => {
      const current = this.sessionRow(sessionId)
      if (!current) throw new Error("Session not found")
      if (current.freehandSessionId === freehandSessionId) return current
      if (current.freehandSessionId !== null) {
        throw new Error("Session is already bound to a Freehand session")
      }
      if (this.sessionByFreehandId(freehandSessionId) !== null) {
        throw new Error("Freehand session is already bound")
      }
      this.db.run("UPDATE sessions SET freehand_session_id=?,updated_at=? WHERE id=?",
        [freehandSessionId, Date.now(), sessionId])
      this.append(sessionId, null, "session-update", { changes: { freehandSessionBound: true } })
      const updated = this.sessionRow(sessionId)
      if (!updated) throw new Error("Session not found")
      return updated
    }).immediate()
  }

  sessionByFreehandId(freehandSessionId: string): SessionRow | null {
    const row = this.db.query<{ id: string }, [string]>(
      "SELECT id FROM sessions WHERE freehand_session_id=?",
    ).get(freehandSessionId)
    return row ? this.session(row.id) : null
  }

  saveDraft(sessionId: string, draft: string): void {
    this.db.transaction(() => {
      if (!this.db.run("UPDATE sessions SET draft=?,updated_at=? WHERE id=?", [redactText(draft), Date.now(), sessionId]).changes) {
        throw new Error("Session not found")
      }
      this.append(sessionId, null, "session-update", { changes: { draftUpdated: true } })
    }).immediate()
  }

  messages(sessionId: string) {
    return this.db.query<Message & { timestamp: number }, [string]>(
      "SELECT role,content,timestamp FROM messages WHERE session_id=? ORDER BY position",
    ).all(sessionId)
  }

  createRun(sessionId: string, id: string, parameters: { readonly model?: string; readonly provider?: string; readonly maxTurns?: number;
      readonly maxDurationMs?: number; readonly tools?: readonly string[] },
    messages: readonly Message[]): void {
    this.db.transaction(() => {
      const now = Date.now()
      const selection = { model: parameters.model, provider: parameters.provider, maxTurns: parameters.maxTurns,
        maxDurationMs: parameters.maxDurationMs, tools: parameters.tools }
      this.db.run("INSERT INTO runs(id,session_id,status,parameters,created_at) VALUES (?,?,'starting',?,?)",
        [id, sessionId, JSON.stringify(selection), now])
      for (const message of messages) {
        this.db.run("INSERT INTO messages(session_id,run_id,role,content,timestamp) VALUES (?,?,?,?,?)",
          [sessionId, id, message.role, redactText(message.content), now])
      }
      const current = this.sessionRow(sessionId)
      const autoTitle = current?.title === null ? deriveSessionTitle(messages) : null
      this.db.run(`UPDATE sessions SET updated_at=?,provider_id=coalesce(?,provider_id),model_id=coalesce(?,model_id),
        title=coalesce(?,title) WHERE id=?`, [
        now, selection.provider ?? null, selection.model ?? null, autoTitle, sessionId,
      ])
      this.refreshSessionSearch(sessionId)
      this.append(sessionId, id, "run-record-created", { parameters: selection })
    }).immediate()
  }

  recordMessage(runId: string, message: Message): void {
    const changed = this.db.run(`INSERT INTO messages(session_id,run_id,role,content,timestamp)
      SELECT session_id,id,?,?,? FROM runs WHERE id=? AND status='running_model'`,
      [message.role, redactText(message.content), Date.now(), runId]).changes
    if (changed === 1) {
      const row = this.db.query<{ sessionId: string }, [string]>(
        "SELECT session_id AS sessionId FROM runs WHERE id=?",
      ).get(runId)
      if (row) this.refreshSessionSearch(row.sessionId)
    }
  }

  recordTool(runId: string, toolCallId: string, toolName: string, isError: boolean): void {
    this.db.run(`INSERT INTO tool_executions(run_id,tool_call_id,tool_name,is_error,timestamp) VALUES (?,?,?,?,?)
      ON CONFLICT(run_id,tool_call_id) DO NOTHING`, [runId, toolCallId, toolName, Number(isError), Date.now()])
  }

  toolResults(runId: string) {
    return this.db.query<{ id: string; name: string; is_error: number }, [string]>(
      "SELECT tool_call_id AS id,tool_name AS name,is_error FROM tool_executions WHERE run_id=? ORDER BY timestamp,rowid",
    ).all(runId).map(({ id, name, is_error }) => ({ id, name, isError: is_error !== 0 }))
  }

  run(id: string): RunRow | null {
    const row = this.db.query<Omit<RunRow, "result" | "parameters"> & { result: string | null; parameters: string }, [string]>(
      `SELECT id,session_id AS sessionId,status,revision,result,parameters,started_at AS startedAt,
       finished_at AS finishedAt FROM runs WHERE id=?`,
    ).get(id)
    return row && { ...row, result: row.result === null ? null : JSON.parse(row.result) as RunResult,
      parameters: JSON.parse(row.parameters) as unknown }
  }

  transition(id: string, status: RunStatus, reason?: string, result?: RunResult): boolean {
    return this.db.transaction(() => {
      const current = this.run(id)
      if (!current || !transitions[current.status].includes(status)) return false
      const now = Date.now()
      this.db.run("UPDATE runs SET status=?,started_at=coalesce(started_at,?),finished_at=?,result=? WHERE id=?",
        [status, status === "running_model" ? now : null, transitions[status].length === 0 ? now : null,
          result ? JSON.stringify(result) : null, id])
      this.append(current.sessionId, id, status === "interrupted" ? "run-interrupted" : "run-record-updated",
        { from: current.status, status, reason, result })
      if (transitions[status].length === 0) {
        this.recordActivity(`run-${status}`, `Run ${status}`, current.sessionId, id)
      }
      if (status === "cancelled" || status === "interrupted") {
        this.withdrawAllQueuedMessages(current.sessionId)
      }
      return true
    }).immediate()
  }

  reconcile(): number {
    return this.db.transaction(() => {
      const rows = this.db.query<{ id: string }, []>(`SELECT id FROM runs WHERE status IN ${unfinished}`).all()
      for (const row of rows) this.transition(row.id, "interrupted", "sidecar_restart")
      return rows.length
    }).immediate()
  }

  saveCheckpoint(runId: string, candidate: unknown) {
    const state = decodeCheckpoint(candidate)
    if (!state) {
      this.db.transaction(() => {
        const run = this.run(runId)
        if (run) this.append(run.sessionId, runId, "checkpoint-error", {
          error: { code: "CHECKPOINT_INVALID", message: "Invalid checkpoint payload", isRetryable: false },
        })
      }).immediate()
      throw new Error("Invalid checkpoint payload")
    }
    return this.db.transaction(() => {
      const run = this.run(runId)
      if (!run) throw new Error("Run not found")
      return this.insertCheckpoint(run, state)
    }).immediate()
  }

  private insertCheckpoint(run: RunRow, state: CheckpointState) {
    const id = crypto.randomUUID()
    const version = run.revision + 1
    const payload = JSON.stringify(state)
    const checksum = checkpointDigest({ id, runId: run.id, version, schemaVersion, payload })
    this.db.run("UPDATE runs SET revision=? WHERE id=?", [version, run.id])
    this.db.run("INSERT INTO checkpoints VALUES (?,?,?,?,?,?,?)", [
      id, run.id, version, schemaVersion, payload, checksum, Date.now(),
    ])
    this.db.run(`DELETE FROM checkpoints WHERE run_id=? AND version NOT IN (
      SELECT version FROM checkpoints WHERE run_id=? ORDER BY version DESC LIMIT 50
    )`, [run.id, run.id])
    this.append(run.sessionId, run.id, "checkpoint-created", { checkpointId: id, version })
    return { id, runId: run.id, version, schemaVersion, state }
  }

  checkpoint(id: string) {
    const row = this.db.query<CheckpointRow, [string]>(
      "SELECT id,run_id AS runId,version,schema_version AS schemaVersion,payload,checksum FROM checkpoints WHERE id=?",
    ).get(id)
    if (!row) return null
    const run = this.run(row.runId)
    if (!run || row.version <= 0 || row.version > run.revision || row.schemaVersion !== schemaVersion ||
      checkpointDigest(row) !== row.checksum) return null
    try {
      const state = decodeCheckpoint(JSON.parse(row.payload))
      return state ? { id, runId: row.runId, version: row.version, schemaVersion: row.schemaVersion, state } : null
    } catch {
      return null
    }
  }

  checkpoints(sessionId: string) {
    return this.db.query(`SELECT c.id,c.run_id AS runId,c.version,c.schema_version AS schemaVersion
      FROM checkpoints c JOIN runs r ON r.id=c.run_id WHERE r.session_id=? ORDER BY c.run_id,c.version DESC`).all(sessionId)
  }

  deleteCheckpoint(id: string): boolean {
    return this.db.transaction(() => {
      const owner = this.db.query<{ runId: string; sessionId: string }, [string]>(`
        SELECT c.run_id AS runId,r.session_id AS sessionId FROM checkpoints c JOIN runs r ON r.id=c.run_id WHERE c.id=?
      `).get(id)
      if (!owner) return false
      this.db.run("DELETE FROM checkpoints WHERE id=?", [id])
      this.append(owner.sessionId, owner.runId, "checkpoint-deleted", { checkpointId: id })
      return true
    }).immediate()
  }

  recover(runId: string, checkpointId?: string) {
    return this.db.transaction(() => {
      const run = this.run(runId)
      if (run?.status !== "interrupted") throw new Error("Run is not interrupted")
      const attemptId = crypto.randomUUID()
      this.append(run.sessionId, runId, "run-recovery-attempt", { attemptId, checkpointId })
      const row = this.db.query<CheckpointRow, [string, string | null, string | null]>(
        `SELECT id,run_id AS runId,version,schema_version AS schemaVersion,payload,checksum
         FROM checkpoints WHERE run_id=? AND (? IS NULL OR id=?) ORDER BY version DESC LIMIT 1`,
      ).get(runId, checkpointId ?? null, checkpointId ?? null)
      let reason = "CHECKPOINT_NOT_FOUND"
      if (row) {
        reason = row.schemaVersion === schemaVersion ? "CHECKPOINT_INVALID" : "CHECKPOINT_INCOMPATIBLE"
        if (row.schemaVersion === schemaVersion && row.version > 0 && row.version <= run.revision &&
          checkpointDigest(row) === row.checksum) {
          let state: CheckpointState | undefined
          try {
            state = decodeCheckpoint(JSON.parse(row.payload))
          } catch {
            state = undefined
          }
          if (state) {
            this.append(run.sessionId, runId, "run-recovered", { attemptId, checkpointId: row.id })
            const checkpoint = { id: row.id, runId, version: row.version, schemaVersion: row.schemaVersion, state }
            return { recovered: true as const, attemptId, checkpoint }
          }
        }
      }
      this.append(run.sessionId, runId, "run-recovery-failed", { attemptId, reason })
      return { recovered: false as const, attemptId, reason }
    }).immediate()
  }

  requestApproval(binding: ApprovalBinding, args: unknown, key: Uint8Array, riskLevel: ApprovalRisk, expiresAt?: number) {
    const version = bindingVersion(binding)
    const inputHash = approvalFingerprint({ ...binding, version }, args, key)
    const sessionScopeHash = scopeFingerprint({
      workspaceId: binding.workspaceId, sessionId: binding.sessionId,
      toolName: binding.toolName, version, args,
    }, key)
    const workspaceScopeHash = scopeFingerprint({
      workspaceId: binding.workspaceId, sessionId: null,
      toolName: binding.toolName, version, args,
    }, key)
    return this.db.transaction(() => {
      const run = this.run(binding.runId)
      const session = this.session(binding.sessionId)
      if (run?.sessionId !== binding.sessionId || session?.workspaceId !== binding.workspaceId) {
        throw new Error("Approval context does not match the run")
      }
      const id = crypto.randomUUID()
      const requestedAt = Date.now()
      const request = {
        ...binding, version, id, status: "pending" as const, riskLevel, expiresAt, requestedAt, sanitizedInput: {},
      }
      this.db.run(`INSERT INTO approvals(id,workspace_id,session_id,run_id,tool_call_id,tool_name,input_hash,
        version,session_scope_hash,workspace_scope_hash,risk_level,status,requested_at,expires_at)
        VALUES (?,?,?,?,?,?,?,?,?,?,?,'pending',?,?)`, [
        id, binding.workspaceId, binding.sessionId, binding.runId, binding.toolCallId, binding.toolName,
        inputHash, version, sessionScopeHash, workspaceScopeHash, riskLevel, requestedAt, expiresAt ?? null,
      ])
      this.append(binding.sessionId, binding.runId, "approval-requested", { ...request, approvalId: id })
      this.recordActivity("approval-requested", `Approval requested: ${binding.toolName}`, binding.sessionId, binding.runId)
      return request
    }).immediate()
  }

  private approvalRow(id: string): ApprovalRow | null {
    return this.db.query<ApprovalRow, [string]>(`SELECT id,workspace_id AS workspaceId,session_id AS sessionId,
      run_id AS runId,tool_call_id AS toolCallId,tool_name AS toolName,input_hash AS inputHash,sanitized_input AS sanitizedInput,
      version,session_scope_hash AS sessionScopeHash,workspace_scope_hash AS workspaceScopeHash,used_at AS usedAt,
      risk_level AS riskLevel,status,requested_at AS requestedAt,expires_at AS expiresAt,
      decided_at AS decidedAt,decided_by AS decidedBy FROM approvals WHERE id=?`).get(id)
  }

  approval(id: string, now = Date.now()) {
    return this.db.transaction(() => {
      const row = this.approvalRow(id)
      if (!row) return null
      const status = this.expireApproval(row, now) ? "expired" : row.status
      const {
        inputHash: _, sessionScopeHash: _session, workspaceScopeHash: _workspace,
        usedAt: _used, sanitizedInput, ...record
      } = row
      return { ...record, status, sanitizedInput: JSON.parse(sanitizedInput) as unknown }
    }).immediate()
  }

  private expireApproval(row: ApprovalRow, now: number): boolean {
    if (row.status !== "pending" || row.expiresAt === null || row.expiresAt > now) return false
    this.db.run("UPDATE approvals SET status='expired' WHERE id=?", [row.id])
    this.append(row.sessionId, row.runId, "approval-expired", { approvalId: row.id })
    return true
  }

  expireApprovals(now = Date.now()): void {
    this.db.transaction(() => {
      const due = this.db.query<{ id: string }, [number]>(
        "SELECT id FROM approvals WHERE status='pending' AND expires_at<=? ORDER BY expires_at,id",
      ).all(now)
      for (const { id } of due) {
        const row = this.approvalRow(id)
        if (row) this.expireApproval(row, now)
      }
    }).immediate()
  }

  decideApproval(id: string, status: "approved" | "denied" | "cancelled", actor: string, now = Date.now()) {
    const changed = this.db.transaction(() => {
      const row = this.approvalRow(id)
      if (!row || this.expireApproval(row, now)) return false
      if (row.status === status && row.decidedBy === actor) return true
      if (row.status !== "pending") return false
      this.db.run("UPDATE approvals SET status=?,decided_at=?,decided_by=? WHERE id=?", [status, now, actor, id])
      const eventType = { approved: "approval-granted", denied: "approval-denied", cancelled: "approval-cancelled" }[status]
      this.append(row.sessionId, row.runId, eventType, { approvalId: id, decidedBy: actor, decidedAt: now })
      this.recordActivity("approval-decided", `Approval ${status}: ${row.toolName}`, row.sessionId, row.runId)
      return true
    }).immediate()
    if (!changed) throw new Error("Approval decision conflicts with stored state")
    return this.approval(id, now)
  }

  validateApproval(id: string, binding: ApprovalBinding, args: unknown, key: Uint8Array, now = Date.now()): boolean {
    const row = this.approvalRow(id)
    return row?.status === "approved" && row.usedAt === null && (row.expiresAt === null || row.expiresAt > now) &&
      this.matchesBinding(row, binding, args, key)
  }

  private matchesBinding(row: ApprovalRow, binding: ApprovalBinding, args: unknown, key: Uint8Array): boolean {
    const expected = Buffer.from(row.inputHash, "hex")
    const actual = Buffer.from(approvalFingerprint(binding, args, key), "hex")
    return expected.length === actual.length && timingSafeEqual(expected, actual)
  }

  /**
   * One-shot consumption: an approved request authorizes exactly one tool call.
   * A replayed or mismatched call returns false.
   */
  consumeApproval(id: string, binding: ApprovalBinding, args: unknown, key: Uint8Array, now = Date.now()): boolean {
    return this.db.transaction(() => {
      const row = this.approvalRow(id)
      if (!row) return false
      if (this.expireApproval(row, now)) return false
      if (row.status !== "approved" || row.usedAt !== null) return false
      if (row.expiresAt !== null && row.expiresAt <= now) return false
      if (!this.matchesBinding(row, binding, args, key)) return false
      const changed = this.db.run(
        "UPDATE approvals SET used_at=? WHERE id=? AND status='approved' AND used_at IS NULL",
        [now, id],
      ).changes
      if (changed !== 1) return false
      this.append(row.sessionId, row.runId, "approval-consumed", { approvalId: id, consumedAt: now })
      return true
    }).immediate()
  }

  /**
   * Approves a pending request and records a scoped rule bound to the exact
   * canonical arguments, tool, version and expiry of the approved action.
   */
  approveScoped(
    id: string,
    scope: ApprovalRuleScopeKind,
    actor: string,
    ttlMs = SCOPED_RULE_TTL_MS,
    now = Date.now(),
  ) {
    const changed = this.db.transaction(() => {
      const row = this.approvalRow(id)
      if (!row || this.expireApproval(row, now)) return false
      if (row.status === "approved" && row.decidedBy === actor) return true
      if (row.status !== "pending") return false
      this.db.run("UPDATE approvals SET status='approved',decided_at=?,decided_by=? WHERE id=?", [now, actor, id])
      this.db.run(`INSERT INTO approval_rules(id,workspace_id,session_id,tool_name,version,rule_hash,
        created_at,decided_by,expires_at) VALUES (?,?,?,?,?,?,?,?,?)`, [
        crypto.randomUUID(), row.workspaceId, scope === "session" ? row.sessionId : null,
        row.toolName, row.version, scope === "session" ? row.sessionScopeHash : row.workspaceScopeHash,
        now, actor, now + Math.max(1, ttlMs),
      ])
      this.append(row.sessionId, row.runId, "approval-granted", {
        approvalId: id, decidedBy: actor, decidedAt: now, scope,
      })
      return true
    }).immediate()
    if (!changed) throw new Error("Approval decision conflicts with stored state")
    return this.approval(id, now)
  }

  /**
   * True when an unexpired scoped rule matches the exact tool, version and
   * canonical arguments for this workspace/session.
   */
  findApprovalRule(scope: ApprovalRuleScope, key: Uint8Array, now = Date.now()): boolean {
    const rows = this.db.query<{ sessionId: string | null; ruleHash: string }, [string, string, number, number]>(
      `SELECT session_id AS sessionId, rule_hash AS ruleHash FROM approval_rules
       WHERE workspace_id=? AND tool_name=? AND version=? AND expires_at>?`,
    ).all(scope.workspaceId, scope.toolName, scope.version, now)
    if (rows.length === 0) return false
    const sessionExpected = Buffer.from(scopeFingerprint({
      workspaceId: scope.workspaceId, sessionId: scope.sessionId,
      toolName: scope.toolName, version: scope.version, args: scope.arguments,
    }, key), "hex")
    const workspaceExpected = Buffer.from(scopeFingerprint({
      workspaceId: scope.workspaceId, sessionId: null,
      toolName: scope.toolName, version: scope.version, args: scope.arguments,
    }, key), "hex")
    return rows.some(({ sessionId, ruleHash }) => {
      const expected = sessionId === null ? workspaceExpected : sessionExpected
      const actual = Buffer.from(ruleHash, "hex")
      return actual.length === expected.length && timingSafeEqual(actual, expected)
    })
  }

  sessions(options: SessionListOptions = {}): ReadonlyArray<SessionRow> {
    const filters: Array<string> = []
    const params: Array<string | number> = []
    filters.push(options.trashed === true ? "s.trashed_at IS NOT NULL" : "s.trashed_at IS NULL")
    if (options.includeArchived !== true) filters.push("s.archived_at IS NULL")
    if (options.query !== undefined && options.query.trim().length > 0) {
      const match = buildSearchQuery(options.query)
      if (match === null) return []
      filters.push("s.id IN (SELECT session_id FROM session_search WHERE session_search MATCH ?)")
      params.push(match)
    }
    const rows = this.db.query<{
      id: string; draft: string; workspaceId: string; state: SessionStatus; providerId: string | null;
      modelId: string | null; title: string | null; pinned: number; archivedAt: number | null;
      trashedAt: number | null; freehandSessionId: string | null; createdAt: number; updatedAt: number;
    }, Array<string | number>>(`SELECT s.id,s.draft,s.state,s.workspace_id AS workspaceId,
      s.provider_id AS providerId,s.model_id AS modelId,s.title,s.pinned,s.archived_at AS archivedAt,
      s.trashed_at AS trashedAt,s.freehand_session_id AS freehandSessionId,s.created_at AS createdAt,
      s.updated_at AS updatedAt FROM sessions s WHERE ${filters.join(" AND ")}
      ORDER BY s.pinned DESC, s.updated_at DESC, s.id`).all(...params)
    return rows.map((row) => ({ ...row, pinned: row.pinned !== 0 }))
  }

  latestCheckpointId(sessionId: string): string | null {
    const row = this.db.query<{ id: string }, [string]>(`SELECT c.id AS id FROM checkpoints c
      JOIN runs r ON r.id=c.run_id WHERE r.session_id=?
      ORDER BY c.created_at DESC, c.rowid DESC LIMIT 1`).get(sessionId)
    return row?.id ?? null
  }

  rewindConversation(sessionId: string, checkpointId?: string) {
    const targetId = checkpointId ?? this.latestCheckpointId(sessionId)
    if (targetId === null) throw new Error("Checkpoint not found")
    return this.db.transaction(() => {
      const session = this.sessionRow(sessionId)
      if (!session) throw new Error("Session not found")
      if (session.trashedAt !== null) throw new Error("Session is trashed")
      if (this.hasUnfinishedRun(sessionId)) throw new Error("Session has unfinished runs")
      const checkpoint = this.checkpoint(targetId)
      if (!checkpoint) throw new Error("Checkpoint not found")
      const run = this.run(checkpoint.runId)
      if (!run || run.sessionId !== sessionId) throw new Error("Checkpoint not found")
      const currentMessages = this.db.query<{ role: string; content: string }, [string]>(
        "SELECT role,content FROM messages WHERE session_id=? ORDER BY position",
      ).all(sessionId)
      const currentConversation = currentMessages
        .filter((message) => message.role === "user" || message.role === "assistant")
        .map((message) => ({ role: message.role, content: message.content }))
      const recovery = this.insertCheckpoint(run, {
        turn: checkpoint.state.turn,
        conversation: currentConversation,
        toolResults: this.toolResults(run.id),
      })
      const now = Date.now()
      this.db.run("DELETE FROM messages WHERE session_id=?", [sessionId])
      for (const message of checkpoint.state.conversation) {
        this.db.run("INSERT INTO messages(session_id,run_id,role,content,timestamp) VALUES (?,?,?,?,?)", [
          sessionId, run.id, message.role, message.content, now,
        ])
      }
      this.db.run("UPDATE sessions SET state='active',updated_at=? WHERE id=?", [now, sessionId])
      this.refreshSessionSearch(sessionId)
      this.append(sessionId, run.id, "session-rewound", {
        checkpointId: checkpoint.id,
        recoveryCheckpointId: recovery.id,
        messagesBefore: currentMessages.length,
        messagesAfter: checkpoint.state.conversation.length,
      })
      return {
        checkpointId: checkpoint.id,
        recoveryCheckpointId: recovery.id,
        runId: run.id,
        messagesBefore: currentMessages.length,
        messagesAfter: checkpoint.state.conversation.length,
        messages: checkpoint.state.conversation,
      }
    }).immediate()
  }

  saveWorkspaceSnapshot(input: {
    readonly sessionId: string
    readonly runId: string
    readonly phase: "before" | "after" | "recovery"
    readonly digest: string
    readonly files: ReadonlyArray<WorkspaceSnapshotFile>
  }): WorkspaceSnapshotRecord {
    return this.db.transaction(() => {
      if (!this.sessionRow(input.sessionId)) throw new Error("Session not found")
      const id = crypto.randomUUID()
      const createdAt = Date.now()
      this.db.run(`INSERT INTO workspace_snapshots(id,session_id,run_id,phase,digest,files,created_at)
        VALUES (?,?,?,?,?,?,?)`, [
        id, input.sessionId, input.runId, input.phase, input.digest,
        JSON.stringify(input.files), createdAt,
      ])
      return { id, ...input, createdAt }
    }).immediate()
  }

  private decodeWorkspaceSnapshot(row: {
    id: string; sessionId: string; runId: string; phase: string; digest: string; files: string; createdAt: number;
  }): WorkspaceSnapshotRecord {
    const files = JSON.parse(row.files) as WorkspaceSnapshotFile[]
    return { ...row, files }
  }

  workspaceSnapshot(id: string): WorkspaceSnapshotRecord | null {
    const row = this.db.query<{
      id: string; sessionId: string; runId: string; phase: string; digest: string; files: string;
      createdAt: number;
    }, [string]>(`SELECT id,session_id AS sessionId,run_id AS runId,phase,digest,files,created_at AS createdAt
      FROM workspace_snapshots WHERE id=?`).get(id)
    return row ? this.decodeWorkspaceSnapshot(row) : null
  }

  workspaceSnapshotPair(sessionId: string, runId?: string): {
    readonly before: WorkspaceSnapshotRecord
    readonly after: WorkspaceSnapshotRecord
  } | null {
    const rows = this.db.query<{
      id: string; sessionId: string; runId: string; phase: string; digest: string; files: string;
      createdAt: number;
    }, [string]>(`SELECT id,session_id AS sessionId,run_id AS runId,phase,digest,files,created_at AS createdAt
      FROM workspace_snapshots WHERE session_id=? ORDER BY created_at DESC, rowid DESC`).all(sessionId)
      .map((row) => this.decodeWorkspaceSnapshot(row))
    const candidateRunIds = runId !== undefined ? [runId] : Array.from(new Set(rows.map((row) => row.runId)))
    for (const candidate of candidateRunIds) {
      const before = rows.find((row) => row.runId === candidate && row.phase === "before")
      const after = rows.find((row) => row.runId === candidate && row.phase === "after")
      if (before && after) return { before, after }
    }
    return null
  }

  enqueueQueuedMessage(input: {
    readonly id: string
    readonly sessionId: string
    readonly runId?: string | null
    readonly text: string
    readonly mode: "steer" | "queue"
  }): QueuedMessageRecord {
    if (input.text.trim().length === 0 || input.text.length > 64_000) {
      throw new Error("Queued message text must be nonempty and bounded")
    }
    if (input.mode !== "steer" && input.mode !== "queue") {
      throw new Error("Queued message mode is invalid")
    }
    return this.db.transaction(() => {
      if (!this.sessionRow(input.sessionId)) throw new Error("Session not found")
      const createdAt = Date.now()
      this.db.run(`INSERT INTO queued_messages(id,session_id,run_id,text,mode,state,created_at,updated_at)
        VALUES (?,?,?,?,?,?,?,?)`, [
        input.id, input.sessionId, input.runId ?? null, input.text, input.mode, "queued", createdAt, createdAt,
      ])
      return {
        id: input.id, sessionId: input.sessionId, runId: input.runId ?? null, text: input.text,
        mode: input.mode, state: "queued" as const, createdAt, updatedAt: createdAt,
      }
    }).immediate()
  }

  queuedMessages(sessionId: string, includeSettled = false): ReadonlyArray<QueuedMessageRecord> {
    const rows = this.db.query<{
      id: string; sessionId: string; runId: string | null; text: string; mode: "steer" | "queue";
      state: "queued" | "delivered" | "withdrawn"; createdAt: number; updatedAt: number;
    }, [string]>(`SELECT id,session_id AS sessionId,run_id AS runId,text,mode,state,
        created_at AS createdAt,updated_at AS updatedAt FROM queued_messages WHERE session_id=?
        ${includeSettled ? "" : "AND state='queued'"} ORDER BY created_at, id`).all(sessionId)
    return rows
  }

  editQueuedMessage(sessionId: string, id: string, text: string, mode?: "steer" | "queue"): QueuedMessageRecord | null {
    if (text.trim().length === 0 || text.length > 64_000) {
      throw new Error("Queued message text must be nonempty and bounded")
    }
    if (mode !== undefined && mode !== "steer" && mode !== "queue") {
      throw new Error("Queued message mode is invalid")
    }
    return this.db.transaction(() => {
      const existing = this.db.query<{
        id: string; sessionId: string; runId: string | null; text: string; mode: "steer" | "queue";
        state: "queued" | "delivered" | "withdrawn"; createdAt: number; updatedAt: number;
      }, [string, string]>(`SELECT id,session_id AS sessionId,run_id AS runId,text,mode,state,
          created_at AS createdAt,updated_at AS updatedAt FROM queued_messages
          WHERE session_id=? AND id=? AND state='queued'`).get(sessionId, id)
      if (!existing) return null
      const nextMode = mode ?? existing.mode
      const updatedAt = Date.now()
      this.db.run("UPDATE queued_messages SET text=?, mode=?, updated_at=? WHERE session_id=? AND id=? AND state='queued'",
        [text, nextMode, updatedAt, sessionId, id])
      return { ...existing, text, mode: nextMode, updatedAt }
    }).immediate()
  }

  settleQueuedMessage(sessionId: string, id: string, state: "delivered" | "withdrawn"): boolean {
    return this.db.transaction(() => {
      const result = this.db.run(
        "UPDATE queued_messages SET state=?, updated_at=? WHERE id=? AND session_id=? AND state='queued'",
        [state, Date.now(), id, sessionId],
      )
      return result.changes > 0
    }).immediate()
  }

  withdrawAllQueuedMessages(sessionId: string): number {
    return this.db.transaction(() => {
      const result = this.db.run(
        "UPDATE queued_messages SET state='withdrawn', updated_at=? WHERE session_id=? AND state='queued'",
        [Date.now(), sessionId],
      )
      return result.changes
    }).immediate()
  }

  setSkillTrust(path: string, digest: string, trusted: boolean): void {
    this.db.transaction(() => {
      if (trusted) {
        this.db.run("INSERT INTO skill_trust(path,digest,trusted_at) VALUES (?,?,?) ON CONFLICT(path) DO UPDATE SET digest=excluded.digest, trusted_at=excluded.trusted_at",
          [path, digest, Date.now()])
      } else {
        this.db.run("DELETE FROM skill_trust WHERE path=?", [path])
      }
    }).immediate()
  }

  isSkillTrusted(path: string, digest: string): boolean {
    const row = this.db.query<{ digest: string }, [string]>(
      "SELECT digest FROM skill_trust WHERE path=?",
    ).get(path)
    return row?.digest === digest
  }

  private decodeWorkspace(row: {
    id: string; path: string; name: string; trusted: number; pinned: number; createdAt: number; lastOpenedAt: number;
  }): WorkspaceRecord {
    return {
      id: row.id,
      path: row.path,
      name: row.name,
      trusted: row.trusted === 1,
      pinned: row.pinned === 1,
      createdAt: row.createdAt,
      lastOpenedAt: row.lastOpenedAt,
    }
  }

  upsertWorkspace(path: string, name: string): WorkspaceRecord {
    return this.db.transaction(() => {
      const now = Date.now()
      const existing = this.db.query<{
        id: string; path: string; name: string; trusted: number; pinned: number;
        createdAt: number; lastOpenedAt: number;
      }, [string]>(`SELECT id,path,name,trusted,pinned,created_at AS createdAt,last_opened_at AS lastOpenedAt
        FROM workspaces WHERE path=?`).get(path)
      if (existing) {
        this.db.run("UPDATE workspaces SET name=?, last_opened_at=? WHERE id=?", [name, now, existing.id])
        return this.decodeWorkspace({ ...existing, name, lastOpenedAt: now })
      }
      const id = crypto.randomUUID()
      this.db.run("INSERT INTO workspaces(id,path,name,trusted,pinned,created_at,last_opened_at) VALUES (?,?,?,0,0,?,?)",
        [id, path, name, now, now])
      return this.decodeWorkspace({ id, path, name, trusted: 0, pinned: 0, createdAt: now, lastOpenedAt: now })
    }).immediate()
  }

  workspaceById(id: string): WorkspaceRecord | null {
    const row = this.db.query<{
      id: string; path: string; name: string; trusted: number; pinned: number;
      createdAt: number; lastOpenedAt: number;
    }, [string]>(`SELECT id,path,name,trusted,pinned,created_at AS createdAt,last_opened_at AS lastOpenedAt
      FROM workspaces WHERE id=?`).get(id)
    return row ? this.decodeWorkspace(row) : null
  }

  recentWorkspaces(limit = 20): ReadonlyArray<WorkspaceRecord> {
    const bounded = Math.max(1, Math.min(100, Math.trunc(limit)))
    return this.db.query<{
      id: string; path: string; name: string; trusted: number; pinned: number;
      createdAt: number; lastOpenedAt: number;
    }, [number]>(`SELECT id,path,name,trusted,pinned,created_at AS createdAt,last_opened_at AS lastOpenedAt
      FROM workspaces ORDER BY pinned DESC, last_opened_at DESC LIMIT ?`).all(bounded).map((row) => this.decodeWorkspace(row))
  }

  updateWorkspace(id: string, patch: { readonly trusted?: boolean; readonly pinned?: boolean }): WorkspaceRecord | null {
    return this.db.transaction(() => {
      const existing = this.workspaceById(id)
      if (existing === null) return null
      const trusted = patch.trusted ?? existing.trusted
      const pinned = patch.pinned ?? existing.pinned
      this.db.run("UPDATE workspaces SET trusted=?, pinned=? WHERE id=?",
        [trusted ? 1 : 0, pinned ? 1 : 0, id])
      return { ...existing, trusted, pinned }
    }).immediate()
  }

  removeWorkspace(id: string): boolean {
    return this.db.run("DELETE FROM workspaces WHERE id=?", [id]).changes > 0
  }

  workspaceGroups(): ReadonlyArray<WorkspaceGroupRecord> {
    const groups = this.db.query<{ id: string; name: string; createdAt: number }, []>(
      "SELECT id,name,created_at AS createdAt FROM workspace_groups ORDER BY name COLLATE NOCASE, id",
    ).all()
    return groups.map((group) => ({
      ...group,
      workspaceIds: this.db.query<{ workspaceId: string }, [string]>(
        "SELECT workspace_id AS workspaceId FROM workspace_group_members WHERE group_id=? ORDER BY workspace_id",
      ).all(group.id).map((row) => row.workspaceId),
    }))
  }

  createWorkspaceGroup(name: string): WorkspaceGroupRecord {
    return this.db.transaction(() => {
      const existing = this.db.query<{ id: string }, [string]>(
        "SELECT id FROM workspace_groups WHERE name=? COLLATE NOCASE",
      ).get(name)
      if (existing) throw new Error("Workspace group already exists")
      const id = crypto.randomUUID()
      const createdAt = Date.now()
      this.db.run("INSERT INTO workspace_groups(id,name,created_at) VALUES (?,?,?)", [id, name, createdAt])
      return { id, name, createdAt, workspaceIds: [] }
    }).immediate()
  }

  deleteWorkspaceGroup(id: string): boolean {
    return this.db.run("DELETE FROM workspace_groups WHERE id=?", [id]).changes > 0
  }

  addWorkspaceGroupMember(groupId: string, workspaceId: string): boolean {
    return this.db.transaction(() => {
      if (this.workspaceById(workspaceId) === null) throw new Error("Workspace not found")
      const group = this.db.query<{ id: string }, [string]>("SELECT id FROM workspace_groups WHERE id=?").get(groupId)
      if (!group) throw new Error("Workspace group not found")
      return this.db.run(
        "INSERT OR IGNORE INTO workspace_group_members(group_id, workspace_id) VALUES (?,?)",
        [groupId, workspaceId],
      ).changes > 0
    }).immediate()
  }

  removeWorkspaceGroupMember(groupId: string, workspaceId: string): boolean {
    return this.db.run(
      "DELETE FROM workspace_group_members WHERE group_id=? AND workspace_id=?",
      [groupId, workspaceId],
    ).changes > 0
  }

  projectScripts(workspaceId: string): ReadonlyArray<ProjectScriptRecord> {
    return this.db.query<{ name: string; command: string; setup: number }, [string]>(
      `SELECT name, command, setup FROM project_scripts WHERE workspace_id=? ORDER BY position ASC`,
    ).all(workspaceId).map((row) => ({ name: row.name, command: row.command, setup: row.setup === 1 }))
  }

  replaceProjectScripts(workspaceId: string, scripts: ReadonlyArray<ProjectScriptRecord>): void {
    this.db.transaction(() => {
      this.db.run("DELETE FROM project_scripts WHERE workspace_id=?", [workspaceId])
      for (let position = 0; position < scripts.length; position += 1) {
        const script = scripts[position]
        if (script === undefined) continue
        this.db.run("INSERT INTO project_scripts (workspace_id,position,name,command,setup) VALUES (?,?,?,?,?)",
          [workspaceId, position, script.name, script.command, script.setup ? 1 : 0])
      }
    }).immediate()
  }

  changeComments(workspaceId: string): ReadonlyArray<ChangeCommentRecord> {
    return this.db.query<{
      id: string; workspaceId: string; path: string; line: number; body: string;
      createdAt: number; resolvedAt: number | null;
    }, [string]>(`SELECT id, workspace_id AS workspaceId, path, line, body, created_at AS createdAt,
      resolved_at AS resolvedAt FROM change_comments WHERE workspace_id=? ORDER BY path ASC, line ASC, created_at ASC`)
      .all(workspaceId)
  }

  createChangeComment(id: string, workspaceId: string, path: string, line: number, body: string): ChangeCommentRecord {
    const createdAt = Date.now()
    this.db.run("INSERT INTO change_comments (id,workspace_id,path,line,body,created_at,resolved_at) VALUES (?,?,?,?,?,?,NULL)",
      [id, workspaceId, path, line, body, createdAt])
    return { id, workspaceId, path, line, body, createdAt, resolvedAt: null }
  }

  setChangeCommentResolved(workspaceId: string, id: string, resolved: boolean): ChangeCommentRecord | null {
    const existing = this.db.query<{
      id: string; workspaceId: string; path: string; line: number; body: string;
      createdAt: number; resolvedAt: number | null;
    }, [string, string]>(`SELECT id, workspace_id AS workspaceId, path, line, body, created_at AS createdAt,
      resolved_at AS resolvedAt FROM change_comments WHERE workspace_id=? AND id=?`).get(workspaceId, id)
    if (!existing) return null
    const resolvedAt = resolved ? Date.now() : null
    this.db.run("UPDATE change_comments SET resolved_at=? WHERE workspace_id=? AND id=?",
      [resolvedAt, workspaceId, id])
    return { ...existing, resolvedAt }
  }

  deleteChangeComment(workspaceId: string, id: string): boolean {
    const result = this.db.run("DELETE FROM change_comments WHERE workspace_id=? AND id=?", [workspaceId, id])
    return result.changes > 0
  }

  recordActivity(kind: string, summary: string, sessionId: string | null = null, runId: string | null = null): ActivityRecord {
    const cleanKind = kind.trim()
    const cleanSummary = summary.trim()
    if (!/^[a-z][a-z0-9_-]{0,40}$/.test(cleanKind)) throw new Error("Invalid activity kind")
    if (cleanSummary.length === 0 || cleanSummary.length > 240) throw new Error("Invalid activity summary")
    const record: ActivityRecord = {
      id: crypto.randomUUID(),
      kind: cleanKind,
      sessionId,
      runId,
      summary: cleanSummary,
      createdAt: Date.now(),
      readAt: null,
    }
    this.db.run("INSERT INTO activity_feed (id,kind,session_id,run_id,summary,created_at,read_at) VALUES (?,?,?,?,?,?,NULL)",
      [record.id, record.kind, record.sessionId, record.runId, record.summary, record.createdAt])
    return record
  }

  activityFeed(limit = 50, unreadOnly = false): ReadonlyArray<ActivityRecord> {
    const bounded = Math.max(1, Math.min(200, Math.trunc(limit)))
    const where = unreadOnly ? "WHERE read_at IS NULL " : ""
    return this.db.query<{
      id: string; kind: string; sessionId: string | null; runId: string | null;
      summary: string; createdAt: number; readAt: number | null;
    }, [number]>(`SELECT id, kind, session_id AS sessionId, run_id AS runId, summary,
      created_at AS createdAt, read_at AS readAt FROM activity_feed ${where}
      ORDER BY created_at DESC, rowid DESC LIMIT ?`).all(bounded)
  }

  unreadActivityCount(): number {
    const row = this.db.query<{ count: number }, []>(
      "SELECT COUNT(*) AS count FROM activity_feed WHERE read_at IS NULL",
    ).get()
    return row?.count ?? 0
  }

  markActivityRead(ids: ReadonlyArray<string> | null): number {
    const now = Date.now()
    if (ids === null) {
      return this.db.run("UPDATE activity_feed SET read_at=? WHERE read_at IS NULL", [now]).changes
    }
    let updated = 0
    for (const id of ids) {
      updated += this.db.run("UPDATE activity_feed SET read_at=? WHERE id=? AND read_at IS NULL", [now, id]).changes
    }
    return updated
  }

  createMcpServer(input: {
    readonly id: string; readonly name: string; readonly transport: "stdio" | "http";
    readonly command: string | null; readonly args: ReadonlyArray<string>; readonly url: string | null;
    readonly secretRef: string | null; readonly allowedTools: ReadonlyArray<string>; readonly enabled: boolean;
  }): McpServerRow | null {
    const now = Date.now()
    const existing = this.db.query<{ id: string }, [string]>("SELECT id FROM mcp_servers WHERE name=?").get(input.name)
    if (existing) return null
    this.db.run(
      `INSERT INTO mcp_servers(id,name,transport,command,args,url,secret_ref,allowed_tools,enabled,created_at,updated_at)
       VALUES (?,?,?,?,?,?,?,?,?,?,?)`,
      [input.id, input.name, input.transport, input.command, JSON.stringify(input.args), input.url,
        input.secretRef, JSON.stringify(input.allowedTools), input.enabled ? 1 : 0, now, now],
    )
    return this.mcpServer(input.id)
  }

  mcpServers(): ReadonlyArray<McpServerRow> {
    return this.db.query<McpServerRow, []>(
      `SELECT id,name,transport,command,args,url,secret_ref AS secretRef,allowed_tools AS allowedTools,
       enabled,created_at AS createdAt,updated_at AS updatedAt FROM mcp_servers ORDER BY name, id`,
    ).all().map(normalizeMcpRow)
  }

  mcpServer(id: string): McpServerRow | null {
    const row = this.db.query<McpServerRow, [string]>(
      `SELECT id,name,transport,command,args,url,secret_ref AS secretRef,allowed_tools AS allowedTools,
       enabled,created_at AS createdAt,updated_at AS updatedAt FROM mcp_servers WHERE id=?`,
    ).get(id)
    return row ? normalizeMcpRow(row) : null
  }

  setMcpServerEnabled(id: string, enabled: boolean): McpServerRow | null {
    const changes = this.db.run("UPDATE mcp_servers SET enabled=?, updated_at=? WHERE id=?",
      [enabled ? 1 : 0, Date.now(), id]).changes
    return changes > 0 ? this.mcpServer(id) : null
  }

  deleteMcpServer(id: string): boolean {
    return this.db.run("DELETE FROM mcp_servers WHERE id=?", [id]).changes > 0
  }

  schemaVersion(): number {
    const row = this.db.query<{ user_version: number }, []>("PRAGMA user_version").get()
    return row?.user_version ?? 0
  }

  runUsageRows(): ReadonlyArray<{
    readonly id: string
    readonly sessionId: string
    readonly status: string
    readonly parameters: unknown
    readonly result: unknown
  }> {
    const rows = this.db.query<{ id: string; sessionId: string; status: string; parameters: string; result: string | null }, []>(
      "SELECT id,session_id AS sessionId,status,parameters,result FROM runs ORDER BY created_at, id",
    ).all()
    const parseSafe = (raw: string | null): unknown => {
      if (raw === null) return null
      try {
        return JSON.parse(raw) as unknown
      } catch {
        return null
      }
    }
    return rows.map((row) => ({
      id: row.id,
      sessionId: row.sessionId,
      status: row.status,
      parameters: parseSafe(row.parameters),
      result: parseSafe(row.result),
    }))
  }

  diagnosticsCounts(): {
    readonly sessions: number
    readonly runs: number
    readonly messages: number
    readonly toolExecutions: number
  } {
    const count = (table: string): number =>
      this.db.query<{ value: number }, []>(`SELECT COUNT(*) AS value FROM ${table}`).get()?.value ?? 0
    return {
      sessions: count("sessions"),
      runs: count("runs"),
      messages: count("messages"),
      toolExecutions: count("tool_executions"),
    }
  }

  runs(limit = 100, offset = 0) {
    return this.db.query("SELECT id,session_id AS sessionId,status,revision FROM runs ORDER BY created_at,id LIMIT ? OFFSET ?").all(limit, offset)
  }

  cursor(sessionId: string, eventId: string): number | null {
    return this.db.query<{ position: number }, [string, string]>(
      "SELECT position FROM events WHERE session_id=? AND id=?",
    ).get(sessionId, eventId)?.position ?? null
  }

  events(sessionId: string, after = 0, limit = 250) {
    const rows = this.db.query<{
      id: string; type: string; position: number; runId: string | null; timestamp: number; payload: string
    }, [string, number, number]>(`
      SELECT id,type,position,run_id AS runId,timestamp,payload FROM events
      WHERE session_id=? AND position>? ORDER BY position LIMIT ?
    `).all(sessionId, after, limit)
    return rows.map(({ id, payload, ...event }) => ({
      ...Object.fromEntries(Object.entries(JSON.parse(payload) as object)), ...event, eventId: id, sessionId,
    }))
  }
}
