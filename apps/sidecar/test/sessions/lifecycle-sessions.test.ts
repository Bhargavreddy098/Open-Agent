import { describe, expect, test, afterEach } from "bun:test"
import { Database } from "bun:sqlite"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { AgentRunManager } from "../../src/agent/runtime.ts"
import { AgentToolRegistry } from "../../src/agent/tools.ts"
import { createSidecarApp } from "../../src/server.ts"
import type { AgentExecutionEngine } from "../../src/agent/engine.ts"
import type { AgentRunSandbox } from "../../src/agent/runtime.ts"
import type { SandboxManager } from "../../src/sandbox/manager.ts"
import { createWorkspaceSnapshotStore } from "../../src/sessions/workspace-snapshots.ts"
import { Message, Secret } from "@openagent/ai"

const TEST_TOKEN = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
const authHeaders = { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" }

const cleanup: Array<() => void> = []

afterEach(() => {
  while (cleanup.length > 0) cleanup.pop()?.()
})

const tempDir = (): string => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-lifecycle-sessions-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

const createStore = (): { store: LifecycleStore; dir: string; path: string } => {
  const dir = tempDir()
  const path = join(dir, "lifecycle.sqlite")
  const store = new LifecycleStore(path)
  cleanup.push(() => store.close())
  return { store, dir, path }
}

const V1_SCHEMA = `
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
`

const api = (app: (request: Request) => Promise<Response>, path: string, init?: RequestInit) =>
  app(new Request(`http://127.0.0.1:12345${path}`, {
    ...init,
    headers: { ...authHeaders, ...(init?.headers ?? {}) },
  }))

const createApp = (store: LifecycleStore, workspaceSnapshotsRoot?: string, workspacePath?: string) => {
  const toolRegistry = new AgentToolRegistry()
  const manager = new AgentRunManager({ engine: { id: "fixture", run: async () => ({}) }, toolRegistry, lifecycle: store })
  const workspaceSnapshots = workspaceSnapshotsRoot !== undefined && workspacePath !== undefined
    ? createWorkspaceSnapshotStore({ store, rootDir: workspaceSnapshotsRoot })
    : undefined
  const sandbox = workspacePath !== undefined
    ? { manager: {} as SandboxManager, workspacePath } as AgentRunSandbox
    : undefined
  const app = createSidecarApp({
    token: TEST_TOKEN,
    lifecycle: store,
    approvalFingerprintKey: new Uint8Array(32).fill(7),
    agentRunManager: manager,
    ...(workspaceSnapshots !== undefined ? { workspaceSnapshots } : {}),
    ...(sandbox !== undefined ? { sandbox } : {}),
    resolverOptions: {
      env: { BIFROST_BASE_URL: "https://gateway.invalid/v1" },
      resolveCredential: async () => ({ providerId: "openai", apiKey: Secret.make("sk-fixture") }),
    },
  })
  return { app, manager, workspaceSnapshots }
}

describe("018 lifecycle store migration and session management", () => {
  test("migrates a v1 database to v8 and fails closed on an unknown version", () => {
    const dir = tempDir()
    const path = join(dir, "legacy.sqlite")
    const legacy = new Database(path)
    legacy.exec(V1_SCHEMA)
    legacy.run("INSERT INTO sessions(id,workspace_id,created_at,updated_at,state,draft) VALUES (?,?,?,?,?,?)",
      ["old-session", "ws-1", 1, 1, "active", "kept"])
    legacy.close()

    const store = new LifecycleStore(path)
    cleanup.push(() => store.close())
    expect(store.session("old-session")).toMatchObject({
      id: "old-session", workspaceId: "ws-1", draft: "kept", title: null, pinned: false,
      archivedAt: null, trashedAt: null, freehandSessionId: null,
    })
    const migrated = store.createSession("ws-1")
    expect(store.updateSessionMetadata(migrated.id, { title: "Migrated", pinned: true }).title).toBe("Migrated")
    store.close()
    cleanup.pop()

    const check = new Database(path)
    const version = check.query<{ user_version: number }, []>("PRAGMA user_version").get()
    expect(version?.user_version).toBe(9)
    check.close()

    const unknownDir = tempDir()
    const unknownPath = join(unknownDir, "future.sqlite")
    const future = new Database(unknownPath)
    future.exec("PRAGMA user_version = 99")
    future.close()
    expect(() => new LifecycleStore(unknownPath)).toThrow("Unsupported lifecycle database version")
  })

  test("auto-titles, pins, archives, searches indexed messages, and filters lists", () => {
    const { store } = createStore()
    const session = store.createSession("ws-1")
    store.createRun(session.id, "run-1", { model: "m", provider: "openai" }, [
      { role: "user", content: "Explain PostgreSQL vacuuming in detail" },
    ])
    store.transition("run-1", "queued")
    store.transition("run-1", "running_model")
    store.recordMessage("run-1", { role: "assistant", content: "Vacuum reclaims dead tuples." })
    expect(store.session(session.id)?.title).toBe("Explain PostgreSQL vacuuming in detail")

    const other = store.createSession("ws-1")
    store.createRun(other.id, "run-2", { model: "m", provider: "openai" }, [
      { role: "user", content: "Bake sourdough bread" },
    ])
    store.updateSessionMetadata(other.id, { title: "Sourdough", pinned: true, archived: true })

    expect(store.sessions().map((row) => row.id)).toEqual([session.id])
    expect(store.sessions({ includeArchived: true }).map((row) => row.id)).toEqual([other.id, session.id])
    expect(store.sessions({ query: "vacuuming" }).map((row) => row.id)).toEqual([session.id])
    expect(store.sessions({ query: "dead tuples" }).map((row) => row.id)).toEqual([session.id])
    expect(store.sessions({ query: "sourdough" }).map((row) => row.id)).toEqual([])
    expect(store.sessions({ query: "sourdough", includeArchived: true }).map((row) => row.id)).toEqual([other.id])
    expect(store.sessions({ query: "\"quote\\* odd" })).toEqual([])

    expect(() => store.updateSessionMetadata(session.id, { title: "  " })).toThrow()
    expect(() => store.updateSessionMetadata(session.id, { title: "x".repeat(121) })).toThrow()
    expect(() => store.updateSessionMetadata(session.id, {})).toThrow("Session metadata update is empty")
    expect(store.updateSessionMetadata(other.id, { archived: false, pinned: false })).toMatchObject({
      archivedAt: null, pinned: false,
    })
    store.updateSessionMetadata(other.id, { title: null })
    expect(store.session(other.id)?.title).toBeNull()
  })

  test("forks messages selectively, soft-trashes and restores, and refuses busy sessions", () => {
    const { store } = createStore()
    const source = store.createSession("ws-1")
    store.createRun(source.id, "run-1", { model: "m", provider: "openai" }, [
      { role: "user", content: "First question" },
    ])
    store.transition("run-1", "queued")
    store.transition("run-1", "running_model")
    store.recordMessage("run-1", { role: "assistant", content: "First answer" })
    store.transition("run-1", "completed", undefined, { turns: 1, durationMs: 5 })
    store.createRun(source.id, "run-2", { model: "m", provider: "openai" }, [
      { role: "user", content: "Second question" },
    ])
    store.transition("run-2", "queued")
    store.transition("run-2", "running_model")
    store.recordMessage("run-2", { role: "assistant", content: "Second answer" })
    store.transition("run-2", "completed", undefined, { turns: 1, durationMs: 5 })
    store.updateSessionMetadata(source.id, { title: "Original" })

    const forked = store.forkSession(source.id, { messageCount: 2 })
    expect(forked.title).toBe("Original (branch)")
    expect(store.messages(forked.id).map((message) => message.content)).toEqual(["First question", "First answer"])
    expect(store.messages(source.id)).toHaveLength(4)
    expect(store.sessions({ query: "Second answer" }).map((row) => row.id)).toEqual([source.id])
    expect(store.forkSession(source.id).title).toBe("Original (branch)")

    const running = store.createSession("ws-1")
    store.createRun(running.id, "run-3", { model: "m", provider: "openai" }, [{ role: "user", content: "Busy" }])
    store.transition("run-3", "queued")
    expect(store.trashSession(running.id)).toBe("busy")
    expect(() => store.forkSession(running.id)).toThrow("Session has unfinished runs")

    expect(store.trashSession(source.id)).toBe("ok")
    expect(store.sessions().map((row) => row.id)).not.toContain(source.id)
    expect(store.sessions({ trashed: true }).map((row) => row.id)).toEqual([source.id])
    expect(() => store.forkSession(source.id)).toThrow("Session is trashed")
    expect(store.restoreSession(source.id)).toBe("ok")
    expect(store.restoreSession(source.id)).toBe("not-trashed")
    expect(store.sessions().map((row) => row.id)).toContain(source.id)
    expect(store.trashSession(source.id)).toBe("ok")
    expect(store.deleteSession(source.id)).toBe(true)
    expect(store.session(source.id)).toBeNull()
    expect(store.sessions({ trashed: true })).toEqual([])
  })

  test("binds a Freehand session id exactly once per side with validation", () => {
    const { store } = createStore()
    const first = store.createSession("ws-1")
    const second = store.createSession("ws-1")
    expect(store.bindFreehandSession(first.id, "20261218-101500-a1b2c3")).toMatchObject({
      freehandSessionId: "20261218-101500-a1b2c3",
    })
    expect(store.sessionByFreehandId("20261218-101500-a1b2c3")?.id).toBe(first.id)
    expect(store.bindFreehandSession(first.id, "20261218-101500-a1b2c3").id).toBe(first.id)
    expect(() => store.bindFreehandSession(first.id, "20261218-101500-ffffff")).toThrow("already bound")
    expect(() => store.bindFreehandSession(second.id, "20261218-101500-a1b2c3")).toThrow("already bound")
    expect(() => store.bindFreehandSession(second.id, "../escape")).toThrow("Invalid Freehand session id")
    expect(store.sessionByFreehandId("missing")).toBeNull()
  })

  test("rewinds conversation to a checkpoint with a recovery checkpoint and events", () => {
    const { store } = createStore()
    const session = store.createSession("ws-1")
    store.createRun(session.id, "run-1", { model: "m", provider: "openai" }, [
      { role: "user", content: "Turn one" },
    ])
    store.transition("run-1", "queued")
    store.transition("run-1", "running_model")
    const first = store.saveCheckpoint("run-1", {
      turn: 1,
      conversation: [{ role: "user", content: "Turn one" }],
      toolResults: [],
    })
    store.recordMessage("run-1", { role: "assistant", content: "Answer one" })
    store.transition("run-1", "completed", undefined, { turns: 1, durationMs: 3 })
    store.createRun(session.id, "run-2", { model: "m", provider: "openai" }, [
      { role: "user", content: "Turn two" },
    ])
    store.transition("run-2", "queued")
    store.transition("run-2", "running_model")
    store.recordMessage("run-2", { role: "assistant", content: "Answer two" })
    store.transition("run-2", "completed", undefined, { turns: 1, durationMs: 3 })
    expect(store.session(session.id)?.title).toBe("Turn one")

    const rewound = store.rewindConversation(session.id, first.id)
    expect(rewound.checkpointId).toBe(first.id)
    expect(rewound.messagesBefore).toBe(4)
    expect(rewound.messagesAfter).toBe(1)
    expect(store.messages(session.id).map((message) => message.content)).toEqual(["Turn one"])
    expect(store.checkpoint(rewound.recoveryCheckpointId)?.state.conversation.map((m) => m.content))
      .toEqual(["Turn one", "Answer one", "Turn two", "Answer two"])
    expect(store.session(session.id)?.state).toBe("active")
    expect(store.events(session.id).some((event) => event.type === "session-rewound")).toBe(true)
    expect(store.sessions({ query: "Turn one" }).map((row) => row.id)).toEqual([session.id])
    expect(store.sessions({ query: "Answer two" }).map((row) => row.id)).toEqual([])
    expect(() => store.rewindConversation(session.id, "missing")).toThrow("Checkpoint not found")

    const other = store.createSession("ws-1")
    expect(() => store.rewindConversation(other.id, first.id)).toThrow("Checkpoint not found")
  })

  test("routes expose search, metadata, fork, trash/restore, confirmed delete and conversation rewind", async () => {
    const { store } = createStore()
    const { app } = createApp(store)
    const created = await api(app, "/v1/sessions", {
      method: "POST", body: JSON.stringify({ workspaceId: "ws-1" }),
    })
    const sessionId = (await created.json() as { id: string }).id

    const patched = await api(app, `/v1/sessions/${sessionId}`, {
      method: "PATCH", body: JSON.stringify({ title: "Route session", pinned: true }),
    })
    expect(patched.status).toBe(200)
    expect(await patched.json()).toMatchObject({ title: "Route session", pinned: true })
    expect((await api(app, `/v1/sessions/${sessionId}`, {
      method: "PATCH", body: JSON.stringify({ unknown: true }),
    })).status).toBe(400)

    const listed = await api(app, "/v1/sessions?q=route")
    expect((await listed.json() as Array<{ id: string }>).map((row) => row.id)).toEqual([sessionId])
    expect((await api(app, "/v1/sessions?archived=maybe")).status).toBe(400)
    expect((await api(app, `/v1/sessions?q=${"x".repeat(201)}`)).status).toBe(400)

    const forked = await api(app, `/v1/sessions/${sessionId}/fork`, {
      method: "POST", body: JSON.stringify({ title: "Forked" }),
    })
    expect(forked.status).toBe(201)
    expect(await forked.json()).toMatchObject({ title: "Forked" })

    store.createRun(sessionId, "run-1", { model: "m", provider: "openai" }, [
      { role: "user", content: "Route turn" },
    ])
    store.transition("run-1", "queued")
    store.transition("run-1", "running_model")
    const checkpoint = store.saveCheckpoint("run-1", {
      turn: 1, conversation: [{ role: "user", content: "Route turn" }], toolResults: [],
    })
    store.recordMessage("run-1", { role: "assistant", content: "Route answer" })
    store.transition("run-1", "completed", undefined, { turns: 1, durationMs: 2 })

    const rewound = await api(app, `/v1/sessions/${sessionId}/rewind`, {
      method: "POST", body: JSON.stringify({ checkpointId: checkpoint.id }),
    })
    expect(rewound.status).toBe(200)
    expect(await rewound.json()).toMatchObject({ mode: "conversation", checkpointId: checkpoint.id })
    expect((await api(app, `/v1/sessions/${sessionId}/rewind`, {
      method: "POST", body: JSON.stringify({ checkpointId: "missing" }),
    })).status).toBe(404)

    expect((await api(app, `/v1/sessions/${sessionId}/trash`, { method: "POST" })).status).toBe(200)
    const unconfirmed = await api(app, `/v1/sessions/${sessionId}`, { method: "DELETE" })
    expect(unconfirmed.status).toBe(409)
    expect(await unconfirmed.json()).toMatchObject({ error: { code: "DELETE_UNCONFIRMED" } })
    expect((await api(app, `/v1/sessions/${sessionId}/restore`, { method: "POST" })).status).toBe(200)
    expect((await api(app, `/v1/sessions/${sessionId}/restore`, { method: "POST" })).status).toBe(409)
    expect((await api(app, `/v1/sessions/${sessionId}/trash`, { method: "POST" })).status).toBe(200)
    expect((await api(app, `/v1/sessions/${sessionId}?confirm=true`, { method: "DELETE" })).status).toBe(204)
  })
})
