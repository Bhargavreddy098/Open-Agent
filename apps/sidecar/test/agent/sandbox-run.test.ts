import { afterEach, expect, test } from "bun:test"
import { existsSync, mkdtempSync, mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { AI, Secret } from "@openagent/ai"
import { startSidecarServer, type SidecarServerHandle } from "../../src/server.ts"
import { PINNED_TOOLCHAIN_IMAGE } from "../../src/sandbox/backend.ts"
import { FakeDocker } from "../support/fake-docker.ts"

const TEST_TOKEN = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
const resolverOptions = {
  env: { BIFROST_BASE_URL: "https://gateway.invalid/v1" },
  resolveCredential: async () => ({ providerId: "custom", apiKey: Secret.make("sk-test") }),
}

const tempDirs: Array<string> = []
const handles: Array<SidecarServerHandle> = []

afterEach(async () => {
  while (handles.length > 0) {
    const handle = handles.pop()
    if (handle) await handle.close()
  }
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true })
  }
})

const makeEnv = () => {
  const base = mkdtempSync(join(tmpdir(), "openagent-sandbox-run-"))
  tempDirs.push(base)
  const root = join(base, "workspace")
  mkdirSync(root)
  writeFileSync(join(root, "sample.txt"), "host-data", "utf8")
  return { base, root, stagingRoot: join(base, "staging"), dataDir: join(base, "data") }
}

const parseSse = (text: string): Array<{ readonly event: string; readonly data: unknown }> => {
  return text
    .split(/\r?\n\r?\n/)
    .map((block) => block.trim())
    .filter((block) => block.length > 0)
    .map((block) => {
      let event = "message"
      const dataLines: Array<string> = []
      for (const line of block.split(/\r?\n/)) {
        if (line.startsWith("event:")) {
          event = line.slice("event:".length).trim()
        } else if (line.startsWith("data:")) {
          dataLines.push(line.slice("data:".length).trim())
        }
      }
      const raw = dataLines.join("\n")
      return { event, data: raw.length > 0 ? (JSON.parse(raw) as unknown) : null }
    })
}

const waitFor = async (condition: () => boolean, timeoutMs = 5000): Promise<void> => {
  const deadline = Date.now() + timeoutMs
  while (!condition()) {
    if (Date.now() >= deadline) throw new Error("Timed out waiting for sandbox state")
    await Bun.sleep(10)
  }
}

const sseResponse = (content: string): Response =>
  new Response(
    `data: {"id":"test","choices":[{"index":0,"delta":{"content":${JSON.stringify(content)}},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n`,
    { headers: { "content-type": "text/event-stream" } },
  )

test("run composition provisions a toolchain sandbox, keeps the host workspace untouched and cleans up", async () => {
  const { root, stagingRoot, dataDir } = makeEnv()
  const docker = new FakeDocker()
  const upstreamStarted = Promise.withResolvers<void>()
  const releaseUpstream = Promise.withResolvers<void>()
  const mockFetch = Object.assign(
    async (): Promise<Response> => {
      upstreamStarted.resolve()
      await releaseUpstream.promise
      return sseResponse("Hello")
    },
    { preconnect: (): void => {} },
  ) as typeof globalThis.fetch
  const server = await startSidecarServer({
    token: TEST_TOKEN,
    client: AI.make({ fetch: mockFetch }),
    dataDir,
    resolverOptions,
    sandbox: { workspaceRoot: root, dockerContext: "kiri", runner: docker, stagingRoot },
  })
  handles.push(server)
  try {
    const responsePromise = fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "hello" }),
    })
    await upstreamStarted.promise
    expect(docker.containers.size).toBe(1)
    const container = [...docker.containers.values()][0]
    expect(container?.mountReadOnly).toBe(false)
    expect(container?.networkMode).toBe("none")
    expect(container?.readOnlyRootfs).toBe(true)
    const createCall = docker.calls.find((call) => call.args[2] === "run" && call.args.includes("-d"))
    expect(createCall?.args).toContain(PINNED_TOOLCHAIN_IMAGE)
    expect(createCall?.args[createCall.args.indexOf("--network") + 1]).toBe("none")
    expect(await Bun.file(join(root, "sample.txt")).text()).toBe("host-data")

    releaseUpstream.resolve()
    const response = await responsePromise
    expect(response.status).toBe(200)
    const events = parseSse(await response.text())
    expect(events.find((event) => event.event === "run-finish")?.data).toMatchObject({
      status: "completed",
    })
    await waitFor(() => docker.containers.size === 0)
    expect(readdirSync(stagingRoot)).toEqual([])
    expect(await Bun.file(join(root, "sample.txt")).text()).toBe("host-data")
  } finally {
    releaseUpstream.resolve()
  }
})

test("cancelling a run disposes its sandbox container and working copy", async () => {
  const { root, stagingRoot, dataDir } = makeEnv()
  const docker = new FakeDocker()
  const fetchStarted = Promise.withResolvers<void>()
  let observedAbort = false
  const mockFetch = Object.assign(
    async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
      fetchStarted.resolve()
      return await new Promise<Response>((_resolve, reject) => {
        const signal = input instanceof Request ? input.signal : init?.signal
        if (signal?.aborted) {
          observedAbort = true
          reject(new DOMException("Aborted", "AbortError"))
          return
        }
        signal?.addEventListener(
          "abort",
          () => {
            observedAbort = true
            reject(new DOMException("Aborted", "AbortError"))
          },
          { once: true },
        )
      })
    },
    { preconnect: (): void => {} },
  ) as typeof globalThis.fetch
  const server = await startSidecarServer({
    token: TEST_TOKEN,
    client: AI.make({ fetch: mockFetch }),
    dataDir,
    resolverOptions,
    sandbox: { workspaceRoot: root, dockerContext: "kiri", runner: docker, stagingRoot },
  })
  handles.push(server)
  const responsePromise = fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
    method: "POST",
    headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
    body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "cancel me" }),
  })
  await fetchStarted.promise
  expect(docker.containers.size).toBe(1)
  const response = await responsePromise
  const runId = response.headers.get("x-openagent-run-id")
  expect(runId).toBeString()
  const cancelResponse = await fetch(`http://127.0.0.1:${server.port}/v1/agent/runs/${runId}/cancel`, {
    method: "POST",
    headers: { Authorization: `Bearer ${TEST_TOKEN}` },
  })
  expect(cancelResponse.status).toBe(200)
  expect(await cancelResponse.json()).toMatchObject({ cancelled: true })
  const events = parseSse(await response.text())
  expect(events.find((event) => event.event === "run-finish")?.data).toMatchObject({
    status: "cancelled",
  })
  await waitFor(() => docker.containers.size === 0)
  expect(observedAbort).toBe(true)
  expect(readdirSync(stagingRoot)).toEqual([])
})

test("sandbox cleanup failure surfaces in run-finish and server shutdown reaps the leak", async () => {
  const { root, stagingRoot, dataDir } = makeEnv()
  const docker = new FakeDocker()
  docker.failRemove = true
  const mockFetch = Object.assign(async (): Promise<Response> => sseResponse("Hello"), {
    preconnect: (): void => {},
  }) as typeof globalThis.fetch
  const server = await startSidecarServer({
    token: TEST_TOKEN,
    client: AI.make({ fetch: mockFetch }),
    dataDir,
    resolverOptions,
    sandbox: { workspaceRoot: root, dockerContext: "kiri", runner: docker, stagingRoot },
  })
  handles.push(server)
  const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
    method: "POST",
    headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
    body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "hello" }),
  })
  expect(response.status).toBe(200)
  const events = parseSse(await response.text())
  const finish = events.find((event) => event.event === "run-finish")
  expect(finish?.data).toMatchObject({ status: "error" })
  expect((finish?.data as { error?: { message?: string } }).error?.message).toContain("Failed to remove container")
  expect(docker.containers.size).toBe(1)

  docker.failRemove = false
  await server.close()
  handles.pop()
  expect(docker.containers.size).toBe(0)
  expect(readdirSync(stagingRoot)).toEqual([])
})

test("unavailable sandbox engine fails the run closed before starting the model loop", async () => {
  const { root, stagingRoot, dataDir } = makeEnv()
  const docker = new FakeDocker()
  docker.infoExitCode = 1
  let upstreamCalls = 0
  const mockFetch = Object.assign(
    async (): Promise<Response> => {
      upstreamCalls += 1
      return sseResponse("Hello")
    },
    { preconnect: (): void => {} },
  ) as typeof globalThis.fetch
  const server = await startSidecarServer({
    token: TEST_TOKEN,
    client: AI.make({ fetch: mockFetch }),
    dataDir,
    resolverOptions,
    sandbox: { workspaceRoot: root, dockerContext: "kiri", runner: docker, stagingRoot },
  })
  handles.push(server)
  const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
    method: "POST",
    headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
    body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "hello" }),
  })
  expect(response.status).toBe(200)
  const events = parseSse(await response.text())
  expect(events.find((event) => event.event === "run-finish")?.data).toMatchObject({
    status: "error",
    error: { message: expect.stringContaining("Sandbox engine unavailable") },
  })
  expect(upstreamCalls).toBe(0)
  expect(docker.containers.size).toBe(0)
  expect(existsSync(stagingRoot) ? readdirSync(stagingRoot) : []).toEqual([])
})
