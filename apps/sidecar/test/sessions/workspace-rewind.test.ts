import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, mkdirSync, rmSync, writeFileSync, readFileSync, existsSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Secret } from "@openagent/ai"
import { AgentRunManager } from "../../src/agent/runtime.ts"
import type { AgentExecutionEngine } from "../../src/agent/engine.ts"
import { AgentToolRegistry } from "../../src/agent/tools.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import {
  createWorkspaceSnapshotStore,
  WorkspaceRewindConflict,
} from "../../src/sessions/workspace-snapshots.ts"
import { createSidecarApp } from "../../src/server.ts"
import type { SandboxManager } from "../../src/sandbox/manager.ts"

const TEST_TOKEN = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
const authHeaders = { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" }

const cleanup: Array<() => void> = []

afterEach(() => {
  while (cleanup.length > 0) cleanup.pop()?.()
})

const tempDir = (prefix = "openagent-rewind-"): string => {
  const dir = mkdtempSync(join(tmpdir(), prefix))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

const createStore = (): LifecycleStore => {
  const store = new LifecycleStore(join(tempDir(), "lifecycle.sqlite"))
  cleanup.push(() => store.close())
  return store
}

const writeWorkspace = (root: string, files: Record<string, string>): void => {
  for (const [relative, content] of Object.entries(files)) {
    const target = join(root, ...relative.split("/"))
    mkdirSync(join(target, ".."), { recursive: true })
    writeFileSync(target, content)
  }
}

const readText = (root: string, relative: string): string => readFileSync(join(root, ...relative.split("/")), "utf8")

const api = (app: (request: Request) => Promise<Response>, path: string, init?: RequestInit) =>
  app(new Request(`http://127.0.0.1:12345${path}`, {
    ...init,
    headers: { ...authHeaders, ...(init?.headers ?? {}) },
  }))

describe("018 workspace snapshots and conflict-safe rewind", () => {
  test("captures a turn pair, previews changes, restores files and preserves unrelated user edits", async () => {
    const store = createStore()
    const workspace = tempDir()
    const snapshotsRoot = tempDir("openagent-snapshots-")
    const snapshots = createWorkspaceSnapshotStore({ store, rootDir: snapshotsRoot })
    const session = store.createSession("ws-1")

    writeWorkspace(workspace, { "src/a.txt": "one", "src/b.txt": "two", "keep.txt": "keep" })
    const before = await snapshots.capture({ sessionId: session.id, runId: "run-1", phase: "before", workspaceDir: workspace })
    writeWorkspace(workspace, { "src/a.txt": "changed", "src/new.txt": "added" })
    rmSync(join(workspace, "src", "b.txt"))
    const after = await snapshots.capture({ sessionId: session.id, runId: "run-1", phase: "after", workspaceDir: workspace })
    writeWorkspace(workspace, { "user-notes.txt": "mine" })

    expect(before.files.map((file) => file.path)).toEqual(["keep.txt", "src/a.txt", "src/b.txt"])
    expect(after.files.map((file) => file.path)).toEqual(["keep.txt", "src/a.txt", "src/new.txt"])

    const preview = await snapshots.previewRewind(session.id, workspace)
    expect(preview).toMatchObject({ runId: "run-1", beforeSnapshotId: before.id, afterSnapshotId: after.id, conflict: false })
    expect(preview?.files).toEqual([
      { path: "src/a.txt", action: "write", conflict: false },
      { path: "src/b.txt", action: "write", conflict: false },
      { path: "src/new.txt", action: "remove", conflict: false },
    ])

    const result = await snapshots.rewind(session.id, workspace)
    expect(result.changes.map((file) => file.path)).toEqual(["src/a.txt", "src/b.txt", "src/new.txt"])
    expect(readText(workspace, "src/a.txt")).toBe("one")
    expect(readText(workspace, "src/b.txt")).toBe("two")
    expect(existsSync(join(workspace, "src", "new.txt"))).toBe(false)
    expect(readText(workspace, "keep.txt")).toBe("keep")
    expect(readText(workspace, "user-notes.txt")).toBe("mine")
    expect(store.workspaceSnapshot(result.recoverySnapshotId)?.phase).toBe("recovery")
    expect(store.workspaceSnapshot(result.recoverySnapshotId)?.files.some((file) => file.path === "user-notes.txt")).toBe(true)
  })

  test("detects overlapping user edits, requires confirmation and records a recovery snapshot", async () => {
    const store = createStore()
    const workspace = tempDir()
    const snapshots = createWorkspaceSnapshotStore({ store, rootDir: tempDir("openagent-snapshots-") })
    const session = store.createSession("ws-1")
    writeWorkspace(workspace, { "a.txt": "base" })
    await snapshots.capture({ sessionId: session.id, runId: "run-1", phase: "before", workspaceDir: workspace })
    writeWorkspace(workspace, { "a.txt": "turn edit" })
    await snapshots.capture({ sessionId: session.id, runId: "run-1", phase: "after", workspaceDir: workspace })
    writeWorkspace(workspace, { "a.txt": "user edit" })

    const preview = await snapshots.previewRewind(session.id, workspace)
    expect(preview?.conflict).toBe(true)
    expect(preview?.files).toEqual([{ path: "a.txt", action: "write", conflict: true }])

    let conflict: unknown
    try {
      await snapshots.rewind(session.id, workspace)
    } catch (error) {
      conflict = error
    }
    expect(conflict).toBeInstanceOf(WorkspaceRewindConflict)
    expect((conflict as WorkspaceRewindConflict).files).toEqual([{ path: "a.txt", action: "write", conflict: true }])
    expect(readText(workspace, "a.txt")).toBe("user edit")

    const confirmed = await snapshots.rewind(session.id, workspace, true)
    expect(confirmed.conflictResolved).toBe(true)
    expect(readText(workspace, "a.txt")).toBe("base")
    const recovery = store.workspaceSnapshot(confirmed.recoverySnapshotId)
    expect(recovery?.phase).toBe("recovery")
    expect(recovery?.files.find((file) => file.path === "a.txt")?.size).toBe("user edit".length)
  })

  test("conversation-and-code rewind coordinates confirmation, files and conversation", async () => {
    const store = createStore()
    const workspace = tempDir()
    const snapshotsRoot = tempDir("openagent-snapshots-")
    const workspaceSnapshots = createWorkspaceSnapshotStore({ store, rootDir: snapshotsRoot })
    const session = store.createSession("ws-1")
    store.createRun(session.id, "run-1", { model: "m", provider: "openai" }, [{ role: "user", content: "Turn one" }])
    store.transition("run-1", "queued")
    store.transition("run-1", "running_model")
    const checkpoint = store.saveCheckpoint("run-1", {
      turn: 1, conversation: [{ role: "user", content: "Turn one" }], toolResults: [],
    })
    store.recordMessage("run-1", { role: "assistant", content: "Answer one" })
    store.transition("run-1", "completed", undefined, { turns: 1, durationMs: 2 })

    writeWorkspace(workspace, { "a.txt": "base" })
    await workspaceSnapshots.capture({ sessionId: session.id, runId: "run-2", phase: "before", workspaceDir: workspace })
    writeWorkspace(workspace, { "a.txt": "edited" })
    await workspaceSnapshots.capture({ sessionId: session.id, runId: "run-2", phase: "after", workspaceDir: workspace })
    writeWorkspace(workspace, { "a.txt": "external" })

    const sandbox = { manager: {} as SandboxManager, workspacePath: workspace }
    const manager = new AgentRunManager({
      engine: { id: "fixture", run: async () => ({}) },
      toolRegistry: new AgentToolRegistry(),
      lifecycle: store,
      sandbox,
      workspaceSnapshots,
    })
    const app = createSidecarApp({
      token: TEST_TOKEN,
      lifecycle: store,
      approvalFingerprintKey: new Uint8Array(32).fill(9),
      agentRunManager: manager,
      workspaceSnapshots,
      sandbox,
      resolverOptions: {
        env: { BIFROST_BASE_URL: "https://gateway.invalid/v1" },
        resolveCredential: async () => ({ providerId: "openai", apiKey: Secret.make("sk-fixture") }),
      },
    })

    const conflict = await api(app, `/v1/sessions/${session.id}/rewind`, {
      method: "POST",
      body: JSON.stringify({ checkpointId: checkpoint.id, mode: "conversation-and-code" }),
    })
    expect(conflict.status).toBe(409)
    expect(await conflict.json()).toMatchObject({ error: { code: "REWIND_CONFLICT" } })
    expect(readText(workspace, "a.txt")).toBe("external")
    expect(store.messages(session.id).map((message) => message.content)).toEqual(["Turn one", "Answer one"])

    const rewound = await api(app, `/v1/sessions/${session.id}/rewind`, {
      method: "POST",
      body: JSON.stringify({ checkpointId: checkpoint.id, mode: "conversation-and-code", confirm: true }),
    })
    expect(rewound.status).toBe(200)
    expect(await rewound.json()).toMatchObject({
      mode: "conversation-and-code",
      checkpointId: checkpoint.id,
      workspace: { conflictResolved: true },
    })
    expect(readText(workspace, "a.txt")).toBe("base")
    expect(store.messages(session.id).map((message) => message.content)).toEqual(["Turn one"])
  })

  test("runtime binds the external session id and captures before/after workspace snapshots", async () => {
    const store = createStore()
    const workspace = tempDir()
    const workspaceSnapshots = createWorkspaceSnapshotStore({ store, rootDir: tempDir("openagent-snapshots-") })
    writeWorkspace(workspace, { "a.txt": "base" })
    const calls: Array<string> = []
    const sandboxManager = {
      provisionRun: async (runId: string) => {
        calls.push(`provision:${runId}`)
        return { identity: { containerId: "c1", runId, status: "running" } }
      },
      disposeRun: async (runId: string) => {
        calls.push(`dispose:${runId}`)
      },
      cancelRun: async () => undefined,
    } as unknown as SandboxManager
    const engine: AgentExecutionEngine = {
      id: "fixture",
      run: async (_request, controls) => {
        controls.onExternalSessionId?.("20261218-120000-abc123")
        return {}
      },
    }
    const manager = new AgentRunManager({
      engine,
      toolRegistry: new AgentToolRegistry(),
      lifecycle: store,
      sandbox: { manager: sandboxManager, workspacePath: workspace },
      workspaceSnapshots,
    })
    const app = createSidecarApp({
      token: TEST_TOKEN,
      lifecycle: store,
      approvalFingerprintKey: new Uint8Array(32).fill(5),
      agentRunManager: manager,
      sandbox: { manager: sandboxManager, workspacePath: workspace },
      workspaceSnapshots,
      resolverOptions: {
        env: { BIFROST_BASE_URL: "https://gateway.invalid/v1" },
        resolveCredential: async () => ({ providerId: "openai", apiKey: Secret.make("sk-fixture") }),
      },
    })
    const response = await api(app, "/v1/agent/run", {
      method: "POST",
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "Capture snapshots" }),
    })
    expect(response.status).toBe(200)
    const runId = response.headers.get("x-openagent-run-id") as string
    await response.text()
    const sessions = store.sessions()
    expect(sessions).toHaveLength(1)
    expect(sessions[0]?.freehandSessionId).toBe("20261218-120000-abc123")
    expect(store.workspaceSnapshotPair(sessions[0]!.id)?.before.runId).toBe(runId)
    expect(store.workspaceSnapshotPair(sessions[0]!.id)?.after.runId).toBe(runId)
    expect(calls).toEqual([`provision:${runId}`, `dispose:${runId}`])
  })
})
