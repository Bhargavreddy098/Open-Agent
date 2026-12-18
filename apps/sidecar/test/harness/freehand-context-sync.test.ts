import { afterEach, describe, expect, test } from "bun:test"
import { createHash } from "node:crypto"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Secret } from "@openagent/ai"
import { AgentRunManager } from "../../src/agent/runtime.ts"
import { AgentToolRegistry } from "../../src/agent/tools.ts"
import { mergeUsage } from "../../src/agent/engine.ts"
import {
  EMPTY_USAGE_SNAPSHOT,
  createFreehandExecutionEngine,
  createInferenceBridge,
  encodeCompactionOverride,
  mergeUsageSnapshot,
  parseCompactionConfig,
  parseWorkerConfig,
  usageFromSnapshot,
  type BridgeStartupRuntime,
  type FreehandExecutionEngineOptions,
  type InstallationManifestV1,
  type InferenceBridgeHandle,
  type WorkerConfig,
  type WorkerConfigInput,
  type WorkerDependencies,
  type WorkerLeaseStore,
} from "../../src/harness/freehand/index.ts"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import {
  createEngineFakeWorker,
  type EngineFakeWorker,
  type EngineFakeWorkerControl,
} from "../fixtures/freehand-engine-worker.ts"
import { startMockBifrostServer, type MockBifrostServer } from "../fixtures/freehand-bifrost.ts"
import {
  SYNTHETIC_HOST_SESSION_SECRET,
  SYNTHETIC_PROVIDER_SECRETS,
} from "../fixtures/freehand.ts"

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

const cleanup: Array<() => Promise<void> | void> = []

afterEach(async () => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) await fn()
  }
})

interface HarnessOptions {
  readonly onPrompt: (control: EngineFakeWorkerControl) => Promise<void> | void
  readonly compaction?: WorkerConfigInput["compaction"]
}

const createHarness = (options: HarnessOptions) => {
  const mock: MockBifrostServer = startMockBifrostServer()
  cleanup.push(() => mock.close())
  const workers: Array<EngineFakeWorker> = []
  const spawnedConfigs: Array<WorkerConfig> = []
  let bridgeRef: InferenceBridgeHandle | undefined
  let nextPid = 62000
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
    ...(options.compaction !== undefined ? { compaction: options.compaction } : {}),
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
        onPrompt: options.onPrompt,
      })
      workers.push(worker)
      return worker.process
    },
    setupBridge: async (config, generation): Promise<BridgeStartupRuntime> => {
      const bridge = createInferenceBridge({
        hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
        trustedBifrostBaseUrl: mock.baseUrl,
        resolveCredential: async () => ({
          providerId: "openai",
          apiKey: Secret.make(SYNTHETIC_PROVIDER_SECRETS.openai),
        }),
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
        runId: "bridge-run-1",
      })
      bridgeRef = bridge
      return {
        relayOrigin: bridge.url,
        workerGrant: bridge.grant.bearerToken,
        bridge,
        onWorkerReady: () => bridge.activateRun("bridge-run-1"),
        onOutOfBandAbort: () => bridge.abortActiveTurn("GRANT_REVOKED"),
        revokeAndClose: async () => {
          bridge.revoke("GRANT_REVOKED")
          await bridge.close()
        },
      }
    },
  }

  const engineOptions: FreehandExecutionEngineOptions = {
    workerConfig,
    resolveBinding: () => ({ connectionId: "conn-fixture", pinnedModel: PINNED_MODEL }),
    workerDependencies: deps,
  }
  return {
    engine: createFreehandExecutionEngine(engineOptions),
    workers,
    spawnedConfigs,
    bridge: () => bridgeRef,
  }
}

const createRunManager = (engine: ReturnType<typeof createFreehandExecutionEngine>) => {
  const dataDir = mkdtempSync(join(tmpdir(), "openagent-freehand-context-"))
  cleanup.push(() => rmSync(dataDir, { recursive: true, force: true }))
  const lifecycle = new LifecycleStore(join(dataDir, "lifecycle.sqlite"))
  cleanup.push(() => lifecycle.close())
  const manager = new AgentRunManager({ engine, toolRegistry: new AgentToolRegistry(), lifecycle })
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

const runPrompt = async (
  app: ReturnType<typeof createSidecarApp>,
  prompt = "Report progress",
): Promise<{ readonly runId: string; readonly events: ReadonlyArray<ParsedSseEvent> }> => {
  const response = await app(
    new Request("http://127.0.0.1:12345/v1/agent/run", {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ connectionId: "conn-fixture", model: PINNED_MODEL, prompt }),
    }),
  )
  expect(response.status).toBe(200)
  const runId = response.headers.get("x-openagent-run-id") as string
  return { runId, events: parseSseText(await response.text()) }
}

describe("017 compaction settings and meter primitives", () => {
  test("compaction defaults off and rejects unknown or out-of-range settings", () => {
    expect(parseCompactionConfig(undefined)).toEqual({ enabled: false })
    expect(encodeCompactionOverride(parseCompactionConfig(undefined))).toEqual({ enabled: false })

    const configured = parseCompactionConfig({
      enabled: true,
      thresholdTokens: 50_000,
      reserveTokens: 1024,
      keepRecentTokens: 2000,
    })
    expect(configured).toEqual({
      enabled: true,
      thresholdTokens: 50_000,
      reserveTokens: 1024,
      keepRecentTokens: 2000,
    })
    expect(encodeCompactionOverride(configured)).toEqual({
      enabled: true,
      threshold_tokens: 50_000,
      reserve_tokens: 1024,
      keep_recent_tokens: 2000,
    })

    expect(() => parseCompactionConfig({ enabled: "yes" })).toThrow()
    expect(() => parseCompactionConfig({ enabled: true, unknownKey: 1 })).toThrow()
    expect(() => parseCompactionConfig({ enabled: true, thresholdTokens: 0 })).toThrow()
    expect(() => parseCompactionConfig({ enabled: true, reserveTokens: -1 })).toThrow()
    expect(() => parseCompactionConfig({ enabled: true, keepRecentTokens: 1.5 })).toThrow()
  })

  test("usage snapshots keep unknown distinct from zero and merge cumulatively", () => {
    expect(usageFromSnapshot(EMPTY_USAGE_SNAPSHOT)).toBeUndefined()

    const zero = mergeUsageSnapshot(EMPTY_USAGE_SNAPSHOT, { costKnown: true, costUsd: 0, inputTokens: 0 })
    expect(zero.costSource).toBe("reported")
    expect(zero.costUsd).toBe(0)
    expect(zero.inputTokens).toBe(0)
    const zeroUsage = usageFromSnapshot(zero)
    expect(zeroUsage).toMatchObject({ cost: 0, inputTokens: 0, native: { costSource: "reported" } })
    expect(zeroUsage?.totalTokens).toBeUndefined()
    expect(usageFromSnapshot({ ...zero, outputTokens: 0 })?.totalTokens).toBe(0)

    const unknownCost = mergeUsageSnapshot(zero, { costKnown: false })
    expect(unknownCost.costSource).toBe("unknown")
    expect(unknownCost.costUsd).toBeUndefined()
    expect(usageFromSnapshot(unknownCost)?.cost).toBeUndefined()
    expect(usageFromSnapshot(unknownCost)?.inputTokens).toBe(0)

    const merged = mergeUsageSnapshot(unknownCost, { costKnown: true, costUsd: 0.25, outputTokens: 7 })
    expect(merged.costUsd).toBe(0.25)
    expect(merged.inputTokens).toBe(0)
    expect(merged.outputTokens).toBe(7)
  })

  test("mergeUsage sums cost across turns when either turn reported one", () => {
    const merged = mergeUsage(
      { inputTokens: 10, cost: 0.5 },
      { outputTokens: 4, cost: 0.25 },
    )
    expect(merged).toEqual({ inputTokens: 10, outputTokens: 4, cost: 0.75 })
    expect(mergeUsage({ inputTokens: 1 }, { outputTokens: 2 })).toEqual({
      inputTokens: 1,
      outputTokens: 2,
    })
  })

  test("worker config rejects invalid compaction settings", () => {
    const base = {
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
      connectionId: "conn-fixture",
      pinnedModel: PINNED_MODEL,
      handshakeOnly: false,
    }
    expect(parseWorkerConfig(base).compaction).toEqual({ enabled: false })
    expect(() => parseWorkerConfig({ ...base, compaction: { enabled: true, thresholdTokens: 0 } })).toThrow()
    const bogusCompaction = { enabled: true, bogus: 1 } as unknown as NonNullable<
      WorkerConfigInput["compaction"]
    >
    expect(() => parseWorkerConfig({ ...base, compaction: bogusCompaction })).toThrow()
  })
})

describe("017 context sync, compaction and meter events", () => {
  test("forwards transcript edits, compaction lifecycle and meters as ordered run events", async () => {
    const harness = createHarness({
      compaction: { enabled: true, thresholdTokens: 40_000, reserveTokens: 1024, keepRecentTokens: 2000 },
      onPrompt: (control) => {
        control.sendUpdate({
          sessionUpdate: "openagent_context_edited",
          phase: "accepted",
          when: "before the call",
          itemsBefore: 12,
          itemsAfter: 8,
          bytesBefore: 40_000,
          bytesAfter: 21_000,
          tokensBefore: 9_000,
          tokensAfterEstimate: 4_800,
          imagesBefore: 2,
          imagesAfter: 1,
          viewedImages: 1,
        })
        control.sendUpdate({
          sessionUpdate: "openagent_compaction_start",
          tokensBefore: 41_000,
          reason: "threshold",
        })
        control.sendUpdate({
          sessionUpdate: "openagent_compaction_finish",
          status: "completed",
          tokensBefore: 41_000,
          reason: "threshold",
          tokensAfterEstimate: 12_000,
          oldItems: 20,
          newItems: 3,
        })
        control.sendUpdate({
          sessionUpdate: "openagent_usage",
          costKnown: true,
          inputTokens: 120,
          cachedTokens: 40,
          cacheWriteTokens: 10,
          outputTokens: 30,
          reasoningTokens: 5,
          contextTokens: 120,
          contextWindow: 8_000,
          costUsd: 0.0025,
          modelCalls: 2,
          modelLatencyMs: 1_500,
          contextEdits: 1,
        })
        control.sendUpdate({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Done" } })
        control.sendUpdate({
          sessionUpdate: "openagent_compaction_start",
          tokensBefore: 8_200,
          reason: "overflow",
        })
        control.sendUpdate({
          sessionUpdate: "openagent_compaction_finish",
          status: "failed",
          tokensBefore: 8_200,
          reason: "overflow",
          errorSummary: "the summary would not reduce the context",
        })
        control.sendUpdate({
          sessionUpdate: "openagent_context_edited",
          phase: "reverted",
          when: "after rejection",
          errorSummary: "HTTP 400 unpaired tool call",
        })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const { app } = createRunManager(harness.engine)
    const { runId, events } = await runPrompt(app)

    expect(events.map((event) => event.event)).toEqual([
      "run-start",
      "turn-start",
      "context-edited",
      "compaction-start",
      "compaction-finish",
      "meter",
      "text-start",
      "text-delta",
      "compaction-start",
      "compaction-finish",
      "context-edited",
      "text-end",
      "turn-finish",
      "run-finish",
    ])

    const edited = events.filter((event) => event.event === "context-edited").map((event) => event.data)
    expect(edited[0]).toEqual({
      type: "context-edited",
      runId,
      turn: 1,
      phase: "accepted",
      when: "before the call",
      itemsBefore: 12,
      itemsAfter: 8,
      bytesBefore: 40_000,
      bytesAfter: 21_000,
      tokensBefore: 9_000,
      tokensAfterEstimate: 4_800,
      imagesBefore: 2,
      imagesAfter: 1,
      viewedImages: 1,
    })
    expect(edited[1]).toEqual({
      type: "context-edited",
      runId,
      turn: 1,
      phase: "reverted",
      when: "after rejection",
      errorSummary: "HTTP 400 unpaired tool call",
    })

    const compactions = events.filter((event) => event.event === "compaction-finish").map((event) => event.data)
    expect(compactions[0]).toEqual({
      type: "compaction-finish",
      runId,
      turn: 1,
      status: "completed",
      tokensBefore: 41_000,
      reason: "threshold",
      tokensAfterEstimate: 12_000,
      oldItems: 20,
      newItems: 3,
    })
    expect(compactions[1]).toMatchObject({
      status: "failed",
      tokensBefore: 8_200,
      reason: "overflow",
      errorSummary: "the summary would not reduce the context",
    })

    const meter = events.find((event) => event.event === "meter")?.data
    expect(meter).toMatchObject({
      type: "meter",
      runId,
      turn: 1,
      snapshot: {
        inputTokens: 120,
        cachedTokens: 40,
        cacheWriteTokens: 10,
        outputTokens: 30,
        reasoningTokens: 5,
        contextTokens: 120,
        contextWindow: 8_000,
        costUsd: 0.0025,
        costSource: "reported",
        modelCalls: 2,
        modelLatencyMs: 1_500,
        contextEdits: 1,
      },
    })

    expect(events.find((event) => event.event === "turn-finish")?.data.usage).toEqual({
      inputTokens: 120,
      outputTokens: 30,
      totalTokens: 150,
      reasoningTokens: 5,
      cacheReadInputTokens: 40,
      cacheWriteInputTokens: 10,
      contextTokens: 120,
      cost: 0.0025,
      native: {
        costSource: "reported",
        contextWindow: 8_000,
        modelCalls: 2,
        modelLatencyMs: 1_500,
        contextEdits: 1,
        compactionCount: 1,
      },
    })
    expect(events.find((event) => event.event === "run-finish")?.data.usage).toMatchObject({
      inputTokens: 120,
      outputTokens: 30,
      cost: 0.0025,
    })

    const spawned = harness.spawnedConfigs[0]
    expect(spawned?.compaction).toEqual({
      enabled: true,
      thresholdTokens: 40_000,
      reserveTokens: 1024,
      keepRecentTokens: 2000,
    })
    expect(harness.workers[0]?.startupRecord()?.compaction).toEqual({
      enabled: true,
      threshold_tokens: 40_000,
      reserve_tokens: 1024,
      keep_recent_tokens: 2000,
    })
  })

  test("compaction stays disabled by default and unknown cost is never reported as zero", async () => {
    const harness = createHarness({
      onPrompt: (control) => {
        control.sendUpdate({
          sessionUpdate: "openagent_usage",
          costKnown: false,
          inputTokens: 50,
          outputTokens: 0,
          modelCalls: 1,
        })
        control.sendUpdate({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Ok" } })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const { app } = createRunManager(harness.engine)
    const { events } = await runPrompt(app)

    expect(harness.spawnedConfigs[0]?.compaction).toEqual({ enabled: false })
    expect(harness.workers[0]?.startupRecord()?.compaction).toEqual({ enabled: false })

    const meter = events.find((event) => event.event === "meter")?.data
    expect(meter).toMatchObject({
      snapshot: {
        inputTokens: 50,
        outputTokens: 0,
        costSource: "unknown",
        modelCalls: 1,
      },
    })
    expect((meter?.snapshot as Record<string, unknown>).costUsd).toBeUndefined()

    const usage = events.find((event) => event.event === "turn-finish")?.data.usage as Record<string, unknown>
    expect(usage.inputTokens).toBe(50)
    expect(usage.outputTokens).toBe(0)
    expect(usage.totalTokens).toBe(50)
    expect(usage.cost).toBeUndefined()
    expect(usage.native).toMatchObject({ costSource: "unknown" })
  })

  test("malformed openagent updates are dropped without failing the turn", async () => {
    const harness = createHarness({
      onPrompt: (control) => {
        control.sendUpdate({ sessionUpdate: "openagent_context_edited", phase: "bogus", when: "x" })
        control.sendUpdate({ sessionUpdate: "openagent_context_edited", phase: "accepted", when: "x".repeat(500) })
        control.sendUpdate({ sessionUpdate: "openagent_context_edited", phase: "accepted", when: "ok", itemsBefore: -1 })
        control.sendUpdate({ sessionUpdate: "openagent_compaction_start", tokensBefore: "many", reason: "threshold" })
        control.sendUpdate({ sessionUpdate: "openagent_compaction_start", tokensBefore: 10, reason: "mystery" })
        control.sendUpdate({ sessionUpdate: "openagent_compaction_finish", status: "completed", reason: "threshold" })
        control.sendUpdate({ sessionUpdate: "openagent_usage", costKnown: "yes", inputTokens: 5 })
        control.sendUpdate({ sessionUpdate: "openagent_usage", inputTokens: 5, costKnown: false, outputTokens: -3 })
        control.sendUpdate({ sessionUpdate: "openagent_usage", inputTokens: 1.5, costKnown: false })
        control.sendUpdate({ sessionUpdate: "openagent_usage", cacheWriteTokens: 1, costKnown: false, costUsd: 999999999 })
        control.sendUpdate({ sessionUpdate: "openagent_unknown_kind", inputTokens: 4 })
        control.sendUpdate({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Still fine" } })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const { app } = createRunManager(harness.engine)
    const { events } = await runPrompt(app)

    expect(events.filter((event) => event.event === "context-edited")).toHaveLength(0)
    expect(events.filter((event) => event.event === "compaction-start")).toHaveLength(0)
    expect(events.filter((event) => event.event === "compaction-finish")).toHaveLength(0)
    expect(events.filter((event) => event.event === "meter")).toHaveLength(0)
    expect(events.map((event) => event.event)).toEqual([
      "run-start",
      "turn-start",
      "text-start",
      "text-delta",
      "text-end",
      "turn-finish",
      "run-finish",
    ])
    expect(events.find((event) => event.event === "turn-finish")?.data.usage).toBeUndefined()
    expect(events.find((event) => event.event === "run-finish")?.data.usage).toBeUndefined()
  })

  test("usage updates merge forward and keep measured zeroes", async () => {
    const harness = createHarness({
      onPrompt: (control) => {
        control.sendUpdate({ sessionUpdate: "openagent_usage", costKnown: false, inputTokens: 10 })
        control.sendUpdate({ sessionUpdate: "openagent_usage", costKnown: false, outputTokens: 0 })
        control.sendUpdate({
          sessionUpdate: "openagent_context_edited",
          phase: "accepted",
          when: "before the call",
          itemsBefore: 2,
          itemsAfter: 1,
        })
        control.sendUpdate({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Merged" } })
        control.replyPrompt({ stopReason: "end_turn" })
      },
    })
    const { app } = createRunManager(harness.engine)
    const { events } = await runPrompt(app)

    const meters = events.filter((event) => event.event === "meter").map((event) => event.data)
    expect(meters).toHaveLength(2)
    expect(meters[1]).toMatchObject({
      snapshot: {
        inputTokens: 10,
        outputTokens: 0,
        costSource: "unknown",
        contextEdits: 0,
        compactionCount: 0,
      },
    })
    const turnUsage = events.find((event) => event.event === "turn-finish")?.data.usage as Record<
      string,
      unknown
    >
    expect(turnUsage.native).toMatchObject({ contextEdits: 1, compactionCount: 0 })
  })
})
