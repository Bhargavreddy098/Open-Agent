import { afterEach, describe, expect, test } from "bun:test"
import { createHash } from "node:crypto"
import { mkdtempSync, readFileSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { Message, Secret } from "@openagent/ai"
import { bifrost } from "@openagent/ai/providers"
import type {
  AgentExecutionControls,
  AgentExecutionRequest,
} from "../../src/agent/engine.ts"
import { AgentRunManager } from "../../src/agent/runtime.ts"
import { AgentToolRegistry } from "../../src/agent/tools.ts"
import {
  FreehandEngineError,
  createFreehandExecutionEngine,
  createInferenceBridge,
  type BridgeStartupRuntime,
  type FreehandExecutionEngineOptions,
  type InstallationManifestV1,
  type InferenceBridgeHandle,
  type WorkerConfig,
  type WorkerConfigInput,
  type WorkerDependencies,
  type WorkerLeaseStore,
} from "../../src/harness/freehand/index.ts"
import { createToolchainSecurityPolicy } from "../../src/sandbox/backend.ts"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { createEngineFakeWorker, type EngineFakeWorker, type EngineFakeWorkerControl } from "../fixtures/freehand-engine-worker.ts"
import { startMockBifrostServer, type MockBifrostServer } from "../fixtures/freehand-bifrost.ts"
import {
  SYNTHETIC_HOST_SESSION_SECRET,
  SYNTHETIC_PROVIDER_SECRETS,
} from "../fixtures/freehand.ts"

const REPO_ROOT = resolve(import.meta.dir, "../../../..")
const TEST_TOKEN = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
const authHeaders = {
  Authorization: `Bearer ${TEST_TOKEN}`,
  "Content-Type": "application/json",
}
const PINNED_MODEL = "gpt-6.1-sol"

const sha256Hex = (value: string): string => createHash("sha256").update(value).digest("hex")

const manifest: InstallationManifestV1 = {
  schemaVersion: 1,
  upstreamCommit: "67a968330f376e5b3791e2778caf27cd908c5781",
  freehandVersion: "0.1.5",
  workerSha256: "a".repeat(64),
  requirementsSha256: "b".repeat(64),
  executables: {
    wsl: { path: "C:\\Windows\\System32\\wsl.exe", sha256: "c".repeat(64) },
    taskkill: { path: "C:\\Windows\\System32\\taskkill.exe", sha256: "d".repeat(64) },
    leaseInterpreter: { path: "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", sha256: "e".repeat(64) },
    linuxInterpreter: { path: "/home/openagent/freehand-venv/bin/python", sha256: "f".repeat(64) },
    freehandEntry: { path: "/home/openagent/freehand-venv/bin/freehand", sha256: "a".repeat(64) },
  },
  files: {
    "C:\\ProgramData\\OpenAgent\\freehand\\worker_lease.ps1": "b".repeat(64),
    "/opt/openagent/freehand/worker.py": "a".repeat(64),
    "/opt/openagent/freehand/tool_bridge.py": "c".repeat(64),
    "/opt/openagent/freehand/context_bridge.py": "d".repeat(64),
    "/opt/openagent/freehand/session_extensions.py": "e".repeat(64),
    "/opt/openagent/freehand/requirements.lock.txt": "b".repeat(64),
  },
}
const manifestJson = JSON.stringify(manifest)
const manifestSha256 = sha256Hex(manifestJson)

interface ParsedSseEvent {
  readonly event: string
  readonly data: Record<string, unknown>
}

const parseSseText = (raw: string): ReadonlyArray<ParsedSseEvent> =>
  raw
    .split(/\r?\n\r?\n/)
    .map((block) => block.trim())
    .filter((block) => block.length > 0)
    .map((block) => {
      let event = "message"
      const dataLines: Array<string> = []
      for (const line of block.split(/\r?\n/)) {
        if (line.startsWith("event:")) event = line.slice("event:".length).trim()
        else if (line.startsWith("data:")) dataLines.push(line.slice("data:".length).trim())
      }
      const dataText = dataLines.join("\n")
      return { event, data: dataText.length > 0 ? (JSON.parse(dataText) as Record<string, unknown>) : {} }
    })

const createLeaseStore = (): WorkerLeaseStore => {
  const held = new Set<string>()
  return {
    acquire: async (homeKey) => {
      if (held.has(homeKey)) {
        return { acquired: false, reason: "Active exclusive OS lease held by another owner" }
      }
      held.add(homeKey)
      return {
        acquired: true,
        owner: { pid: 70001, birthTime: "2026-12-14T10:00:00.000Z" },
        release: async () => {
          held.delete(homeKey)
        },
      }
    },
    readRecovery: async () => null,
    writeRecovery: async () => undefined,
    deleteRecovery: async () => undefined,
    inspectProcess: async () => null,
    terminateLinuxGroup: async () => undefined,
    terminateWindowsTree: async () => undefined,
  }
}

interface AdapterHarness {
  readonly engine: ReturnType<typeof createFreehandExecutionEngine>
  readonly workers: Array<EngineFakeWorker>
  readonly spawnedConfigs: Array<WorkerConfig>
  readonly credentialLookups: Array<{ readonly connectionId: string; readonly model: string }>
  readonly bridge: () => InferenceBridgeHandle | undefined
  readonly options: FreehandExecutionEngineOptions
}

interface HarnessScripts {
  readonly onPrompt: (control: EngineFakeWorkerControl) => Promise<void> | void
  readonly workerConfig?: Partial<Omit<WorkerConfigInput, "connectionId" | "pinnedModel" | "handshakeOnly">>
}

const cleanup: Array<() => Promise<void> | void> = []

afterEach(async () => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) await fn()
  }
})

const createMockBifrost = (options?: Parameters<typeof startMockBifrostServer>[0]): MockBifrostServer => {
  const mock = startMockBifrostServer(options)
  cleanup.push(() => mock.close())
  return mock
}

const createHarness = (
  mock: MockBifrostServer,
  scripts: HarnessScripts,
  bridgeRunId = "bridge-run-1",
): AdapterHarness => {
  const workers: Array<EngineFakeWorker> = []
  const spawnedConfigs: Array<WorkerConfig> = []
  const credentialLookups: Array<{ readonly connectionId: string; readonly model: string }> = []
  let bridgeRef: InferenceBridgeHandle | undefined
  let nextPid = 61000
  const leaseStore = createLeaseStore()

  const workerConfig: Omit<WorkerConfigInput, "connectionId" | "pinnedModel" | "handshakeOnly"> = {
    manifest,
    trustedManifestPinSha256: manifestSha256,
    distro: "Ubuntu",
    user: "openagent",
    dataRoot: {
      windows: "C:\\Users\\tester\\AppData\\Local\\OpenAgent\\sidecar-data",
      linux: "/home/openagent/.local/share/openagent-freehand",
    },
    homeId: "worker-home-01",
    cwd: "/home/openagent/fixtures/empty-cwd",
    ...scripts.workerConfig,
  }

  const deps: WorkerDependencies = {
    baseEnv: { SYSTEMROOT: "C:\\Windows" },
    loadTrustedManifest: async () => ({ manifest, manifestJson, manifestSha256 }),
    verifyFilesystemAndOwnership: async () => undefined,
    verifyInstallationArtifacts: async () => undefined,
    leaseStore,
    spawnWorkerProcess: (spec) => {
      spawnedConfigs.push(spec.config)
      const worker = createEngineFakeWorker({
        pid: nextPid++,
        sessionId: `freehand-session-${workers.length + 1}`,
        onPrompt: scripts.onPrompt,
      })
      workers.push(worker)
      return worker.process
    },
    setupBridge: async (config, generation, toolBridge): Promise<BridgeStartupRuntime> => {
      const bridge = createInferenceBridge({
        hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
        trustedBifrostBaseUrl: mock.baseUrl,
        resolveCredential: async (connectionId, model) => {
          credentialLookups.push({ connectionId, model })
          return { providerId: "openai", apiKey: Secret.make(SYNTHETIC_PROVIDER_SECRETS.openai) }
        },
        snapshot: {
          pricingVersion: "2026-12-14-v1",
          providerId: "openai",
          pinnedModel: PINNED_MODEL,
          contextWindow: 8_000,
          maxOutputTokens: 1_000,
          inputRate: 2_000_000,
          outputRate: 10_000_000,
        },
        ceilings: { requests: 10, tokens: 100_000, cost: 1_000_000 },
        connectionId: config.connectionId as string,
        pinnedModel: config.pinnedModel as string,
        generation,
        runId: bridgeRunId,
      })
      bridgeRef = bridge
      return {
        relayOrigin: bridge.url,
        workerGrant: bridge.grant.bearerToken,
        bridge,
        ...(toolBridge !== undefined
          ? { toolBridgeUrl: `${toolBridge.url}/openagent/tool` }
          : {}),
        onWorkerReady: () => bridge.activateRun(bridgeRunId),
        onOutOfBandAbort: () => bridge.abortActiveTurn("GRANT_REVOKED"),
        revokeAndClose: async () => {
          bridge.revoke("GRANT_REVOKED")
          await bridge.close()
        },
      }
    },
  }

  const options: FreehandExecutionEngineOptions = {
    workerConfig,
    resolveBinding: () => ({ connectionId: "conn-fixture", pinnedModel: PINNED_MODEL }),
    workerDependencies: deps,
  }
  return {
    engine: createFreehandExecutionEngine(options),
    workers,
    spawnedConfigs,
    credentialLookups,
    bridge: () => bridgeRef,
    options,
  }
}

/**
 * Minimal stand-in for a Freehand worker's chat turn: posts the pinned model
 * through the loopback bridge grant and translates SSE content deltas into
 * ACP session/update notifications.
 */
const bridgePromptScript = async (control: EngineFakeWorkerControl): Promise<void> => {
  const startup = control.startupRecord
  const relayOrigin = String(startup.relayOrigin)
  const grant = String(startup.workerGrant)
  const pinnedModel = String(startup.pinnedModel)
  const promptText = control.prompt
    .map((block) => (typeof block.text === "string" ? block.text : ""))
    .join("\n")

  let response: Response
  try {
    response = await fetch(`${relayOrigin}/chat/completions`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${grant}`,
        "x-openagent-session": SYNTHETIC_HOST_SESSION_SECRET,
      },
      body: JSON.stringify({
        model: pinnedModel,
        stream: true,
        messages: [{ role: "user", content: promptText }],
      }),
      signal: control.signal,
    })
  } catch {
    return
  }
  if (!response.ok || response.body === null) {
    control.replyPrompt({ stopReason: "end_turn" })
    return
  }

  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ""
  try {
    for (;;) {
      const chunk = await reader.read()
      if (chunk.done) break
      buffer += decoder.decode(chunk.value, { stream: true })
      let separator = buffer.indexOf("\n\n")
      while (separator >= 0) {
        const frame = buffer.slice(0, separator)
        buffer = buffer.slice(separator + 2)
        separator = buffer.indexOf("\n\n")
        for (const line of frame.split("\n")) {
          if (!line.startsWith("data:")) continue
          const payload = line.slice("data:".length).trim()
          if (payload.length === 0 || payload === "[DONE]") continue
          let parsed: { choices?: Array<{ delta?: { content?: unknown; reasoning_content?: unknown } }> }
          try {
            parsed = JSON.parse(payload) as typeof parsed
          } catch {
            continue
          }
          const delta = parsed.choices?.[0]?.delta
          if (typeof delta?.reasoning_content === "string" && delta.reasoning_content.length > 0) {
            control.sendUpdate({
              sessionUpdate: "agent_thought_chunk",
              content: { type: "text", text: delta.reasoning_content },
            })
          }
          if (typeof delta?.content === "string" && delta.content.length > 0) {
            control.sendUpdate({
              sessionUpdate: "agent_message_chunk",
              content: { type: "text", text: delta.content },
            })
          }
        }
      }
    }
  } catch {
    return
  } finally {
    reader.releaseLock()
  }
  control.replyPrompt({ stopReason: "end_turn" })
}

const modelForTest = () =>
  bifrost({ baseURL: "https://gateway.invalid/v1", apiKey: Secret.make("sk-fixture") }).model(
    `openai/${PINNED_MODEL}`,
  )

const createRunManager = (engine: ReturnType<typeof createFreehandExecutionEngine>) => {
  const dataDir = mkdtempSync(join(tmpdir(), "openagent-freehand-adapter-"))
  cleanup.push(() => rmSync(dataDir, { recursive: true, force: true }))
  const lifecycle = new LifecycleStore(join(dataDir, "lifecycle.sqlite"))
  cleanup.push(() => lifecycle.close())
  const toolRegistry = new AgentToolRegistry()
  const manager = new AgentRunManager({ engine, toolRegistry, lifecycle })
  const app = createSidecarApp({
    token: TEST_TOKEN,
    lifecycle,
    agentRunManager: manager,
    resolverOptions: {
      env: { BIFROST_BASE_URL: "https://gateway.invalid/v1" },
      resolveCredential: async () => ({ providerId: "openai", apiKey: Secret.make("sk-fixture") }),
    },
  })
  return { app, lifecycle }
}

describe("015B Freehand execution engine adapter", () => {
  test("runs a text-only prompt through the bridge and emits the desktop SSE contract once", async () => {
    const mock = createMockBifrost()
    const harness = createHarness(mock, { onPrompt: bridgePromptScript })
    const { app, lifecycle } = createRunManager(harness.engine)

    const response = await app(
      new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          connectionId: "conn-fixture",
          model: PINNED_MODEL,
          prompt: "Say hello",
          system: "Be brief.",
        }),
      }),
    )
    expect(response.status).toBe(200)
    const runId = response.headers.get("x-openagent-run-id") as string
    const events = parseSseText(await response.text())

    expect(events.map((event) => event.event)).toEqual([
      "run-start",
      "turn-start",
      "text-start",
      "text-delta",
      "text-delta",
      "text-end",
      "turn-finish",
      "run-finish",
    ])
    expect(events.filter((event) => event.event === "run-finish")).toHaveLength(1)
    expect(events.find((event) => event.event === "run-finish")?.data).toMatchObject({
      type: "run-finish",
      runId,
      status: "completed",
      turns: 1,
      finish: { reason: "stop", raw: "end_turn" },
    })

    // Worker config pins the bridge connection/model and runs in bridge mode.
    const spawned = harness.spawnedConfigs[0]
    expect(spawned?.connectionId).toBe("conn-fixture")
    expect(spawned?.pinnedModel).toBe(PINNED_MODEL)
    expect(spawned?.handshakeOnly).toBe(false)
    expect(harness.workers[0]?.startupRecord()?.pinnedModel).toBe(PINNED_MODEL)
    expect(harness.workers[0]?.startupRecord()?.relayOrigin).toBe(harness.bridge()?.url)

    // Bridge resolves the connection credential and pins the upstream model.
    expect(harness.credentialLookups).toEqual([{ connectionId: "conn-fixture", model: PINNED_MODEL }])
    const upstream = mock.requests[0]
    expect(upstream?.bodyJson?.model).toBe(`openai/${PINNED_MODEL}`)
    expect(upstream?.headers["x-bf-vk"]).toBe(SYNTHETIC_PROVIDER_SECRETS.openai)
    expect(upstream?.headers.authorization).toBeUndefined()

    // Text-only prompt blocks preserve system prompt and user prompt order.
    expect(harness.workers[0]?.receivedFrames.find((frame) => frame.method === "session/prompt")).toMatchObject({
      params: { prompt: [{ type: "text", text: "Be brief." }, { type: "text", text: "Say hello" }] },
    })

    // Persisted application history keeps the assembled assistant text.
    const runRow = lifecycle.run(runId)
    expect(runRow?.status).toBe("completed")
    const sessionId = runRow?.sessionId as string
    expect(lifecycle.messages(sessionId).map(({ role, content }) => ({ role, content }))).toEqual([
      { role: "user", content: "Say hello" },
      { role: "assistant", content: "Hello world" },
    ])

    // Worker and bridge are torn down after the run.
    expect(harness.workers[0]?.receivedFrames.some((frame) => frame.method === "session/prompt")).toBe(true)
    expect(harness.bridge()?.grant.status).toBe("revoked")
  })

  test("cancellation propagates to ACP session/cancel and aborts the bridge upstream request", async () => {
    let releaseGate!: () => void
    const gate = new Promise<void>((resolveGate) => {
      releaseGate = resolveGate
    })
    const mock = createMockBifrost({
      initialBehavior: {
        kind: "gated-stream",
        firstDelta: "Partial ",
        gate,
        remainingChunks: [
          {
            id: "cancel-turn",
            choices: [{ index: 0, delta: { content: "never" }, finish_reason: "stop" }],
            usage: { prompt_tokens: 10, completion_tokens: 5 },
          },
        ],
        includeDone: true,
      },
    })
    const harness = createHarness(mock, { onPrompt: bridgePromptScript })
    const { app } = createRunManager(harness.engine)

    const response = await app(
      new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          connectionId: "conn-fixture",
          model: PINNED_MODEL,
          prompt: "Wait then cancel",
        }),
      }),
    )
    expect(response.status).toBe(200)
    const runId = response.headers.get("x-openagent-run-id") as string
    const eventsPromise = response.text()

    await mock.waitForFirstRequest()
    await new Promise((resolveDelay) => setTimeout(resolveDelay, 120))

    const cancelResponse = await app(
      new Request(`http://127.0.0.1:12345/v1/agent/runs/${runId}/cancel`, {
        method: "POST",
        headers: authHeaders,
      }),
    )
    expect(cancelResponse.status).toBe(200)
    expect(await cancelResponse.json()).toMatchObject({ runId, cancelled: true })

    const events = parseSseText(await eventsPromise)
    const finishes = events.filter((event) => event.event === "run-finish")
    expect(finishes).toHaveLength(1)
    expect(finishes[0]?.data).toMatchObject({ status: "cancelled" })

    await mock.waitForAbortCount(1, 2_000)
    expect(harness.workers[0]?.receivedCancels).toContain("freehand-session-1")
    expect(harness.bridge()?.grant.status).toBe("revoked")
    releaseGate()
  })

  test("maps a wrapper-denied bash tool call to a failed tool-result without reaching the gateway", async () => {
    const mock = createMockBifrost()
    const harness = createHarness(mock, {
      onPrompt: (control) => {
        control.sendUpdate({
          sessionUpdate: "tool_call",
          toolCallId: "bash-1",
          title: "Run bash",
          kind: "bash",
          status: "in_progress",
          rawInput: { command: "ls" },
        })
        control.sendUpdate({
          sessionUpdate: "tool_call_update",
          toolCallId: "bash-1",
          status: "failed",
          content: [
            {
              type: "content",
              content: {
                type: "text",
                text: "TOOL_DISABLED: Bash execution is disabled in OpenAgent bridge mode",
              },
            },
          ],
        })
        control.sendUpdate({
          sessionUpdate: "agent_message_chunk",
          content: { type: "text", text: "Bash is disabled." },
        })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const { app } = createRunManager(harness.engine)

    const response = await app(
      new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          connectionId: "conn-fixture",
          model: PINNED_MODEL,
          prompt: "Run a shell command",
        }),
      }),
    )
    const events = parseSseText(await response.text())

    expect(events.find((event) => event.event === "tool-call-start")?.data).toMatchObject({
      id: "bash-1",
      name: "bash",
    })
    expect(events.find((event) => event.event === "tool-call")?.data).toMatchObject({
      id: "bash-1",
      name: "bash",
      input: { command: "ls" },
    })
    expect(events.find((event) => event.event === "tool-result")?.data).toMatchObject({
      id: "bash-1",
      name: "bash",
      isError: true,
      output: { content: "TOOL_DISABLED: Bash execution is disabled in OpenAgent bridge mode" },
    })
    expect(events.filter((event) => event.event === "run-finish")).toHaveLength(1)
    expect(mock.requests).toHaveLength(0)
  })

  test("orders reasoning and text chunks and maps max_turn_requests to max_turns", async () => {
    const mock = createMockBifrost()
    const harness = createHarness(mock, {
      onPrompt: (control) => {
        control.sendUpdate({
          sessionUpdate: "agent_thought_chunk",
          content: { type: "text", text: "Thinking " },
        })
        control.sendUpdate({
          sessionUpdate: "agent_thought_chunk",
          content: { type: "text", text: "briefly" },
        })
        control.sendUpdate({
          sessionUpdate: "agent_message_chunk",
          content: { type: "text", text: "Answer" },
        })
        control.replyPrompt({ stopReason: "max_turn_requests" })
      },
    })
    const { app } = createRunManager(harness.engine)

    const response = await app(
      new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          connectionId: "conn-fixture",
          model: PINNED_MODEL,
          prompt: "Think and answer",
        }),
      }),
    )
    const events = parseSseText(await response.text())
    expect(events.map((event) => event.event)).toEqual([
      "run-start",
      "turn-start",
      "reasoning-start",
      "reasoning-delta",
      "reasoning-delta",
      "reasoning-end",
      "text-start",
      "text-delta",
      "text-end",
      "turn-finish",
      "run-finish",
    ])
    expect(events.find((event) => event.event === "run-finish")?.data).toMatchObject({
      status: "max_turns",
      turns: 1,
    })
  })

  test("resumes an existing Freehand session with session/load instead of session/new", async () => {
    const mock = createMockBifrost()
    const harness = createHarness(mock, { onPrompt: bridgePromptScript })
    const resumeEngine = createFreehandExecutionEngine({
      ...harness.options,
      resumeSessionId: () => "freehand-existing-session",
    })
    const { app } = createRunManager(resumeEngine)

    const response = await app(
      new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          connectionId: "conn-fixture",
          model: PINNED_MODEL,
          prompt: "Continue",
        }),
      }),
    )
    const events = parseSseText(await response.text())
    expect(events.find((event) => event.event === "run-finish")?.data).toMatchObject({
      status: "completed",
    })
    const frames = harness.workers[0]?.receivedFrames ?? []
    expect(frames.some((frame) => frame.method === "session/load")).toBe(true)
    expect(frames.some((frame) => frame.method === "session/new")).toBe(false)
    expect(frames.find((frame) => frame.method === "session/load")).toMatchObject({
      params: { sessionId: "freehand-existing-session" },
    })
  })

  test("composes a per-run tool bridge, forwards its endpoint in the startup record and closes it after the run", async () => {
    const mock = createMockBifrost()
    const executedCommands: Array<string> = []
    const harness = createHarness(mock, {
      onPrompt: async (control) => {
        const startup = control.startupRecord
        expect(typeof startup.toolBridgeUrl).toBe("string")
        const response = await fetch(`${String(startup.toolBridgeUrl)}/bash`, {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            Authorization: `Bearer ${String(startup.toolBridgeToken)}`,
            "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          },
          body: JSON.stringify({ command: "echo hi", description: "Print greeting", timeout_s: 5 }),
        })
        expect(response.status).toBe(200)
        const body = (await response.json()) as { output: string; timeoutMs: number }
        expect(body.output).toBe("hello from sandbox")
        expect(body.timeoutMs).toBe(5000)
        control.sendUpdate({
          sessionUpdate: "tool_call",
          toolCallId: "bash-1",
          title: "Run bash",
          kind: "bash",
          status: "in_progress",
          rawInput: { command: "echo hi" },
        })
        control.sendUpdate({
          sessionUpdate: "tool_call_update",
          toolCallId: "bash-1",
          status: "completed",
          content: [{ type: "content", content: { type: "text", text: body.output } }],
        })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const engine = createFreehandExecutionEngine({
      ...harness.options,
      toolBridge: {
        hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
        sandbox: {
          executeInRun: async (_runId, command, _cwd, timeoutMs) => {
            executedCommands.push(`${command.join(" ")}|${String(timeoutMs)}`)
            return { exitCode: 0, stdout: "hello from sandbox", stderr: "", durationMs: 4, timedOut: false }
          },
          getDefaultPolicy: () => createToolchainSecurityPolicy(),
        },
        requestApproval: () => "approve",
      },
    })
    const { app } = createRunManager(engine)

    const response = await app(
      new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          connectionId: "conn-fixture",
          model: PINNED_MODEL,
          prompt: "Run a shell command",
        }),
      }),
    )
    const events = parseSseText(await response.text())
    expect(events.find((event) => event.event === "run-finish")?.data).toMatchObject({ status: "completed" })
    expect(executedCommands).toEqual(["/bin/bash -lc echo hi|5000"])
    const startup = harness.workers[0]?.startupRecord()
    expect(String(startup?.toolBridgeUrl)).toMatch(/\/openagent\/tool$/)
    expect(typeof startup?.toolBridgeToken).toBe("string")
    const closedResponse = fetch(`${String(startup?.toolBridgeUrl)}/bash`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${String(startup?.toolBridgeToken)}`,
        "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
      },
      body: JSON.stringify({ command: "echo late", description: "Late command" }),
    })
    await expect(closedResponse).rejects.toThrow()
  })

  test("omits tool bridge fields from the startup record when no tool bridge is composed", async () => {
    const mock = createMockBifrost()
    const harness = createHarness(mock, { onPrompt: bridgePromptScript })
    const { app } = createRunManager(harness.engine)
    const response = await app(
      new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          connectionId: "conn-fixture",
          model: PINNED_MODEL,
          prompt: "No tools",
        }),
      }),
    )
    expect(parseSseText(await response.text()).find((event) => event.event === "run-finish")?.data).toMatchObject({
      status: "completed",
    })
    const startup = harness.workers[0]?.startupRecord()
    expect(startup?.toolBridgeUrl).toBeUndefined()
    expect(startup?.toolBridgeToken).toBeUndefined()
  })

  test("worker wrapper still fails closed on bash and provider route overrides", () => {
    const wrapper = readFileSync(join(REPO_ROOT, "integrations", "freehand", "worker.py"), "utf8")
    expect(wrapper).toContain("TOOL_DISABLED: Bash execution is disabled in OpenAgent bridge mode")
    expect(wrapper).toContain("fh_agent.Agent.tool_bash = guarded_tool_bash")
    expect(wrapper).toContain("ROUTE_PIN_VIOLATION")
    expect(wrapper).toContain("MODEL_PIN_VIOLATION")
  })

  test("rejects non-text prompts and missing bindings fail-closed without starting a worker", async () => {
    const mock = createMockBifrost()
    const harness = createHarness(mock, { onPrompt: bridgePromptScript })

    const controls: AgentExecutionControls = {
      emit: () => undefined,
      onStatus: () => undefined,
      onTurnStart: () => undefined,
      onTurnResolved: () => undefined,
      recordAssistantMessage: () => undefined,
      saveCheckpoint: () => undefined,
      recordToolResult: () => undefined,
    }
    const baseRequest: AgentExecutionRequest = {
      runId: "run-invalid",
      model: modelForTest(),
      messages: [
        Message.user([
          { type: "media", media: new Uint8Array([137, 80, 78, 71]), mediaType: "image/png" },
        ]),
      ],
      maxTurns: 1,
      toolDefinitions: [],
      allowedToolNames: new Set(),
      signal: new AbortController().signal,
    }

    await expect(harness.engine.run(baseRequest, controls)).rejects.toMatchObject({
      category: "UNSUPPORTED_INPUT",
    })
    expect(harness.spawnedConfigs).toHaveLength(0)

    const invalidBindingEngine = createFreehandExecutionEngine({
      ...harness.options,
      resolveBinding: () => ({ connectionId: "conn-fixture", pinnedModel: "   " }),
    })

    await expect(invalidBindingEngine.run(baseRequest, controls)).rejects.toBeInstanceOf(
      FreehandEngineError,
    )
    expect(harness.spawnedConfigs).toHaveLength(0)
  })

  test("forwards validated inline images and rejects unsupported or oversized attachments", async () => {
    const mock = createMockBifrost()
    const prompts: Array<ReadonlyArray<Record<string, unknown>>> = []
    const harness = createHarness(mock, {
      onPrompt: (control) => {
        prompts.push(control.prompt)
        control.sendUpdate({
          sessionUpdate: "agent_message_chunk",
          content: { type: "text", text: "Saw the image." },
        })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const controls: AgentExecutionControls = {
      emit: () => undefined,
      onStatus: () => undefined,
      onTurnStart: () => undefined,
      onTurnResolved: () => undefined,
      recordAssistantMessage: () => undefined,
      saveCheckpoint: () => undefined,
      recordToolResult: () => undefined,
    }
    const png = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10, 1, 2, 3, 4])
    const requestWith = (parts: Parameters<typeof Message.user>[0]): AgentExecutionRequest => ({
      runId: "run-media",
      model: modelForTest(),
      messages: [Message.user(parts)],
      maxTurns: 1,
      toolDefinitions: [],
      allowedToolNames: new Set(),
      signal: new AbortController().signal,
    })

    await harness.engine.run(
      requestWith([
        { type: "text", text: "Describe this" },
        { type: "media", media: png, mediaType: "image/png" },
      ]),
      controls,
    )
    expect(prompts).toHaveLength(1)
    expect(prompts[0]).toEqual([
      { type: "image", mimeType: "image/png", data: Buffer.from(png).toString("base64") },
      { type: "text", text: "Describe this" },
    ])

    await harness.engine.run(
      requestWith([
        { type: "media", media: Buffer.from(png).toString("base64"), mediaType: "image/png" },
      ]),
      controls,
    )
    expect(prompts).toHaveLength(2)
    expect(prompts[1]).toEqual([
      { type: "image", mimeType: "image/png", data: Buffer.from(png).toString("base64") },
    ])

    const spawnedBefore = harness.spawnedConfigs.length
    const nineImages = Array.from({ length: 9 }, () => ({
      type: "media" as const,
      media: png,
      mediaType: "image/png",
    }))
    const rejectedInputs: Array<Parameters<typeof Message.user>[0]> = [
      nineImages,
      [{ type: "media", media: png, mediaType: "image/jpeg" }],
      [{ type: "media", media: new Uint8Array([1, 2, 3, 4]), mediaType: "image/png" }],
      [{ type: "media", media: png, mediaType: "application/pdf" }],
      [{ type: "media", media: "not base64!!", mediaType: "image/png" }],
    ]
    for (const parts of rejectedInputs) {
      await expect(harness.engine.run(requestWith(parts), controls)).rejects.toMatchObject({
        category: "UNSUPPORTED_INPUT",
      })
    }
    expect(harness.spawnedConfigs.length).toBe(spawnedBefore)
  })

  test("worker crash yields one error terminal and a later run starts fresh with no replay", async () => {
    const mock = createMockBifrost()
    let crashFirst = true
    const harness = createHarness(mock, {
      onPrompt: async (control) => {
        if (crashFirst) {
          crashFirst = false
          throw new Error("worker crashed mid-turn")
        }
        control.sendUpdate({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Recovered" } })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const { app, lifecycle } = createRunManager(harness.engine)
    const runOnce = async (prompt: string) => {
      const response = await app(new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({ connectionId: "conn-fixture", model: PINNED_MODEL, prompt }),
      }))
      expect(response.status).toBe(200)
      return {
        runId: response.headers.get("x-openagent-run-id") as string,
        events: parseSseText(await response.text()),
      }
    }

    const first = await runOnce("Crash please")
    expect(first.events.filter((event) => event.event === "run-finish")).toHaveLength(1)
    expect(first.events.find((event) => event.event === "run-finish")?.data).toMatchObject({
      runId: first.runId,
      status: "error",
    })
    expect(lifecycle.run(first.runId)?.status).toBe("error")
    expect(mock.requests).toHaveLength(0)

    const second = await runOnce("Recovered turn")
    expect(second.events.find((event) => event.event === "run-finish")?.data).toMatchObject({
      runId: second.runId,
      status: "completed",
    })
    expect(second.runId).not.toBe(first.runId)
    expect(harness.workers).toHaveLength(2)
    const firstGrant = harness.workers[0]?.startupRecord()?.workerGrant
    const secondGrant = harness.workers[1]?.startupRecord()?.workerGrant
    expect(typeof firstGrant).toBe("string")
    expect(secondGrant).not.toBe(firstGrant)
    expect(mock.requests).toHaveLength(0)
    expect(second.events.filter((event) => event.event === "turn-start")).toHaveLength(1)
  })

  test("run timeout propagates cancellation to ACP and the bridge with one timeout terminal", async () => {
    let releaseGate!: () => void
    const gate = new Promise<void>((resolveGate) => {
      releaseGate = resolveGate
    })
    const mock = createMockBifrost({
      initialBehavior: {
        kind: "gated-stream",
        firstDelta: "Partial ",
        gate,
        remainingChunks: [
          {
            id: "timeout-turn",
            choices: [{ index: 0, delta: { content: "never" }, finish_reason: "stop" }],
            usage: { prompt_tokens: 10, completion_tokens: 5 },
          },
        ],
        includeDone: true,
      },
    })
    const harness = createHarness(mock, { onPrompt: bridgePromptScript })
    const { app, lifecycle } = createRunManager(harness.engine)
    try {
      const response = await app(new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          connectionId: "conn-fixture",
          model: PINNED_MODEL,
          prompt: "Run past the deadline",
          maxDurationMs: 150,
        }),
      }))
      expect(response.status).toBe(200)
      const runId = response.headers.get("x-openagent-run-id") as string
      const events = parseSseText(await response.text())
      const finishes = events.filter((event) => event.event === "run-finish")
      expect(finishes).toHaveLength(1)
      expect(finishes[0]?.data).toMatchObject({ runId, status: "timeout" })
      expect(lifecycle.run(runId)?.status).toBe("timeout")
      await mock.waitForAbortCount(1, 2_000)
      expect(harness.workers[0]?.receivedCancels).toContain("freehand-session-1")
    } finally {
      releaseGate()
    }
  })
})

describe("5.17 Freehand adapter steering", () => {
  test("forwards consumed steering messages over openagent/session/steer during an active prompt", async () => {
    const mock = createMockBifrost()
    const harness = createHarness(mock, {
      onPrompt: async (control) => {
        await new Promise<void>((resolveDelay) => {
          setTimeout(resolveDelay, 140)
        })
        control.sendUpdate({
          sessionUpdate: "agent_message_chunk",
          content: { type: "text", text: "Steered answer." },
        })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const controls: AgentExecutionControls = {
      emit: () => undefined,
      onStatus: () => undefined,
      onTurnStart: () => undefined,
      onTurnResolved: () => undefined,
      recordAssistantMessage: () => undefined,
      saveCheckpoint: () => undefined,
      recordToolResult: () => undefined,
    }
    let consumed = false
    const outcome = await harness.engine.run({
      runId: "run-steer",
      model: modelForTest(),
      messages: [Message.user("original prompt")],
      maxTurns: 1,
      toolDefinitions: [],
      allowedToolNames: new Set(),
      signal: new AbortController().signal,
      consumeSteering: () => {
        if (consumed) return []
        consumed = true
        return [Message.user("steer mid-turn")]
      },
    }, controls)
    expect(outcome.terminalStatus).toBe("completed")
    const worker = harness.workers[0]
    expect(worker).toBeDefined()
    const steerFrame = worker?.receivedFrames.find((frame) => frame.method === "openagent/session/steer")
    expect(steerFrame).toMatchObject({
      params: {
        sessionId: "freehand-session-1",
        text: "steer mid-turn",
        mode: "steer",
      },
    })
  })

  test("reports ACP queue ids and mirrors edits and withdrawals through the live worker", async () => {
    const mock = createMockBifrost()
    const harness = createHarness(mock, {
      onPrompt: async (control) => {
        await new Promise<void>((resolveDelay) => {
          setTimeout(resolveDelay, 320)
        })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const controls: AgentExecutionControls = {
      emit: () => undefined,
      onStatus: () => undefined,
      onTurnStart: () => undefined,
      onTurnResolved: () => undefined,
      recordAssistantMessage: () => undefined,
      saveCheckpoint: () => undefined,
      recordToolResult: () => undefined,
    }
    let consumed = false
    const reports: Array<{ readonly id: string; readonly result: unknown }> = []
    let liveControl: unknown
    const runPromise = harness.engine.run({
      runId: "run-mirror",
      model: modelForTest(),
      messages: [Message.user("original prompt")],
      maxTurns: 1,
      toolDefinitions: [],
      allowedToolNames: new Set(),
      signal: new AbortController().signal,
      consumeSteeringEntries: () => {
        if (consumed) return []
        consumed = true
        return [{ id: "host-queue-1", text: "queued steer" }]
      },
      reportSteeringResult: (id, result) => {
        reports.push({ id, result })
      },
      registerLiveQueue: (control) => {
        if (control !== null) liveControl = control
      },
    }, controls)
    const deadline = Date.now() + 3000
    while (reports.length === 0 && Date.now() < deadline) {
      await new Promise<void>((resolve) => setTimeout(resolve, 15))
    }
    expect(reports).toEqual([{ id: "host-queue-1", result: { status: "queued", acpQueueId: "acp-q-1" } }])
    const control = liveControl as {
      readonly edit: (queueId: string, text: string, mode?: "steer" | "queue") => Promise<void>
      readonly withdraw: (queueId: string) => Promise<void>
    }
    expect(control).toBeDefined()
    await control.edit("acp-q-1", "edited steer", "steer")
    await control.withdraw("acp-q-1")
    await runPromise
    const worker = harness.workers[0]
    const editFrame = worker?.receivedFrames.find((frame) => frame.method === "openagent/session/queue_edit")
    expect(editFrame).toMatchObject({
      params: { sessionId: "freehand-session-1", queueId: "acp-q-1", text: "edited steer", mode: "steer" },
    })
    const withdrawFrame = worker?.receivedFrames.find((frame) => frame.method === "openagent/session/queue_withdraw")
    expect(withdrawFrame).toMatchObject({ params: { sessionId: "freehand-session-1", queueId: "acp-q-1" } })
  })

  test("re-pins the live model through bridge re-authorization and configure", async () => {
    const mock = createMockBifrost()
    const harness = createHarness(mock, {
      onPrompt: async (control) => {
        await new Promise<void>((resolveDelay) => {
          setTimeout(resolveDelay, 180)
        })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const engine = createFreehandExecutionEngine({
      ...harness.options,
      resolveModelRepin: async () => ({
        snapshot: {
          pricingVersion: "2026-12-14-v1",
          providerId: "openai",
          pinnedModel: "gpt-6.2-sol",
          contextWindow: 8_000,
          maxOutputTokens: 1_000,
          inputRate: 3_000_000,
          outputRate: 12_000_000,
        },
      }),
    })
    const controls: AgentExecutionControls = {
      emit: () => undefined,
      onStatus: () => undefined,
      onTurnStart: () => undefined,
      onTurnResolved: () => undefined,
      recordAssistantMessage: () => undefined,
      saveCheckpoint: () => undefined,
      recordToolResult: () => undefined,
    }
    let repinControl: { readonly repin: (model: string, reasoningEffort?: string) => Promise<void> } | undefined
    const runPromise = engine.run({
      runId: "run-repin",
      model: modelForTest(),
      messages: [Message.user("original prompt")],
      maxTurns: 1,
      toolDefinitions: [],
      allowedToolNames: new Set(),
      signal: new AbortController().signal,
      registerModelRepin: (control) => {
        if (control !== null) repinControl = control
      },
    }, controls)
    const deadline = Date.now() + 3000
    while (repinControl === undefined && Date.now() < deadline) {
      await new Promise<void>((resolve) => setTimeout(resolve, 10))
    }
    expect(repinControl).toBeDefined()
    await repinControl?.repin("gpt-6.2-sol", "high")
    await runPromise
    expect(harness.bridge()?.grant.pinnedModel).toBe("gpt-6.2-sol")
    expect(harness.bridge()?.ledger.snapshot.inputRate).toBe(3_000_000)
    const worker = harness.workers[0]
    const configureFrame = worker?.receivedFrames.find((frame) => frame.method === "openagent/session/configure")
    expect(configureFrame).toMatchObject({
      params: { sessionId: "freehand-session-1", model: "gpt-6.2-sol", reasoningEffort: "high" },
    })
    const params = configureFrame?.params as { readonly bridgeGrant?: unknown } | undefined
    expect(typeof params?.bridgeGrant).toBe("string")
    expect(String(params?.bridgeGrant).length).toBe(43)
  })
})
