import { Database } from "bun:sqlite"
import { expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { LifecycleStore } from "../../src/sessions/store.ts"

test("restart reconciles an unfinished run and recovery returns context only", () => {
  const directory = mkdtempSync(join(tmpdir(), "openagent-lifecycle-"))
  const path = join(directory, "lifecycle.sqlite")
  let store = new LifecycleStore(path)
  try {
    const session = store.createSession("workspace")
    store.createRun(session.id, "run", { model: "test" }, [{ role: "user", content: "hello" }])
    store.saveDraft(session.id, "unfinished")
    const checkpoint = store.saveCheckpoint("run", { turn: 0, conversation: [], toolResults: [] })
    store.close()
    store = new LifecycleStore(path)
    expect(store.reconcile()).toBe(1)
    expect(store.reconcile()).toBe(0)
    expect(store.session(session.id)?.draft).toBe("unfinished")
    expect(store.messages(session.id)).toHaveLength(1)
    expect(store.recover("run", checkpoint.id)).toMatchObject({ recovered: true, checkpoint })
    expect(store.run("run")?.status).toBe("interrupted")
    expect(store.events(session.id).map(event => event.type)).toEqual([
      "session-start", "run-record-created", "session-update", "checkpoint-created",
      "run-interrupted", "run-recovery-attempt", "run-recovered",
    ])
    expect(store.deleteSession(session.id)).toBe(true)
    expect(store.run("run")).toBeNull()
    expect(store.events(session.id)).toEqual([])
  } finally {
    store.close()
    rmSync(directory, { recursive: true, force: true })
  }
})

test("recovery rejects a checkpoint owned by another run", () => {
  const store = new LifecycleStore(":memory:")
  try {
    const session = store.createSession("workspace")
    store.createRun(session.id, "first", {}, [])
    store.createRun(session.id, "second", {}, [])
    const checkpoint = store.saveCheckpoint("first", { turn: 0, conversation: [], toolResults: [] })
    store.reconcile()
    expect(store.recover("second", checkpoint.id)).toMatchObject({
      recovered: false, reason: "CHECKPOINT_NOT_FOUND",
    })
    expect(store.run("second")?.status).toBe("interrupted")
  } finally {
    store.close()
  }
})
test("replay cursors are session-scoped and see subsequent commits", () => {
  const store = new LifecycleStore(":memory:")
  try {
    const first = store.createSession("workspace")
    const second = store.createSession("workspace")
    const [start] = store.events(first.id)
    if (!start) throw new Error("Missing session event")
    expect(store.cursor(second.id, start.eventId)).toBeNull()
    expect(store.cursor(first.id, start.eventId)).toBe(start.position)
    store.saveDraft(first.id, "new draft")
    expect(store.events(first.id, start.position).map(event => event.type)).toEqual(["session-update"])
  } finally {
    store.close()
  }
})
test("approval decisions are idempotent and bind the full validated arguments", () => {
  const store = new LifecycleStore(":memory:")
  try {
    const session = store.createSession("workspace")
    store.createRun(session.id, "run", {}, [])
    const binding = {
      workspaceId: "workspace", sessionId: session.id, runId: "run",
      toolCallId: "call", toolName: "fixture",
    }
    const key = Buffer.alloc(32, 1)
    const approval = store.requestApproval(binding, { nested: { b: "sensitive", a: 1 } }, key, "high", 200)
    expect(approval.sanitizedInput).toEqual({})
    store.decideApproval(approval.id, "approved", "local", 100)
    store.decideApproval(approval.id, "approved", "local", 101)
    expect(() => store.decideApproval(approval.id, "denied", "local", 102)).toThrow()
    expect(store.validateApproval(approval.id, binding, { nested: { a: 1, b: "sensitive" } }, key, 103)).toBe(true)
    expect(store.validateApproval(approval.id, binding, { nested: { a: 1, b: "changed" } }, key, 103)).toBe(false)
    expect(store.validateApproval(approval.id, { ...binding, toolName: "other" }, { nested: { b: "sensitive", a: 1 } }, key, 103)).toBe(false)
    expect(store.validateApproval(approval.id, binding, { nested: { b: "sensitive", a: 1 } }, key, 200)).toBe(false)
    const events = store.events(session.id)
    expect(events.filter(event => event.type === "approval-granted")).toHaveLength(1)
    expect(JSON.stringify(events)).not.toContain("sensitive")
  } finally {
    store.close()
  }
})

test("a corrupt or incompatible checkpoint cannot recover a run", () => {
  const directory = mkdtempSync(join(tmpdir(), "openagent-invalid-checkpoint-"))
  const path = join(directory, "lifecycle.sqlite")
  const store = new LifecycleStore(path)
  try {
    const session = store.createSession("workspace")
    store.createRun(session.id, "run", {}, [])
    const checkpoint = store.saveCheckpoint("run", { turn: 0, conversation: [], toolResults: [] })
    const writer = new Database(path)
    try {
      writer.run("UPDATE checkpoints SET payload='{}' WHERE id=?", [checkpoint.id])
      store.reconcile()
      expect(store.recover("run", checkpoint.id)).toMatchObject({ reason: "CHECKPOINT_INVALID" })
      writer.run("UPDATE checkpoints SET schema_version=2 WHERE id=?", [checkpoint.id])
      expect(store.recover("run", checkpoint.id)).toMatchObject({ reason: "CHECKPOINT_INCOMPATIBLE" })
      expect(store.run("run")?.status).toBe("interrupted")
    } finally {
      writer.close()
    }
  } finally {
    store.close()
    rmSync(directory, { recursive: true, force: true })
  }
})

test("terminal transitions persist summaries and reject replacement by interruption", () => {
  const store = new LifecycleStore(":memory:")
  try {
    const session = store.createSession("workspace")
    store.createRun(session.id, "run", {}, [])
    expect(store.transition("run", "running_model")).toBe(true)
    expect(store.transition("run", "completed", undefined, { turns: 1, durationMs: 5 })).toBe(true)
    expect(store.transition("run", "interrupted")).toBe(false)
    expect(store.run("run")?.result).toMatchObject({ turns: 1, durationMs: 5 })
  } finally {
    store.close()
  }
})

test("expired and cancelled approvals produce exactly one resolution event", () => {
  const store = new LifecycleStore(":memory:")
  try {
    const session = store.createSession("workspace")
    store.createRun(session.id, "run", {}, [])
    const binding = { workspaceId: "workspace", sessionId: session.id, runId: "run", toolCallId: "call", toolName: "fixture" }
    const key = Buffer.alloc(32, 2)
    const due = store.requestApproval(binding, {}, key, "low", 200)
    expect(() => store.decideApproval(due.id, "approved", "local", 200)).toThrow()
    expect(store.approval(due.id, 201)?.status).toBe("expired")
    store.expireApprovals(201)
    const second = store.requestApproval({ ...binding, toolCallId: "call-2" }, {}, key, "low")
    expect(store.decideApproval(second.id, "cancelled", "local", 205)?.status).toBe("cancelled")
    expect(store.decideApproval(second.id, "cancelled", "local", 206)?.status).toBe("cancelled")
    expect(store.events(session.id).filter(event => ["approval-expired", "approval-cancelled"].includes(event.type))
      .map(event => event.type)).toEqual(["approval-expired", "approval-cancelled"])
  } finally {
    store.close()
  }
})

test("recognized credentials are redacted from drafts, conversation and checkpoint text", () => {
  const store = new LifecycleStore(":memory:")
  try {
    const session = store.createSession("workspace")
    const content = "apiKey=fixture-opaque-value Bearer fixture-token"
    store.createRun(session.id, "run", {}, [{ role: "user", content }])
    store.saveDraft(session.id, content)
    const checkpoint = store.saveCheckpoint("run", { turn: 0, conversation: [{ role: "user", content }], toolResults: [] })
    for (const value of [store.session(session.id)?.draft, store.messages(session.id)[0]?.content,
      checkpoint.state.conversation[0]?.content]) {
      expect(value).toBe("apiKey=[redacted] Bearer [redacted]")
    }
    expect(JSON.stringify(store.events(session.id))).not.toContain("fixture-token")
  } finally {
    store.close()
  }
})
