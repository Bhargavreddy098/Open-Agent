import { expect, test } from "bun:test"

test("native baseline fixture serves the authenticated, ordered stream", async () => {
  const token = "offline-fixture-test"
  const child = Bun.spawn([process.execPath, "run", `${import.meta.dir}/fixtures/perf-baseline-sidecar.ts`], {
    env: { ...process.env, OPENAGENT_SIDECAR_TOKEN: token },
    stdout: "pipe",
    stderr: "inherit",
  })
  const stdout = child.stdout.getReader()

  try {
    const ready = await stdout.read()
    const { type, host, port } = JSON.parse(new TextDecoder().decode(ready.value))
    expect({ type, host }).toEqual({ type: "ready", host: "127.0.0.1" })
    expect(port).toBeGreaterThan(0)
    const url = `http://${host}:${port}`
    const origin = "http://tauri.localhost"
    const headers = { Authorization: `Bearer ${token}`, Origin: origin, "Content-Type": "application/json" }

    expect((await fetch(`${url}/health`)).status).toBe(401)
    const denied = await fetch(`${url}/health`, { headers: { ...headers, Origin: "https://example.invalid" } })
    expect(denied.status).toBe(403)
    expect(denied.headers.get("Access-Control-Allow-Origin")).toBeNull()
    const preflight = await fetch(`${url}/v1/chat/stream`, { method: "OPTIONS", headers: { Origin: origin } })
    expect(preflight.status).toBe(204)
    expect(preflight.headers.get("Access-Control-Allow-Origin")).toBe(origin)
    expect(preflight.headers.get("Access-Control-Allow-Headers")).toBe("Authorization, Content-Type")

    const health = await (await fetch(`${url}/health`, { headers })).json()
    expect(health).toMatchObject({ port, status: "ok" })
    const { providers } = await (await fetch(`${url}/v1/providers`, { headers })).json()
    expect(providers).toMatchObject([{ providerId: "fixture", status: "connected" }])
    const { providerId, defaultModel } = providers[0]
    expect(await (await fetch(`${url}/v1/providers/fixture/models`, { headers })).json()).toMatchObject({
      providerId,
      source: "static-fallback",
      models: [{ id: defaultModel, kind: "language" }],
    })
    expect(await (await fetch(`${url}/v1/plugins`, { headers })).json()).toEqual({ plugins: [] })

    const streamUrl = `${url}/v1/chat/stream`
    expect((await fetch(streamUrl, { method: "POST", headers, body: "{}" })).status).toBe(400)
    const chatRequest = {
      method: "POST",
      headers,
      body: JSON.stringify({ provider: providerId, model: defaultModel, prompt: "Fixture run" }),
    }
    const interrupted = await fetch(streamUrl, chatRequest)
    await interrupted.body?.cancel()

    const startedAt = performance.now()
    const response = await fetch(streamUrl, chatRequest)
    expect(response.headers.get("Content-Type")).toBe("text/event-stream; charset=utf-8")
    const events = (await response.text()).trimEnd().split("\n\n").map((frame) => JSON.parse(frame.slice(6)))
    expect(events).toHaveLength(1003)
    expect(events[0]).toMatchObject({ type: "text-start" })
    expect(events.slice(1, 1001)).toEqual(Array.from({ length: 1000 }, (_, i) => ({
      type: "text-delta",
      id: events[0].id,
      text: `Delta ${i + 1}\n\n`,
    })))
    expect(events[1001]).toEqual({ type: "text-end", id: events[0].id })
    expect(events[1002]).toEqual({
      type: "finish",
      finish: { reason: "stop" },
      usage: { inputTokens: 1, outputTokens: 1000, totalTokens: 1001 },
    })
    expect(performance.now() - startedAt).toBeGreaterThan(15_000)
  } finally {
    stdout.releaseLock()
    child.kill()
    await child.exited
  }
}, 60_000)
