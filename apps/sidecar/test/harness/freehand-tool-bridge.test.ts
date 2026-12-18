import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { PassThrough } from "node:stream"
import { Secret } from "@openagent/ai"
import { AgentToolRegistry, fixtureEchoTool } from "../../src/agent/tools.ts"
import {
  MAX_RUN_ARTIFACT_COUNT,
  TOOL_BRIDGE_BASH_PATH,
  TOOL_BRIDGE_WEB_PATH,
  createInferenceBridge,
  createToolBridge,
  encodeRelayRecord,
  startHostRelayAdapter,
  type RelayProcessHandle,
  type ToolBridgeHandle,
  type ToolBridgeSandbox,
} from "../../src/harness/freehand/index.ts"
import {
  createToolchainSecurityPolicy,
  type SandboxExecutionResult,
} from "../../src/sandbox/backend.ts"
import { createDockerSandboxManager } from "../../src/sandbox/manager.ts"
import {
  WEB_TOOL_NAMES,
  createWebTools,
  resolveWebCapabilityEnablement,
  type WebCrawlResponse,
  type WebFetchResponse,
  type WebSearchResponse,
} from "../../src/web/index.ts"
import { SYNTHETIC_HOST_SESSION_SECRET } from "../fixtures/freehand.ts"
import { FakeDocker, okResult } from "../support/fake-docker.ts"

const REPO_ROOT = resolve(import.meta.dir, "../../../..")
const RUN_ID = "tool-bridge-run-01"

const cleanup: Array<() => Promise<void> | void> = []

afterEach(async () => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) await fn()
  }
})

const tempDirs: Array<string> = []
const makeTempDir = (label: string): string => {
  const dir = mkdtempSync(join(tmpdir(), `openagent-tool-bridge-${label}-`))
  tempDirs.push(dir)
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

const startBridge = (
  overrides: Partial<Parameters<typeof createToolBridge>[0]> = {},
  runId = RUN_ID,
): ToolBridgeHandle => {
  const bridge = createToolBridge({
    hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
    runId,
    ...overrides,
  })
  cleanup.push(() => bridge.close())
  return bridge
}

interface RecordedExecution {
  readonly runId: string
  readonly command: ReadonlyArray<string>
  readonly timeoutMs?: number
}

const createStubSandbox = (
  handler: (execution: RecordedExecution) => SandboxExecutionResult | Promise<SandboxExecutionResult>,
): { readonly sandbox: ToolBridgeSandbox; readonly executions: Array<RecordedExecution> } => {
  const executions: Array<RecordedExecution> = []
  const sandbox: ToolBridgeSandbox = {
    executeInRun: async (runId, command, _cwd, timeoutMs) => {
      const execution: RecordedExecution = {
        runId,
        command: [...command],
        ...(timeoutMs !== undefined ? { timeoutMs } : {}),
      }
      executions.push(execution)
      return handler(execution)
    },
    getDefaultPolicy: () => createToolchainSecurityPolicy(),
  }
  return { sandbox, executions }
}

const authorizedHeaders = (bridge: ToolBridgeHandle): Record<string, string> => ({
  "Content-Type": "application/json",
  Authorization: `Bearer ${bridge.token}`,
  "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
})

const postBridge = (
  bridge: ToolBridgeHandle,
  path: string,
  body: unknown,
  headers: Record<string, string> = authorizedHeaders(bridge),
): Promise<Response> =>
  fetch(`${bridge.url}${path}`, {
    method: "POST",
    headers,
    body: JSON.stringify(body),
  })

const errorBody = async (response: Response): Promise<{ code: string; message: string }> => {
  const parsed = (await response.json()) as { error: { code: string; message: string } }
  return parsed.error
}

const bashBody = (command = "ls", extra: Record<string, unknown> = {}): Record<string, unknown> => ({
  command,
  description: "List files in working directory",
  ...extra,
})

const okExecution = (stdout: string): SandboxExecutionResult => ({
  exitCode: 0,
  stdout,
  stderr: "",
  durationMs: 12,
  timedOut: false,
})

describe("host tool bridge fail-closed auth and routing", () => {
  test("rejects missing, malformed and wrong credentials before any execution", async () => {
    const { sandbox, executions } = createStubSandbox(() => okExecution("never"))
    const bridge = startBridge({ sandbox, requestApproval: () => "approve" })

    const missingAuth = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody(), {
      "Content-Type": "application/json",
      "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
    })
    expect(missingAuth.status).toBe(401)
    expect((await errorBody(missingAuth)).code).toBe("AUTH_INVALID")

    const wrongBearer = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody(), {
      "Content-Type": "application/json",
      Authorization: "Bearer " + "0".repeat(43),
      "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
    })
    expect(wrongBearer.status).toBe(401)

    const wrongSession = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody(), {
      "Content-Type": "application/json",
      Authorization: `Bearer ${bridge.token}`,
      "X-OpenAgent-Session": "wrong-session-secret",
    })
    expect(wrongSession.status).toBe(401)

    const missingSession = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody(), {
      "Content-Type": "application/json",
      Authorization: `Bearer ${bridge.token}`,
    })
    expect(missingSession.status).toBe(401)

    const unknownRoute = await postBridge(bridge, "/openagent/tool/unknown", bashBody())
    expect(unknownRoute.status).toBe(404)
    expect(executions).toHaveLength(0)
  })

  test("fails closed when no sandbox is wired for the run", async () => {
    let approvalCalled = false
    const bridge = startBridge({
      requestApproval: () => {
        approvalCalled = true
        return "approve"
      },
    })
    const response = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody())
    expect(response.status).toBe(403)
    expect((await errorBody(response)).code).toBe("SANDBOX_UNAVAILABLE")
    expect(approvalCalled).toBe(false)
  })

  test("denies bash when approval is absent, denied or throws", async () => {
    const { sandbox, executions } = createStubSandbox(() => okExecution("never"))
    const noApproval = startBridge({ sandbox })
    const noApprovalResponse = await postBridge(noApproval, TOOL_BRIDGE_BASH_PATH, bashBody())
    expect(noApprovalResponse.status).toBe(403)
    expect((await errorBody(noApprovalResponse)).code).toBe("APPROVAL_DENIED")

    const denied = startBridge({ sandbox, requestApproval: () => "deny" })
    const deniedResponse = await postBridge(denied, TOOL_BRIDGE_BASH_PATH, bashBody())
    expect(deniedResponse.status).toBe(403)
    expect((await errorBody(deniedResponse)).code).toBe("APPROVAL_DENIED")

    const failing = startBridge({
      sandbox,
      requestApproval: () => {
        throw new Error("approval backend unavailable")
      },
    })
    const failingResponse = await postBridge(failing, TOOL_BRIDGE_BASH_PATH, bashBody())
    expect(failingResponse.status).toBe(403)
    expect(executions).toHaveLength(0)
  })

  test("rejects malformed bash arguments without touching the sandbox", async () => {
    const { sandbox, executions } = createStubSandbox(() => okExecution("never"))
    const bridge = startBridge({ sandbox, requestApproval: () => "approve" })

    const unknownProperty = await postBridge(
      bridge,
      TOOL_BRIDGE_BASH_PATH,
      bashBody("ls", { extra: true }),
    )
    expect(unknownProperty.status).toBe(400)

    const badTimeout = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody("ls", { timeout_s: 86_401 }))
    expect(badTimeout.status).toBe(400)

    const nonNumericTimeout = await postBridge(
      bridge,
      TOOL_BRIDGE_BASH_PATH,
      bashBody("ls", { timeout_s: "30" }),
    )
    expect(nonNumericTimeout.status).toBe(400)

    const missingDescription = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, { command: "ls" })
    expect(missingDescription.status).toBe(400)
    expect(executions).toHaveLength(0)
  })
})

describe("host tool bridge bash timeout clamp and sandbox authority", () => {
  test("clamps timeout_s to the host sandbox policy and runs bash -lc inside the run sandbox", async () => {
    const { sandbox, executions } = createStubSandbox(() => okExecution("ok\n"))
    const bridge = startBridge({ sandbox, requestApproval: () => "approve" })

    const clamped = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody("echo hi", { timeout_s: 86_400 }))
    expect(clamped.status).toBe(200)
    const clampedBody = (await clamped.json()) as {
      exitCode: number
      output: string
      timeoutMs: number
      timeoutClamped: boolean
    }
    expect(clampedBody.exitCode).toBe(0)
    expect(clampedBody.output).toBe("ok\n")
    expect(clampedBody.timeoutMs).toBe(createToolchainSecurityPolicy().commandTimeoutMs)
    expect(clampedBody.timeoutClamped).toBe(true)

    const exact = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody("pwd", { timeout_s: 5 }))
    const exactBody = (await exact.json()) as { timeoutMs: number; timeoutClamped: boolean }
    expect(exactBody.timeoutMs).toBe(5000)
    expect(exactBody.timeoutClamped).toBe(false)

    expect(executions).toEqual([
      { runId: RUN_ID, command: ["/bin/bash", "-lc", "echo hi"], timeoutMs: 30_000 },
      { runId: RUN_ID, command: ["/bin/bash", "-lc", "pwd"], timeoutMs: 5000 },
    ])
  })

  test("surfaces sandbox timeout results while the host workspace stays unchanged", async () => {
    const { root, stagingRoot } = makeWorkspace("timeout")
    writeFileSync(join(root, "sample.txt"), "host-data", "utf8")
    const docker = new FakeDocker()
    const manager = createDockerSandboxManager({
      workspaceRoot: root,
      dockerContext: "kiri",
      runner: docker,
      stagingRoot,
    })
    await manager.initialize()
    await manager.provisionRun(RUN_ID, root)
    cleanup.push(() => manager.disposeRun(RUN_ID))
    docker.execOverride = (_container, command) => {
      if (command.includes("sleep 999")) {
        return { exitCode: 124, stdout: "", stderr: "", timedOut: true, aborted: false, truncated: false }
      }
      return undefined
    }
    const bridge = startBridge({ sandbox: manager, requestApproval: () => "approve" })

    const response = await postBridge(
      bridge,
      TOOL_BRIDGE_BASH_PATH,
      bashBody("sleep 999", { timeout_s: 120 }),
    )
    expect(response.status).toBe(200)
    const body = (await response.json()) as {
      exitCode: number
      timedOut: boolean
      timeoutMs: number
      timeoutClamped: boolean
    }
    expect(body.timedOut).toBe(true)
    expect(body.exitCode).toBe(124)
    expect(body.timeoutMs).toBe(30_000)
    expect(body.timeoutClamped).toBe(true)
    expect(docker.containers.size).toBe(0)

    const execCall = docker.calls.find((call) => call.args.includes("sleep 999"))
    expect(execCall?.args).toContain("/bin/bash")
    expect(execCall?.args).toContain("-lc")
    expect(execCall?.options.timeoutMs).toBe(30_000)
    expect(await Bun.file(join(root, "sample.txt")).text()).toBe("host-data")
  })

  test("container-side writes stay in the working copy and never reach the host workspace", async () => {
    const { root, stagingRoot } = makeWorkspace("isolated")
    writeFileSync(join(root, "sample.txt"), "host-data", "utf8")
    const docker = new FakeDocker()
    const manager = createDockerSandboxManager({
      workspaceRoot: root,
      dockerContext: "kiri",
      runner: docker,
      stagingRoot,
    })
    await manager.initialize()
    await manager.provisionRun(RUN_ID, root)
    cleanup.push(() => manager.disposeRun(RUN_ID))
    docker.execOverride = (container, command) => {
      if (command.includes("mutate")) {
        writeFileSync(join(container.mountSource, "sample.txt"), "container-data", "utf8")
        return okResult("mutated")
      }
      return undefined
    }
    const bridge = startBridge({ sandbox: manager, requestApproval: () => "approve" })

    const response = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody("mutate"))
    expect(response.status).toBe(200)
    const body = (await response.json()) as { output: string; exitCode: number }
    expect(body.output).toBe("mutated")
    expect(body.exitCode).toBe(0)
    const execCall = docker.calls.find((call) => call.args.includes("mutate"))
    expect(execCall?.args).toContain("--workdir")
    expect(execCall?.args[execCall.args.indexOf("--workdir") + 1]).toBe("/workspace")
    expect(await Bun.file(join(root, "sample.txt")).text()).toBe("host-data")
  })
})

describe("host tool bridge bounded output artifacts", () => {
  test("middle-truncates oversized output and saves a bounded hosted artifact without host path leaks", async () => {
    const artifactRoot = makeTempDir("artifacts")
    const head = "HEAD-MARKER-"
    const tail = "-TAIL-MARKER"
    const huge = head + "x".repeat(150_000) + tail
    let executionsCount = 0
    const { sandbox } = createStubSandbox(() => {
      executionsCount += 1
      return okExecution(executionsCount === 1 ? huge : "small\n")
    })
    const bridge = startBridge({
      sandbox,
      requestApproval: () => "approve",
      artifactDirectory: artifactRoot,
    })

    const response = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody("cat huge.log"))
    expect(response.status).toBe(200)
    const body = (await response.json()) as {
      output: string
      truncated: boolean
      artifact: string | null
    }
    expect(body.truncated).toBe(true)
    expect(body.artifact).toBe("tool-output-0001.log")
    expect(body.output.length).toBeLessThan(41_000)
    expect(body.output.startsWith(head)).toBe(true)
    expect(body.output.endsWith(tail)).toBe(true)
    expect(body.output).toContain("chars truncated")
    expect(body.output).toContain("tool-output-0001.log")
    expect(body.output).not.toContain(artifactRoot)
    expect(body.output).not.toContain(resolve(artifactRoot))

    const artifactPath = join(artifactRoot, RUN_ID, "tool-output-0001.log")
    expect(readFileSync(artifactPath, "utf8")).toBe(huge)
    expect(statSync(artifactPath).isFile()).toBe(true)

    const small = await postBridge(bridge, TOOL_BRIDGE_BASH_PATH, bashBody("echo small"))
    expect(small.status).toBe(200)
    const smallBody = (await small.json()) as { truncated: boolean; artifact: string | null }
    expect(smallBody.truncated).toBe(false)
    expect(smallBody.artifact).toBeNull()
  })

  test("bounds each artifact and enforces the per-run artifact count and byte quota", async () => {
    const artifactRoot = makeTempDir("artifact-quota")
    const oversized = "A".repeat(3_000_000)
    const { sandbox } = createStubSandbox(() => okExecution(oversized))
    const singleBridge = startBridge(
      {
        sandbox,
        requestApproval: () => "approve",
        artifactDirectory: artifactRoot,
      },
      "tool-bridge-single",
    )
    const singleResponse = await postBridge(singleBridge, TOOL_BRIDGE_BASH_PATH, bashBody("cat giant.log"))
    const singleBody = (await singleResponse.json()) as { artifact: string | null }
    expect(singleBody.artifact).toBe("tool-output-0001.log")
    const singleArtifact = readFileSync(join(artifactRoot, "tool-bridge-single", "tool-output-0001.log"))
    expect(singleArtifact.byteLength).toBeLessThanOrEqual(2 * 1024 * 1024 + 128)
    expect(singleArtifact.toString("utf8")).toContain("bytes omitted from artifact")

    const manyRoot = makeTempDir("artifact-many")
    const medium = "B".repeat(1_500)
    const { sandbox: manySandbox } = createStubSandbox(() => okExecution(medium))
    const manyBridge = startBridge(
      {
        sandbox: manySandbox,
        requestApproval: () => "approve",
        artifactDirectory: manyRoot,
        maxOutputChars: 1_000,
      },
      "tool-bridge-many",
    )
    let lastArtifact: string | null = "unset"
    for (let index = 0; index < MAX_RUN_ARTIFACT_COUNT + 1; index += 1) {
      const response = await postBridge(manyBridge, TOOL_BRIDGE_BASH_PATH, bashBody(`echo ${index}`))
      expect(response.status).toBe(200)
      const body = (await response.json()) as { artifact: string | null; output: string; truncated: boolean }
      expect(body.truncated).toBe(true)
      lastArtifact = body.artifact
      if (index === MAX_RUN_ARTIFACT_COUNT) {
        expect(body.output).toContain("artifact unavailable")
      }
    }
    expect(lastArtifact).toBeNull()
    expect(readdirSync(join(manyRoot, "tool-bridge-many"))).toHaveLength(MAX_RUN_ARTIFACT_COUNT)
  })
})

describe("host tool bridge web tool boundary", () => {
  const enabled = resolveWebCapabilityEnablement({
    providerConfigured: true,
    egressGuardConfigured: true,
  })

  test("routes Hound web_search, web_fetch and web_crawl through the single tool-dispatch boundary", async () => {
    const calls: Array<{ readonly tool: string; readonly callId: string }> = []
    let seenQuery = ""
    const registry = new AgentToolRegistry()
    registry.register(fixtureEchoTool)
    for (const tool of createWebTools({
      enablement: enabled,
      searchProvider: {
        search: async (request, context): Promise<WebSearchResponse> => {
          calls.push({ tool: WEB_TOOL_NAMES.webSearch, callId: context.callId })
          seenQuery = request.query
          return {
            query: request.query,
            results: [
              {
                title: "Example",
                url: "https://example.com/",
                snippet: "Snippet",
                domain: "example.com",
              },
            ],
            partial: false,
          }
        },
      },
      fetchProvider: {
        fetch: async (_request, context): Promise<WebFetchResponse> => {
          calls.push({ tool: WEB_TOOL_NAMES.webFetch, callId: context.callId })
          return {
            url: "https://example.com/",
            content: "fetched",
            contentFormat: "markdown",
            truncated: false,
            returnedCharacters: 7,
            totalCharacters: 7,
          }
        },
      },
      crawlProvider: {
        crawl: async (_request, context): Promise<WebCrawlResponse> => {
          calls.push({ tool: WEB_TOOL_NAMES.webCrawl, callId: context.callId })
          return {
            startUrl: "https://example.com/",
            pages: [],
            pagesCrawled: 0,
            pagesDiscovered: 0,
            discoverOnly: false,
            sitemapUsed: false,
            truncated: { byBudget: false, byMaxPages: false, byTime: false },
          }
        },
      },
    })) {
      registry.register(tool)
    }
    const bridge = startBridge({ toolRegistry: registry })

    const searchResponse = await postBridge(bridge, TOOL_BRIDGE_WEB_PATH, {
      name: WEB_TOOL_NAMES.webSearch,
      input: { query: "  agents  ", limit: 1 },
      callId: "web-call-1",
    })
    expect(searchResponse.status).toBe(200)
    const searchBody = (await searchResponse.json()) as { ok: boolean; isError: boolean; output: unknown }
    expect(searchBody.ok).toBe(true)
    expect(searchBody.isError).toBe(false)
    expect(searchBody.output).toMatchObject({ query: "agents", partial: false })
    expect(seenQuery).toBe("agents")
    expect(calls[0]).toEqual({ tool: WEB_TOOL_NAMES.webSearch, callId: "web-call-1" })

    const invalidInput = await postBridge(bridge, TOOL_BRIDGE_WEB_PATH, {
      name: WEB_TOOL_NAMES.webSearch,
      input: { query: "" },
      callId: "web-call-invalid",
    })
    expect(invalidInput.status).toBe(200)
    const invalidBody = (await invalidInput.json()) as { ok: boolean; isError: boolean; output: unknown }
    expect(invalidBody.ok).toBe(false)
    expect(invalidBody.isError).toBe(true)
    expect(calls).toHaveLength(1)

    const fetchResponse = await postBridge(bridge, TOOL_BRIDGE_WEB_PATH, {
      name: WEB_TOOL_NAMES.webFetch,
      input: { url: "https://example.com/" },
      callId: "web-call-2",
    })
    expect(fetchResponse.status).toBe(200)
    expect(((await fetchResponse.json()) as { output: unknown }).output).toMatchObject({ content: "fetched" })

    const crawlResponse = await postBridge(bridge, TOOL_BRIDGE_WEB_PATH, {
      name: WEB_TOOL_NAMES.webCrawl,
      input: { url: "https://example.com/" },
      callId: "web-call-3",
    })
    expect(crawlResponse.status).toBe(200)
    expect(((await crawlResponse.json()) as { output: unknown }).output).toMatchObject({ startUrl: "https://example.com/" })
    expect(calls.map((call) => call.tool)).toEqual([
      WEB_TOOL_NAMES.webSearch,
      WEB_TOOL_NAMES.webFetch,
      WEB_TOOL_NAMES.webCrawl,
    ])
  })

  test("rejects non-web tools and unregistered web tools fail-closed", async () => {
    const registry = new AgentToolRegistry()
    registry.register(fixtureEchoTool)
    const bridge = startBridge({ toolRegistry: registry })

    const echoResponse = await postBridge(bridge, TOOL_BRIDGE_WEB_PATH, {
      name: fixtureEchoTool.name,
      input: { text: "should not run" },
    })
    expect(echoResponse.status).toBe(403)
    expect((await errorBody(echoResponse)).code).toBe("TOOL_UNAVAILABLE")

    const bashThroughWeb = await postBridge(bridge, TOOL_BRIDGE_WEB_PATH, {
      name: "bash",
      input: { command: "ls" },
    })
    expect(bashThroughWeb.status).toBe(403)

    const unregistered = await postBridge(bridge, TOOL_BRIDGE_WEB_PATH, {
      name: WEB_TOOL_NAMES.webSearch,
      input: { query: "missing" },
    })
    expect(unregistered.status).toBe(404)
    expect((await errorBody(unregistered)).code).toBe("TOOL_UNAVAILABLE")
  })

  test("uses the host-authorized dispatch seam instead of a second tool loop", () => {
    const bridgeSource = readFileSync(
      join(REPO_ROOT, "apps/sidecar/src/harness/freehand/tool-bridge.ts"),
      "utf8",
    )
    expect(bridgeSource).toContain("validateAndExecuteToolCall")
    expect(bridgeSource).toContain("executeInRun")
    expect(bridgeSource).not.toContain("createSdkExecutionEngine")
    expect(bridgeSource).not.toContain("createWebTools")
    expect(bridgeSource).not.toContain("child_process")
    expect(bridgeSource).not.toContain("spawn(")
  })
})

describe("relay routing for the host tool bridge", () => {
  test("routes /openagent/tool requests through the relay hop and rejects other non-chat targets", async () => {
    const { sandbox, executions } = createStubSandbox(() => okExecution("relay-ok"))
    const toolBridge = startBridge({ sandbox, requestApproval: () => "approve" }, "relay-tool-run")
    const bridge = createInferenceBridge({
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      trustedBifrostBaseUrl: "http://127.0.0.1:9/v1",
      resolveCredential: async () => ({
        providerId: "openai",
        apiKey: Secret.make("sk-relay-fixture-not-real-0001"),
      }),
      snapshot: {
        pricingVersion: "2026-12-14-v1",
        providerId: "openai",
        pinnedModel: "gpt-6.1-sol",
        contextWindow: 4_000,
        maxOutputTokens: 1_000,
        inputRate: 2_000_000,
        outputRate: 10_000_000,
      },
      ceilings: { requests: 4, tokens: 10_000, cost: 1_000_000 },
      connectionId: "conn-relay-tool",
      pinnedModel: "gpt-6.1-sol",
      generation: "gen-relay-tool",
      runId: "relay-tool-run",
    })
    cleanup.push(() => bridge.close())
    bridge.activateRun("relay-tool-run")

    const relayToHost = new PassThrough()
    const hostToRelay = new PassThrough()
    const relayHandle: RelayProcessHandle = {
      stdin: hostToRelay,
      stdout: relayToHost,
      stderr: new PassThrough(),
      exitPromise: Promise.resolve({ code: 0, signal: null }),
    }
    const hostWrittenRecords: Array<Record<string, unknown>> = []
    let readBuffer = Buffer.alloc(0)
    hostToRelay.on("data", (chunk: Buffer) => {
      readBuffer = Buffer.concat([readBuffer, chunk])
      while (readBuffer.byteLength >= 4) {
        const length = readBuffer.readUInt32BE(0)
        if (readBuffer.byteLength < 4 + length) break
        const payload = JSON.parse(readBuffer.subarray(4, 4 + length).toString("utf8")) as Record<string, unknown>
        readBuffer = readBuffer.subarray(4 + length)
        hostWrittenRecords.push(payload)
      }
    })
    const adapterPromise = startHostRelayAdapter({
      bridge,
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      relayProcess: relayHandle,
      toolBridgeUrl: toolBridge.url,
    })
    relayToHost.write(
      encodeRelayRecord({ version: 1, kind: "ready", port: 41_000, pid: 1234, processGroup: 1234, wslBootId: "boot-1" }),
    )
    const adapter = await adapterPromise
    cleanup.push(() => adapter.close())

    relayToHost.write(
      encodeRelayRecord({
        version: 1,
        kind: "open",
        requestId: 1,
        method: "POST",
        target: TOOL_BRIDGE_BASH_PATH,
        headers: {
          "content-type": "application/json",
          authorization: `Bearer ${toolBridge.token}`,
          "x-openagent-session": "worker-spoofed-session",
        },
      }),
    )
    relayToHost.write(
      encodeRelayRecord({
        version: 1,
        kind: "data",
        requestId: 1,
        chunkBase64: Buffer.from(JSON.stringify(bashBody("echo relay"))).toString("base64"),
      }),
    )
    relayToHost.write(encodeRelayRecord({ version: 1, kind: "end", requestId: 1 }))

    const deadline = Date.now() + 3_000
    while (
      Date.now() < deadline &&
      !hostWrittenRecords.some((record) => record.kind === "end" && record.requestId === 1)
    ) {
      await Bun.sleep(10)
    }
    const headFrame = hostWrittenRecords.find((record) => record.kind === "head" && record.requestId === 1)
    expect(headFrame?.status).toBe(200)
    const dataFrame = hostWrittenRecords.find((record) => record.kind === "data" && record.requestId === 1)
    const responseBody = JSON.parse(
      Buffer.from(String(dataFrame?.chunkBase64), "base64").toString("utf8"),
    ) as { output: string; exitCode: number }
    expect(responseBody.output).toBe("relay-ok")
    expect(responseBody.exitCode).toBe(0)
    expect(executions).toHaveLength(1)

    relayToHost.write(
      encodeRelayRecord({
        version: 1,
        kind: "open",
        requestId: 2,
        method: "POST",
        target: "/v1/not-a-bridge-route",
        headers: { "content-type": "application/json" },
      }),
    )
    relayToHost.write(encodeRelayRecord({ version: 1, kind: "end", requestId: 2 }))
    const rejectDeadline = Date.now() + 3_000
    while (
      Date.now() < rejectDeadline &&
      !hostWrittenRecords.some((record) => record.kind === "error" && record.requestId === 2)
    ) {
      await Bun.sleep(10)
    }
    const errorFrame = hostWrittenRecords.find((record) => record.kind === "error" && record.requestId === 2)
    expect(errorFrame).toMatchObject({ status: 403, code: "ROUTE_FORBIDDEN" })
    expect(executions).toHaveLength(1)
  })
})

describe("Python tool bridge client fail-closed contract", () => {
  const toolBridgePy = readFileSync(join(REPO_ROOT, "integrations/freehand/tool_bridge.py"), "utf8")
  const workerPy = readFileSync(join(REPO_ROOT, "integrations/freehand/worker.py"), "utf8")

  test("never uses subprocess or a local shell fallback", () => {
    expect(toolBridgePy).not.toContain("subprocess")
    expect(toolBridgePy).not.toContain("Popen")
    expect(toolBridgePy).not.toContain("os.system")
    expect(toolBridgePy).not.toContain("os.exec")
    expect(toolBridgePy).not.toContain("shell=True")
    expect(workerPy).toContain("TOOL_DISABLED: Bash execution is disabled in OpenAgent bridge mode")
    expect(workerPy).toContain("fh_agent.Agent.tool_bash = guarded_tool_bash")
    expect(workerPy).toContain("tool_bridge.configure_from_record(record)")
    expect(workerPy).toContain("tool_bridge.bridge_configured()")
    expect(workerPy).toContain("tool_bridge.run_bash(args, k)")
  })

  test("denies fail-closed when the bridge is missing, malformed or denies approval", async () => {
    const python = Bun.which("python") ?? Bun.which("python3")
    if (python === null) {
      return
    }
    const script = `
import importlib.util, json, os, sys
spec = importlib.util.spec_from_file_location("openagent_tool_bridge", sys.argv[1])
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
results = {}
module.clear_bridge_config()
results["configuredWithoutRecord"] = module.bridge_configured()
results["configureWithMissing"] = module.configure_from_record({})
try:
    module.run_bash({"command": "ls", "description": "list"}, 1)
    results["missingBridgeDenied"] = False
except Exception as exc:
    results["missingBridgeDenied"] = "not configured" in str(exc)
try:
    module.configure_from_record({"toolBridgeUrl": "http://example.com/openagent/tool", "toolBridgeToken": "a" * 32})
    results["nonLoopbackRejected"] = False
except Exception:
    results["nonLoopbackRejected"] = True
results["subprocessLoaded"] = "subprocess" in sys.modules
results["malformedTimeout"] = module.format_bash_result({"error": {"code": "INVALID_REQUEST", "message": "bad"}})
print(json.dumps(results))
`
    const proc = Bun.spawn([python, "-c", script, join(REPO_ROOT, "integrations", "freehand", "tool_bridge.py")], {
      stdout: "pipe",
      stderr: "pipe",
    })
    const [stdout, stderr] = await Promise.all([
      new Response(proc.stdout).text(),
      new Response(proc.stderr).text(),
    ])
    const exitCode = await proc.exited
    expect(exitCode, stderr).toBe(0)
    const results = JSON.parse(stdout) as Record<string, unknown>
    expect(results.configuredWithoutRecord).toBe(false)
    expect(results.configureWithMissing).toBe(false)
    expect(results.missingBridgeDenied).toBe(true)
    expect(results.nonLoopbackRejected).toBe(true)
    expect(results.subprocessLoaded).toBe(false)
    expect(results.malformedTimeout).toBe("bash: INVALID_REQUEST: bad")
  })

  test("formats host bash responses and surfaces approval denial through the real loopback bridge", async () => {
    const python = Bun.which("python") ?? Bun.which("python3")
    if (python === null) {
      return
    }
    const { sandbox, executions } = createStubSandbox(() => ({
      exitCode: 0,
      stdout: "bridge-output\n",
      stderr: "",
      durationMs: 120,
      timedOut: false,
    }))
    let approvals = 0
    const bridge = startBridge({
      sandbox,
      requestApproval: () => {
        approvals += 1
        return approvals === 1 ? "approve" : "deny"
      },
    })
    // Stand-in for the loopback relay hop that injects the host session header.
    const relayProxy = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      async fetch(request) {
        const url = new URL(request.url)
        const headers = new Headers()
        headers.set("content-type", request.headers.get("content-type") ?? "application/json")
        headers.set("authorization", request.headers.get("authorization") ?? "")
        headers.set("x-openagent-session", SYNTHETIC_HOST_SESSION_SECRET)
        const body = await request.arrayBuffer()
        return fetch(`${bridge.url}${url.pathname}`, { method: "POST", headers, body })
      },
    })
    cleanup.push(() => relayProxy.stop(true))
    const script = `
import importlib.util, json, os, sys
spec = importlib.util.spec_from_file_location("openagent_tool_bridge", sys.argv[1])
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
module.configure_from_record({"toolBridgeUrl": sys.argv[2], "toolBridgeToken": sys.argv[3]})
results = {}
results["configured"] = module.bridge_configured()
results["approved"] = module.run_bash({"command": "echo hi", "description": "Print greeting", "timeout_s": 5}, 1)
results["denied"] = module.run_bash({"command": "echo no", "description": "Denied command"}, 2)
results["invalidArgs"] = module.run_bash({"command": ""}, 3)
print(json.dumps(results))
`
    const proc = Bun.spawn(
      [
        python,
        "-c",
        script,
        join(REPO_ROOT, "integrations", "freehand", "tool_bridge.py"),
        `http://127.0.0.1:${relayProxy.port}/openagent/tool`,
        bridge.token,
      ],
      {
        stdout: "pipe",
        stderr: "pipe",
        env: {
          SystemRoot: process.env.SystemRoot ?? "C:\\Windows",
          PATH: process.env.PATH ?? "",
          TEMP: process.env.TEMP ?? "",
          TMP: process.env.TMP ?? "",
          OPENAGENT_BRIDGE_MODE: "1",
        },
      },
    )
    const [stdout, stderr] = await Promise.all([
      new Response(proc.stdout).text(),
      new Response(proc.stderr).text(),
    ])
    const exitCode = await proc.exited
    expect(exitCode, stderr).toBe(0)
    const results = JSON.parse(stdout) as Record<string, string | boolean>
    expect(results.configured).toBe(true)
    expect(results.approved).toBe("bridge-output\n[exit 0, 0.1s]")
    expect(results.denied).toBe("bash: APPROVAL_DENIED: Bash execution was not approved")
    expect(String(results.invalidArgs)).toContain("the command was not run")
    expect(executions).toHaveLength(1)
    expect(executions[0]?.command).toEqual(["/bin/bash", "-lc", "echo hi"])
  })
})

interface WorkspaceSetup {
  readonly root: string
  readonly stagingRoot: string
}

const makeWorkspace = (label: string): WorkspaceSetup => {
  const base = makeTempDir(label)
  const root = join(base, "workspace")
  const stagingRoot = join(base, "staging")
  mkdirSync(root)
  return { root, stagingRoot }
}
