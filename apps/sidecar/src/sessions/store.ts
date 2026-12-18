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

export class LifecycleStore {
  private readonly db: Database

  constructor(path: string) {
    this.db = new Database(path, { strict: true })
    try {
      this.db.exec("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA secure_delete = ON")
      this.db.transaction(() => {
        const migration = this.db.query<{ user_version: number }, []>("PRAGMA user_version").get()
        const version = migration?.user_version ?? 0
        if (version !== 0 && version !== 1 && version !== 2 && version !== 3) {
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

  createSession(workspaceId: string): { readonly id: string; readonly workspaceId: string } {
    return this.db.transaction(() => {
      const id = crypto.randomUUID()
      const now = Date.now()
      this.db.run("INSERT INTO sessions(id,workspace_id,created_at,updated_at) VALUES (?,?,?,?)", [id, workspaceId, now, now])
      this.append(id, null, "session-start", { metadata: { workspaceId }, state: "starting" })
      return { id, workspaceId }
    }).immediate()
  }

  session(id: string) {
    return this.db.query<{ id: string; draft: string; workspaceId: string; state: SessionStatus; providerId: string | null; modelId: string | null }, [string]>(
      "SELECT id,draft,state,workspace_id AS workspaceId,provider_id AS providerId,model_id AS modelId FROM sessions WHERE id=?",
    ).get(id)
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
    return this.db.transaction(() => this.db.run(
      `DELETE FROM sessions WHERE id=? AND NOT EXISTS (
        SELECT 1 FROM runs WHERE session_id=? AND status IN ${unfinished}
      )`, [id, id],
    ).changes === 1).immediate()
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
      this.db.run(`UPDATE sessions SET updated_at=?,provider_id=coalesce(?,provider_id),model_id=coalesce(?,model_id)
        WHERE id=?`, [now, selection.provider ?? null, selection.model ?? null, sessionId])
      this.append(sessionId, id, "run-record-created", { parameters: selection })
    }).immediate()
  }

  recordMessage(runId: string, message: Message): void {
    this.db.run(`INSERT INTO messages(session_id,run_id,role,content,timestamp)
      SELECT session_id,id,?,?,? FROM runs WHERE id=? AND status='running_model'`,
      [message.role, redactText(message.content), Date.now(), runId])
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
      const id = crypto.randomUUID()
      const version = run.revision + 1
      const payload = JSON.stringify(state)
      const checksum = checkpointDigest({ id, runId, version, schemaVersion, payload })
      this.db.run("UPDATE runs SET revision=? WHERE id=?", [version, runId])
      this.db.run("INSERT INTO checkpoints VALUES (?,?,?,?,?,?,?)", [id, runId, version, schemaVersion, payload, checksum, Date.now()])
      this.db.run(`DELETE FROM checkpoints WHERE run_id=? AND version NOT IN (
        SELECT version FROM checkpoints WHERE run_id=? ORDER BY version DESC LIMIT 50
      )`, [runId, runId])
      this.append(run.sessionId, runId, "checkpoint-created", { checkpointId: id, version })
      return { id, runId, version, schemaVersion, state }
    }).immediate()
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

  sessions() {
    return this.db.query(`SELECT id,workspace_id AS workspaceId,created_at AS createdAt,updated_at AS updatedAt,
      state,provider_id AS providerId,model_id AS modelId FROM sessions ORDER BY created_at,id`).all()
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
