import { describe, expect, test } from "bun:test"
import { createSidecarApp } from "../../src/server.ts"
import {
  handleWorkspaceApplyRoutes,
  type WorkspaceApplyDiff,
  type WorkspaceApplyService,
} from "../../src/workspace/apply.ts"

const token = "e".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }
const digest = `sha256:${"a".repeat(64)}`

const diff: WorkspaceApplyDiff = {
  runId: "run-1",
  digest,
  files: [{ path: "src/app.ts", kind: "modified", size: 12, sha256: "b".repeat(64) }],
}

const cors = { "Access-Control-Allow-Origin": "*" }

describe("6.3 approve-changes apply", () => {
  test("fails closed without service or approval and validates run ids/digests", async () => {
    const unavailable = createSidecarApp({ token })
    const noService = await unavailable(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes", { headers }))
    expect(noService.status).toBe(404)
    const closed = await handleWorkspaceApplyRoutes(
      new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes", { headers }),
      new URL("http://127.0.0.1/v1/runs/run-1/workspace/changes"),
      cors,
      {},
    )
    expect(closed?.status).toBe(503)

    const service: WorkspaceApplyService = {
      inspectWorkingCopyDiff: async () => diff,
      applyApprovedWorkingCopyChanges: async () => diff.files,
    }
    const app = createSidecarApp({
      token,
      workspaceApply: { service },
    })
    const inspected = await app(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes", { headers }))
    expect(inspected.status).toBe(200)
    expect(await inspected.json()).toEqual({ diff })
    const denied = await app(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
      method: "POST", headers, body: JSON.stringify({ diffDigest: digest }),
    }))
    expect(denied.status).toBe(403)
    expect(await denied.json()).toMatchObject({ error: { code: "WORKSPACE_APPLY_APPROVAL_REQUIRED" } })

    const badRun = await app(new Request("http://127.0.0.1/v1/runs/bad%20id/workspace/changes", { headers }))
    expect(badRun.status).toBe(400)
    const badDigest = await app(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
      method: "POST", headers, body: JSON.stringify({ diffDigest: "sha256:short" }),
    }))
    expect(badDigest.status).toBe(400)
  })

  test("applies only when reviewed digest matches and approval allows", async () => {
    let current: WorkspaceApplyDiff = diff
    const applied: Array<{ runId: string; diffDigest: string }> = []
    let allow = true
    const service: WorkspaceApplyService = {
      inspectWorkingCopyDiff: async () => current,
      applyApprovedWorkingCopyChanges: async (runId, approval) => {
        applied.push({ runId, diffDigest: approval.diffDigest })
        return [{ path: "src/app.ts", kind: "modified", size: 12, sha256: "c".repeat(64) }]
      },
    }
    let seenFiles = 0
    const app = createSidecarApp({
      token,
      workspaceApply: {
        service,
        authorize: (request) => {
          seenFiles = request.files.length
          return allow
        },
      },
    })
    const stale = await app(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
      method: "POST", headers, body: JSON.stringify({ diffDigest: `sha256:${"f".repeat(64)}` }),
    }))
    expect(stale.status).toBe(409)
    expect(applied).toHaveLength(0)

    allow = false
    const denied = await app(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
      method: "POST", headers, body: JSON.stringify({ diffDigest: digest }),
    }))
    expect(denied.status).toBe(403)
    expect(seenFiles).toBe(1)
    expect(applied).toHaveLength(0)

    allow = true
    const ok = await app(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
      method: "POST", headers, body: JSON.stringify({ diffDigest: digest }),
    }))
    expect(ok.status).toBe(200)
    expect(await ok.json()).toEqual({
      diffDigest: digest,
      applied: [{ path: "src/app.ts", kind: "modified", size: 12, sha256: "c".repeat(64) }],
    })
    expect(applied).toEqual([{ runId: "run-1", diffDigest: digest }])

    current = { ...diff, digest: `sha256:${"9".repeat(64)}` }
    const changed = await app(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
      method: "POST", headers, body: JSON.stringify({ diffDigest: digest }),
    }))
    expect(changed.status).toBe(409)
    expect(await changed.json()).toMatchObject({ error: { code: "WORKSPACE_APPLY_CONFLICT" } })
  })

  test("maps sandbox failures without leaking raw errors", async () => {
    const failing = (error: { code?: string; message?: string }): WorkspaceApplyService => ({
      inspectWorkingCopyDiff: async () => diff,
      applyApprovedWorkingCopyChanges: async () => { throw error },
    })
    const notFound = await handleWorkspaceApplyRoutes(
      new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
        method: "POST", body: JSON.stringify({ diffDigest: digest }),
      }),
      new URL("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply"),
      cors,
      { service: failing({ code: "CONTAINER_NOT_FOUND", message: "raw" }), authorize: () => true },
    )
    expect(notFound?.status).toBe(404)
    const conflict = await handleWorkspaceApplyRoutes(
      new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
        method: "POST", body: JSON.stringify({ diffDigest: digest }),
      }),
      new URL("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply"),
      cors,
      { service: failing({ code: "POLICY_VIOLATION", message: "host path" }), authorize: () => true },
    )
    expect(conflict?.status).toBe(409)
    expect(JSON.stringify(await conflict?.json())).not.toContain("host path")
    const unknown = await handleWorkspaceApplyRoutes(
      new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
        method: "POST", body: JSON.stringify({ diffDigest: digest }),
      }),
      new URL("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply"),
      cors,
      { service: failing({ code: "DISPOSED", message: "secret detail" }), authorize: () => true },
    )
    expect(unknown?.status).toBe(502)
    const malformed = await handleWorkspaceApplyRoutes(
      new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes", {}),
      new URL("http://127.0.0.1/v1/runs/run-1/workspace/changes"),
      cors,
      {
        service: {
          inspectWorkingCopyDiff: async () => ({ ...diff, digest: "nope" }),
          applyApprovedWorkingCopyChanges: async () => [],
        },
      },
    )
    expect(malformed?.status).toBe(502)
  })
})

describe("6.3 approve-changes apply sandbox wiring", () => {
  test("uses the sandbox manager as default service while authorization stays explicit", async () => {
    const calls: Array<string> = []
    const fakeManager = {
      inspectWorkingCopyDiff: async (runId: string) => {
        calls.push(`inspect:${runId}`)
        return diff
      },
      applyApprovedWorkingCopyChanges: async (runId: string, approval: { diffDigest: string }) => {
        calls.push(`apply:${runId}:${approval.diffDigest}`)
        return diff.files
      },
    }
    const deniedApp = createSidecarApp({
      token,
      sandbox: { manager: fakeManager as never, workspacePath: "/tmp" },
    })
    const inspected = await deniedApp(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes", { headers }))
    expect(inspected.status).toBe(200)
    expect(await inspected.json()).toEqual({ diff })
    const denied = await deniedApp(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
      method: "POST", headers, body: JSON.stringify({ diffDigest: digest }),
    }))
    expect(denied.status).toBe(403)
    expect(calls.some((call) => call.startsWith("apply:"))).toBe(false)

    const approvedApp = createSidecarApp({
      token,
      sandbox: { manager: fakeManager as never, workspacePath: "/tmp" },
      workspaceApply: { authorize: () => true },
    })
    const approved = await approvedApp(new Request("http://127.0.0.1/v1/runs/run-1/workspace/changes/apply", {
      method: "POST", headers, body: JSON.stringify({ diffDigest: digest }),
    }))
    expect(approved.status).toBe(200)
    expect(await approved.json()).toEqual({
      diffDigest: digest,
      applied: [{ path: "src/app.ts", kind: "modified", size: 12, sha256: "b".repeat(64) }],
    })
    expect(calls).toContain(`apply:run-1:${digest}`)
  })
})
