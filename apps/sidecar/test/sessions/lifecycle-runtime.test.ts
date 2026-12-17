import { expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { fileURLToPath } from "node:url"
import { join } from "node:path"

const token = "foundation-006-runtime-token"

async function start(dataDir: string) {
  const child = Bun.spawn({
    cmd: [process.execPath, "--eval", `
      import { AI, Secret } from "@openagent/ai"
      import { startSidecarServer } from "./src/server.ts"
      const fetchModel = Object.assign(() => new Promise(() => {}), { preconnect() {} })
      const handle = await startSidecarServer({
        dataDir: process.env.OPENAGENT_DATA_DIR,
        token: process.env.OPENAGENT_SIDECAR_TOKEN,
        client: AI.make({ fetch: fetchModel }),
        resolverOptions: { env: { BIFROST_BASE_URL: "https://fixture.invalid/v1" }, resolveCredential: async () => ({ providerId: "custom", apiKey: Secret.make("sk-test") }) },
        enableFixtureTools: true,
      })
      console.log(handle.port)
    `],
    cwd: fileURLToPath(new URL("../../", import.meta.url)),
    env: { ...process.env, OPENAGENT_DATA_DIR: dataDir, OPENAGENT_SIDECAR_TOKEN: token },
    stdout: "pipe",
    stderr: "inherit",
  })
  try {
    const output = child.stdout.getReader()
    const { value } = await output.read()
    output.releaseLock()
    const port = Number(new TextDecoder().decode(value).trim())
    if (!Number.isInteger(port) || port < 1) throw new Error("Sidecar did not become ready")
    const api = (path: string, init?: RequestInit) => fetch(`http://127.0.0.1:${port}${path}`, {
      ...init,
      headers: {
        Authorization: `Bearer ${token}`, "Content-Type": "application/json", ...init?.headers,
      },
      signal: AbortSignal.timeout(8_000),
    })
    return { api, child }
  } catch (error) {
    child.kill(9)
    await child.exited
    throw error
  }
}

test("authenticated sidecar recovers context after forced process termination and replays into live SSE", async () => {
  const directory = mkdtempSync(join(tmpdir(), "openagent-lifecycle-runtime-"))
  let runtime: Awaited<ReturnType<typeof start>> | undefined
  try {
    runtime = await start(directory)
    const sessionResponse = await runtime.api("/v1/sessions", {
      method: "POST", body: JSON.stringify({ workspaceId: "fixture" }),
    })
    expect(sessionResponse.status).toBe(201)
    const { id } = await sessionResponse.json() as { id: string }
    const sessionPath = `/v1/sessions/${id}`
    const unauthenticated = await runtime.api(sessionPath, { headers: { Authorization: "" } })
    expect(unauthenticated.status).toBe(401)
    const invalidCursor = await runtime.api(`${sessionPath}/events`, { headers: { "Last-Event-ID": "invalid" } })
    expect(invalidCursor.status).toBe(400)
    const unknownCursor = await runtime.api(`${sessionPath}/events`, { headers: { "Last-Event-ID": crypto.randomUUID() } })
    expect(unknownCursor.status).toBe(409)
    const originalReplay = await runtime.api(`${sessionPath}/events`)
    const initialReader = originalReplay.body?.getReader()
    if (!initialReader) throw new Error("Missing lifecycle stream")
    const initialFrame = new TextDecoder().decode((await initialReader.read()).value)
    const cursor = /^id: ([a-f0-9-]+)/m.exec(initialFrame)?.[1]
    if (!cursor) throw new Error("Missing SSE cursor")
    await initialReader.cancel()

    const running = await runtime.api("/v1/agent/run", {
      method: "POST", body: JSON.stringify({ connectionId: "fixture", model: "model", sessionId: id, prompt: "Remember this message" }),
    })
    expect(running.status).toBe(200)
    const runId = running.headers.get("x-openagent-run-id")
    if (!runId) throw new Error("Missing run ID")
    const checkpoint = await runtime.api(`${sessionPath}/checkpoints`, {
      method: "POST", body: JSON.stringify({ runId, state: { turn: 0, conversation: [], toolResults: [] } }),
    })
    expect(checkpoint.status).toBe(201)
    const approvalResponse = await runtime.api("/v1/approvals", {
      method: "POST", body: JSON.stringify({
        workspaceId: "fixture", sessionId: id, runId, toolCallId: "fixture-call",
        toolName: "fixture_echo", riskLevel: "low", arguments: { text: "fixture-private-argument" },
      }),
    })
    expect(approvalResponse.status).toBe(201)
    const approval = await approvalResponse.json() as { id: string }
    const decisions = await Promise.all(["approved", "denied"].map(decision =>
      runtime?.api(`/v1/approvals/${approval.id}/decisions`, { method: "POST", body: JSON.stringify({ decision }) }),
    ))
    expect(decisions.map(response => response?.status).sort()).toEqual([200, 409])

    const oldProcess = runtime.child
    oldProcess.kill(9)
    await oldProcess.exited
    runtime = await start(directory)
    const runPath = `/v1/runs/${runId}`
    expect(await (await runtime.api(runPath)).json()).toMatchObject({ status: "interrupted" })
    const recovered = await runtime.api(`${runPath}/recover`, { method: "POST", body: "{}" })
    expect(recovered.status).toBe(200)
    const other = await runtime.api("/v1/sessions", {
      method: "POST", body: JSON.stringify({ workspaceId: "fixture" }),
    })
    const otherSession = await other.json() as { id: string }
    const foreignCursor = await runtime.api(`/v1/sessions/${otherSession.id}/events`, {
      headers: { "Last-Event-ID": cursor },
    })
    expect(foreignCursor.status).toBe(409)
    expect(await recovered.json()).toMatchObject({ recovered: true, checkpoint: { runId } })
    expect(await (await runtime.api(runPath)).json()).toMatchObject({ status: "interrupted" })
    const replay = await runtime.api(`${sessionPath}/events`, { headers: { "Last-Event-ID": cursor } })
    const reader = replay.body?.getReader()
    if (!reader) throw new Error("Missing replay stream")
    await runtime.api(`${sessionPath}/draft`, { method: "PUT", body: JSON.stringify({ draft: "live update" }) })
    const decoder = new TextDecoder()
    let frames = ""
    try {
      while (!frames.includes("event: session-update")) {
        const chunk = await reader.read()
        if (chunk.done) throw new Error("Replay ended before live update")
        frames += decoder.decode(chunk.value, { stream: true })
      }
      const types = [...frames.matchAll(/^event: (.+)$/gm)].map(match => match[1])
      expect(types.slice(0, 2)).toEqual(["session-state-change", "run-record-created"])
      expect(types.filter(type => type === "run-interrupted")).toHaveLength(1)
      expect(types.slice(-3)).toEqual(["run-recovery-attempt", "run-recovered", "session-update"])
      expect(frames).not.toContain("fixture-private-argument")
      expect(await (await runtime.api(sessionPath)).json()).toMatchObject({
        draft: "live update", messages: [{ role: "user", content: "Remember this message" }],
      })
    } finally {
      await reader.cancel()
    }
    const secondRun = await runtime.api("/v1/agent/run", {
      method: "POST", body: JSON.stringify({ connectionId: "fixture", model: "model", sessionId: id, prompt: "Interrupt this run" }),
    })
    const secondId = secondRun.headers.get("x-openagent-run-id")
    if (!secondId) throw new Error("Missing second run ID")
    expect((await runtime.api(sessionPath, { method: "DELETE" })).status).toBe(409)
    expect(await (await runtime.api(`/v1/runs/${secondId}/interrupt`, { method: "POST" })).json())
      .toMatchObject({ status: "interrupted" })
    await secondRun.body?.cancel()
    expect(await (await runtime.api(`/v1/runs/${secondId}`)).json()).toMatchObject({ status: "interrupted" })
    expect((await runtime.api(sessionPath, { method: "DELETE" })).status).toBe(204)
    expect((await runtime.api(`${sessionPath}/events`, { headers: { "Last-Event-ID": cursor } })).status).toBe(404)
  } finally {
    if (runtime) {
      runtime.child.kill(9)
      await runtime.child.exited
    }
    rmSync(directory, { recursive: true, force: true })
  }
}, 25_000)
