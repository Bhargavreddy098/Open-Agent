import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { AI, Secret } from "@openagent/ai"
import { AgentToolRegistry, type HostAgentTool } from "../../src/agent/tools.ts"
import { createToolBridge } from "../../src/harness/freehand/index.ts"
import { createToolchainSecurityPolicy } from "../../src/sandbox/backend.ts"
import { createApprovalGate, permissionPolicy, TOOL_PERMISSION_VERSION, type PendingApprovalSummary, type PermissionRequest } from "../../src/permissions/index.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { createSidecarApp, startSidecarServer, type SidecarServerHandle } from "../../src/server.ts"
import { SYNTHETIC_HOST_SESSION_SECRET } from "../fixtures/freehand.ts"

const TEST_TOKEN = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
const AUTH_HEADERS = {
  Authorization: `Bearer ${TEST_TOKEN}`,
  "Content-Type": "application/json",
}
const resolverOptions = {
  env: { BIFROST_BASE_URL: "https://gateway.invalid/v1" },
  resolveCredential: async () => ({ providerId: "custom", apiKey: Secret.make("sk-test") }),
}

const cleanup: Array<() => Promise<void> | void> = []
const tempDirs: Array<string> = []

afterEach(async () => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) await fn()
  }
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true })
  }
})

const makeTempDir = (label: string): string => {
  const dir = mkdtempSync(join(tmpdir(), `openagent-permissions-${label}-`))
  tempDirs.push(dir)
  return dir
}

const waitFor = async (condition: () => boolean, timeoutMs = 4000): Promise<void> => {
  const deadline = Date.now() + timeoutMs
  while (!condition()) {
    if (Date.now() >= deadline) throw new Error("Timed out waiting for condition")
    await Bun.sleep(5)
  }
}

const sandboxProbeTool = (executed: Array<unknown>): HostAgentTool => ({
  name: "sandbox_probe",
  description: "Test-only sandbox capability probe.",
  capability: { kind: "sandbox" },
  parameters: {
    type: "object",
    properties: { command: { type: "string" } },
    required: ["command"],
    additionalProperties: false,
  },
  parseInput: (raw: unknown) => {
    if (typeof raw !== "object" || raw === null || Array.isArray(raw)) {
      return { ok: false, error: "Input must be a plain JSON object" }
    }
    const value = raw as Record<string, unknown>
    if (typeof value.command !== "string") {
      return { ok: false, error: 'Property "command" must be a string' }
    }
    return { ok: true, value: { command: value.command } }
  },
  execute: async (input: unknown) => {
    executed.push(input)
    return { ok: true }
  },
})

const openAiSseResponse = (chunks: ReadonlyArray<Record<string, unknown>>): Response =>
  new Response(
    [...chunks.map((chunk) => `data: ${JSON.stringify(chunk)}\n\n`), "data: [DONE]\n\n"].join(""),
    { status: 200, headers: { "content-type": "text/event-stream; charset=utf-8" } },
  )

const probeTurnChunks = (command: string): ReadonlyArray<Record<string, unknown>> => [
  {
    id: "turn-1",
    choices: [
      {
        index: 0,
        delta: {
          role: "assistant",
          tool_calls: [
            {
              index: 0,
              id: "call_probe_1",
              type: "function",
              function: { name: "sandbox_probe", arguments: JSON.stringify({ command }) },
            },
          ],
        },
        finish_reason: null,
      },
    ],
  },
  { id: "turn-1b", choices: [{ index: 0, delta: {}, finish_reason: "tool_calls" }] },
]

const probeFinishChunks = (): ReadonlyArray<Record<string, unknown>> => [
  { id: "turn-2", choices: [{ index: 0, delta: { role: "assistant", content: "Probe finished." }, finish_reason: null }] },
  { id: "turn-2b", choices: [{ index: 0, delta: {}, finish_reason: "stop" }] },
]

interface IterationSetup {
  readonly store: LifecycleStore
  readonly sessionId: string
  readonly runId: string
  readonly key: Uint8Array
}

const setupStore = (): IterationSetup => {
  const store = new LifecycleStore(":memory:")
  cleanup.push(() => store.close())
  const session = store.createSession("workspace")
  store.createRun(session.id, "run-1", {}, [])
  return { store, sessionId: session.id, runId: "run-1", key: Buffer.alloc(32, 7) }
}

const sandboxRequest = (setup: IterationSetup, overrides: Partial<PermissionRequest> = {}): PermissionRequest => ({
  workspaceId: "workspace",
  sessionId: setup.sessionId,
  runId: setup.runId,
  toolCallId: "call-1",
  toolName: "sandbox_probe",
  version: TOOL_PERMISSION_VERSION,
  capabilityKind: "sandbox",
  arguments: { command: "echo hello" },
  ...overrides,
})

const approvalEvents = (store: LifecycleStore, sessionId: string) =>
  store.events(sessionId).filter((event) => event.type === "approval-requested")

describe("permission policy and LifecycleStore-bound approval gate", () => {
  test("non-sandbox capabilities are allowed without creating an approval", async () => {
    const setup = setupStore()
    const gate = createApprovalGate({ store: setup.store, fingerprintKey: setup.key })
    const signal = new AbortController().signal
    expect(await gate.authorize(sandboxRequest(setup, { capabilityKind: "host-fixture" }), signal)).toBe("allow")
    expect(await gate.authorize(sandboxRequest(setup, { capabilityKind: "host-network" }), signal)).toBe("allow")
    expect(approvalEvents(setup.store, setup.sessionId)).toHaveLength(0)
  })

  test("creates an HMAC-bound approval, allows once after approval, and refuses replay or mismatched arguments", async () => {
    const setup = setupStore()
    const gate = createApprovalGate({ store: setup.store, fingerprintKey: setup.key, pollIntervalMs: 5 })
    let captured: PendingApprovalSummary | undefined
    const pending = gate.authorize(sandboxRequest(setup), new AbortController().signal, {
      onApprovalRequested: (approval) => {
        captured = approval
      },
    })
    await waitFor(() => captured !== undefined)
    expect(captured?.toolName).toBe("sandbox_probe")
    expect(captured?.riskLevel).toBe("high")
    expect(captured?.actionPreview).toContain("echo hello")
    expect(approvalEvents(setup.store, setup.sessionId)).toHaveLength(1)

    const approvalId = captured?.approvalId ?? ""
    expect(setup.store.approval(approvalId)?.status).toBe("pending")
    setup.store.decideApproval(approvalId, "approved", "local")
    expect(await pending).toBe("allow")

    const binding = {
      workspaceId: "workspace",
      sessionId: setup.sessionId,
      runId: setup.runId,
      toolCallId: "call-1",
      toolName: "sandbox_probe",
      version: TOOL_PERMISSION_VERSION,
    }
    const args = { command: "echo hello" }
    // A one-shot approval cannot authorize the same call twice.
    expect(setup.store.consumeApproval(approvalId, binding, args, setup.key)).toBe(false)
    expect(setup.store.validateApproval(approvalId, binding, args, setup.key)).toBe(false)

    // Canonical argument order is irrelevant, but changed args, tool or version never match.
    const second = setup.store.requestApproval(binding, { command: "echo hello" }, setup.key, "high")
    setup.store.decideApproval(second.id, "approved", "local")
    expect(setup.store.consumeApproval(second.id, binding, { command: "echo changed" }, setup.key)).toBe(false)
    expect(setup.store.consumeApproval(second.id, { ...binding, version: 2 }, args, setup.key)).toBe(false)
    expect(setup.store.consumeApproval(second.id, { ...binding, toolCallId: "call-other" }, args, setup.key)).toBe(false)
    expect(setup.store.validateApproval(second.id, binding, args, setup.key)).toBe(true)
  })

  test("a denied approval denies the tool call", async () => {
    const setup = setupStore()
    const gate = createApprovalGate({ store: setup.store, fingerprintKey: setup.key, pollIntervalMs: 5 })
    let captured: PendingApprovalSummary | undefined
    const pending = gate.authorize(sandboxRequest(setup), new AbortController().signal, {
      onApprovalRequested: (approval) => {
        captured = approval
      },
    })
    await waitFor(() => captured !== undefined)
    setup.store.decideApproval(captured?.approvalId ?? "", "denied", "local")
    expect(await pending).toBe("deny")
  })

  test("an expired approval denies and is recorded as expired", async () => {
    const setup = setupStore()
    let now = 1_000_000
    const gate = createApprovalGate({
      store: setup.store,
      fingerprintKey: setup.key,
      approvalTtlMs: 50,
      pollIntervalMs: 5,
      clock: () => now,
    })
    let captured: PendingApprovalSummary | undefined
    const pending = gate.authorize(sandboxRequest(setup), new AbortController().signal, {
      onApprovalRequested: (approval) => {
        captured = approval
      },
    })
    await waitFor(() => captured !== undefined)
    now += 100
    expect(await pending).toBe("deny")
    expect(setup.store.approval(captured?.approvalId ?? "", now)?.status).toBe("expired")
    expect(setup.store.events(setup.sessionId).some((event) => event.type === "approval-expired")).toBe(true)
  })

  test("aborting the run cancels the pending approval and denies", async () => {
    const setup = setupStore()
    const gate = createApprovalGate({ store: setup.store, fingerprintKey: setup.key, pollIntervalMs: 5 })
    const controller = new AbortController()
    let captured: PendingApprovalSummary | undefined
    const pending = gate.authorize(sandboxRequest(setup), controller.signal, {
      onApprovalRequested: (approval) => {
        captured = approval
      },
    })
    await waitFor(() => captured !== undefined)
    controller.abort()
    expect(await pending).toBe("deny")
    expect(setup.store.approval(captured?.approvalId ?? "")?.status).toBe("cancelled")
    expect(setup.store.events(setup.sessionId).some((event) => event.type === "approval-cancelled")).toBe(true)
  })

  test("a scoped approval allows the exact action until its rule expires and still asks for other actions", async () => {
    const setup = setupStore()
    let now = 5_000_000
    const gate = createApprovalGate({
      store: setup.store,
      fingerprintKey: setup.key,
      pollIntervalMs: 5,
      clock: () => now,
    })
    let first: PendingApprovalSummary | undefined
    const pending = gate.authorize(sandboxRequest(setup), new AbortController().signal, {
      onApprovalRequested: (approval) => {
        first = approval
      },
    })
    await waitFor(() => first !== undefined)
    setup.store.approveScoped(first?.approvalId ?? "", "session", "local", 500, now)
    expect(await pending).toBe("allow")
    const countAfterFirst = approvalEvents(setup.store, setup.sessionId).length

    // Same tool, version and canonical arguments reuse the scoped rule without a new request.
    expect(await gate.authorize(sandboxRequest(setup, { toolCallId: "call-2" }), new AbortController().signal)).toBe("allow")
    expect(approvalEvents(setup.store, setup.sessionId)).toHaveLength(countAfterFirst)

    // A different action is not covered by the rule.
    const controller = new AbortController()
    let second: PendingApprovalSummary | undefined
    const other = gate.authorize(
      sandboxRequest(setup, { toolCallId: "call-3", arguments: { command: "rm -rf build" } }),
      controller.signal,
      {
        onApprovalRequested: (approval) => {
          second = approval
        },
      },
    )
    await waitFor(() => second !== undefined)
    controller.abort()
    expect(await other).toBe("deny")

    // After the rule expiry the original action asks again.
    now += 10_000
    const expiredController = new AbortController()
    let third: PendingApprovalSummary | undefined
    const expired = gate.authorize(sandboxRequest(setup, { toolCallId: "call-4" }), expiredController.signal, {
      onApprovalRequested: (approval) => {
        third = approval
      },
    })
    await waitFor(() => third !== undefined)
    expiredController.abort()
    expect(await expired).toBe("deny")

    // A rule for another tool version never matches.
    expect(setup.store.findApprovalRule({
      workspaceId: "workspace",
      sessionId: setup.sessionId,
      toolName: "sandbox_probe",
      version: TOOL_PERMISSION_VERSION + 1,
      arguments: { command: "echo hello" },
    }, setup.key, now - 10_000)).toBe(false)
  })
})

describe("approval routes carry scope and version", () => {
  test("accepts version and scoped approval decisions and rejects invalid scopes", async () => {
    const setup = setupStore()
    const store = setup.store
    const session = store.createSession("workspace")
    store.createRun(session.id, "run-route", {}, [])
    const app = createSidecarApp({
      token: TEST_TOKEN,
      lifecycle: store,
      approvalFingerprintKey: setup.key,
      agentTools: [sandboxProbeTool([])],
    })

    const createdResponse = await app(new Request("http://127.0.0.1:1/v1/approvals", {
      method: "POST",
      headers: AUTH_HEADERS,
      body: JSON.stringify({
        workspaceId: "workspace",
        sessionId: session.id,
        runId: "run-route",
        toolCallId: "call-route",
        toolName: "sandbox_probe",
        riskLevel: "high",
        version: 2,
        arguments: { command: "echo scoped" },
      }),
    }))
    expect(createdResponse.status).toBe(201)
    const created = await createdResponse.json() as { id: string; version: number }
    expect(created.version).toBe(2)

    const invalidScope = await app(new Request(`http://127.0.0.1:1/v1/approvals/${created.id}/decisions`, {
      method: "POST",
      headers: AUTH_HEADERS,
      body: JSON.stringify({ decision: "approved", scope: "forever" }),
    }))
    expect(invalidScope.status).toBe(400)
    const scopedDeny = await app(new Request(`http://127.0.0.1:1/v1/approvals/${created.id}/decisions`, {
      method: "POST",
      headers: AUTH_HEADERS,
      body: JSON.stringify({ decision: "denied", scope: "session" }),
    }))
    expect(scopedDeny.status).toBe(400)

    const scoped = await app(new Request(`http://127.0.0.1:1/v1/approvals/${created.id}/decisions`, {
      method: "POST",
      headers: AUTH_HEADERS,
      body: JSON.stringify({ decision: "approved", scope: "session" }),
    }))
    expect(scoped.status).toBe(200)
    expect(await scoped.json()).toMatchObject({ status: "approved", version: 2 })
    expect(store.findApprovalRule({
      workspaceId: "workspace",
      sessionId: session.id,
      toolName: "sandbox_probe",
      version: 2,
      arguments: { command: "echo scoped" },
    }, setup.key)).toBe(true)
    expect(store.findApprovalRule({
      workspaceId: "workspace",
      sessionId: session.id,
      toolName: "sandbox_probe",
      version: 1,
      arguments: { command: "echo scoped" },
    }, setup.key)).toBe(false)
  })
})

describe("the Bash tool bridge resolves approval through the LifecycleStore gate", () => {
  test("pending Bash waits for a store decision and a scoped approval covers the exact next command", async () => {
    const setup = setupStore()
    const gate = createApprovalGate({ store: setup.store, fingerprintKey: setup.key, pollIntervalMs: 5 })
    const submitted: Array<ReadonlyArray<string>> = []
    let captured: PendingApprovalSummary | undefined
    const bridge = createToolBridge({
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      runId: setup.runId,
      sandbox: {
        executeInRun: async (_runId, command) => {
          submitted.push(command)
          return { exitCode: 0, stdout: "bridge-ok\n", stderr: "", durationMs: 3, timedOut: false }
        },
        getDefaultPolicy: () => createToolchainSecurityPolicy(),
      },
      requestApproval: async (request) => {
        const decision = await gate.authorize({
          workspaceId: "workspace",
          sessionId: setup.sessionId,
          runId: request.runId,
          toolCallId: "tool_bash",
          toolName: "tool_bash",
          version: TOOL_PERMISSION_VERSION,
          capabilityKind: "sandbox",
          arguments: {
            command: request.command,
            description: request.description,
            timeoutMs: request.timeoutMs,
          },
        }, new AbortController().signal, {
          onApprovalRequested: (approval) => {
            captured = approval
          },
        })
        return decision === "allow" ? "approve" : "deny"
      },
    })
    cleanup.push(() => bridge.close())
    const headers = {
      "Content-Type": "application/json",
      Authorization: `Bearer ${bridge.token}`,
      "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
    }
    const runBash = (command: string) => fetch(`${bridge.url}/openagent/tool/bash`, {
      method: "POST",
      headers,
      body: JSON.stringify({ command, description: "Bridge approval probe" }),
    })

    const firstPromise = runBash("echo scoped-bridge")
    await waitFor(() => captured !== undefined)
    setup.store.approveScoped(captured?.approvalId ?? "", "session", "local")
    const first = await firstPromise
    expect(first.status).toBe(200)
    expect(await first.text()).toContain("bridge-ok")
    expect(submitted).toHaveLength(1)
    expect(submitted[0]).toEqual(["/bin/bash", "-lc", "echo scoped-bridge"])

    // The scoped rule allows the exact same command without a second prompt.
    const before = approvalEvents(setup.store, setup.sessionId).length
    const second = await runBash("echo scoped-bridge")
    expect(second.status).toBe(200)
    expect(approvalEvents(setup.store, setup.sessionId)).toHaveLength(before)
    expect(submitted).toHaveLength(2)
  })
})

describe("sandbox tools in agent run composition require a host approval", () => {
  test("emits approval-requested, executes only after approval, and persists the request", async () => {
    const dataDir = makeTempDir("run-approve")
    const executed: Array<unknown> = []
    let fetchCall = 0
    const mockFetch = Object.assign(
      async (): Promise<Response> => {
        fetchCall += 1
        return openAiSseResponse(fetchCall === 1 ? probeTurnChunks("echo approved") : probeFinishChunks())
      },
      { preconnect: (): void => {} },
    )
    const server = await startSidecarServer({
      token: TEST_TOKEN,
      client: AI.make({ fetch: mockFetch }),
      dataDir,
      resolverOptions,
      agentTools: [sandboxProbeTool(executed)],
    })
    cleanup.push(() => server.close())
    const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: AUTH_HEADERS,
      body: JSON.stringify({
        connectionId: "fixture",
        model: "model",
        prompt: "Run the probe",
        tools: ["sandbox_probe"],
      }),
    })
    expect(response.status).toBe(200)
    const reader = response.body?.getReader()
    if (!reader) throw new Error("Missing run stream")
    const decoder = new TextDecoder()
    let streamed = ""
    let approvalId: string | undefined
    const pump = (async () => {
      while (true) {
        const { value, done } = await reader.read()
        if (done) break
        streamed += decoder.decode(value, { stream: true })
        approvalId ??= /"approvalId":"([^"]+)"/.exec(streamed)?.[1]
      }
    })()

    await waitFor(() => approvalId !== undefined)
    expect(executed).toHaveLength(0)
    expect(streamed).toContain("event: approval-requested")
    expect(streamed).toContain("echo approved")

    const decision = await fetch(
      `http://127.0.0.1:${server.port}/v1/approvals/${approvalId ?? ""}/decisions`,
      { method: "POST", headers: AUTH_HEADERS, body: JSON.stringify({ decision: "approved" }) },
    )
    expect(decision.status).toBe(200)
    await pump

    expect(executed).toEqual([{ command: "echo approved" }])
    const toolResultLine = streamed.split(/\r?\n\r?\n/)
      .find((block) => block.includes("event: tool-result"))
    expect(toolResultLine).toBeDefined()
    expect(toolResultLine).toContain('"isError":false')
    expect(streamed).toContain("event: run-finish")
    expect(streamed).toContain('"status":"completed"')
  })

  test("a denied approval prevents execution and returns an error tool result", async () => {
    const dataDir = makeTempDir("run-deny")
    const executed: Array<unknown> = []
    let fetchCall = 0
    const mockFetch = Object.assign(
      async (): Promise<Response> => {
        fetchCall += 1
        return openAiSseResponse(fetchCall === 1 ? probeTurnChunks("echo denied") : probeFinishChunks())
      },
      { preconnect: (): void => {} },
    )
    const server = await startSidecarServer({
      token: TEST_TOKEN,
      client: AI.make({ fetch: mockFetch }),
      dataDir,
      resolverOptions,
      agentTools: [sandboxProbeTool(executed)],
    })
    cleanup.push(() => server.close())
    const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: AUTH_HEADERS,
      body: JSON.stringify({
        connectionId: "fixture",
        model: "model",
        prompt: "Run the probe",
        tools: ["sandbox_probe"],
      }),
    })
    const reader = response.body?.getReader()
    if (!reader) throw new Error("Missing run stream")
    const decoder = new TextDecoder()
    let streamed = ""
    let approvalId: string | undefined
    const pump = (async () => {
      while (true) {
        const { value, done } = await reader.read()
        if (done) break
        streamed += decoder.decode(value, { stream: true })
        approvalId ??= /"approvalId":"([^"]+)"/.exec(streamed)?.[1]
      }
    })()
    await waitFor(() => approvalId !== undefined)
    const decision = await fetch(
      `http://127.0.0.1:${server.port}/v1/approvals/${approvalId ?? ""}/decisions`,
      { method: "POST", headers: AUTH_HEADERS, body: JSON.stringify({ decision: "denied" }) },
    )
    expect(decision.status).toBe(200)
    await pump
    expect(executed).toHaveLength(0)
    expect(streamed).toContain("was not approved")
    const approval = await fetch(
      `http://127.0.0.1:${server.port}/v1/approvals/${approvalId ?? ""}`,
      { headers: AUTH_HEADERS },
    )
    expect(await approval.json()).toMatchObject({ status: "denied" })
  })

  test("cancelling the run cancels its pending approval", async () => {
    const dataDir = makeTempDir("run-cancel")
    const executed: Array<unknown> = []
    let fetchCall = 0
    const mockFetch = Object.assign(
      async (): Promise<Response> => {
        fetchCall += 1
        return openAiSseResponse(fetchCall === 1 ? probeTurnChunks("echo cancelled") : probeFinishChunks())
      },
      { preconnect: (): void => {} },
    )
    const server: SidecarServerHandle = await startSidecarServer({
      token: TEST_TOKEN,
      client: AI.make({ fetch: mockFetch }),
      dataDir,
      resolverOptions,
      agentTools: [sandboxProbeTool(executed)],
    })
    cleanup.push(() => server.close())
    const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: AUTH_HEADERS,
      body: JSON.stringify({
        connectionId: "fixture",
        model: "model",
        prompt: "Run the probe",
        tools: ["sandbox_probe"],
      }),
    })
    const runId = response.headers.get("x-openagent-run-id")
    if (!runId) throw new Error("Missing run id")
    const reader = response.body?.getReader()
    if (!reader) throw new Error("Missing run stream")
    const decoder = new TextDecoder()
    let streamed = ""
    let approvalId: string | undefined
    const pump = (async () => {
      while (true) {
        const { value, done } = await reader.read()
        if (done) break
        streamed += decoder.decode(value, { stream: true })
        approvalId ??= /"approvalId":"([^"]+)"/.exec(streamed)?.[1]
      }
    })()
    await waitFor(() => approvalId !== undefined)
    const cancelled = await fetch(
      `http://127.0.0.1:${server.port}/v1/agent/runs/${runId}/cancel`,
      { method: "POST", headers: AUTH_HEADERS, body: "{}" },
    )
    expect(cancelled.status).toBe(200)
    await pump
    expect(executed).toHaveLength(0)
    const approval = await fetch(
      `http://127.0.0.1:${server.port}/v1/approvals/${approvalId ?? ""}`,
      { headers: AUTH_HEADERS },
    )
    expect(await approval.json()).toMatchObject({ status: "cancelled" })
    expect(streamed).toContain('"status":"cancelled"')
  })

  test("host-mcp capability requires high-risk host approval", () => {
    expect(permissionPolicy.requiresApproval("host-mcp")).toBe(true)
    expect(permissionPolicy.requiresApproval("host-network")).toBe(false)
    expect(permissionPolicy.classifyRisk("host-mcp")).toBe("high")
    expect(permissionPolicy.describeAction("mcp_call_tool", { server: "fixture", tool: "echo" }))
      .toContain("mcp_call_tool")
  })
})
