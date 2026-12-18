import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import type { SidecarSecretVault } from "../../src/storage/vault.ts"

const cleanup: Array<() => void> = []
afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const token = "4".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }
const fixturePath = resolve(import.meta.dir, "..", "fixtures", "mcp-stdio-server.ts")

const fixture = (options?: { readonly vault?: SidecarSecretVault; readonly authorize?: boolean }) => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-mcp-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const lifecycle = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => lifecycle.close())
  const authorized: Array<string> = []
  const app = createSidecarApp({
    token,
    lifecycle,
    ...(options?.vault !== undefined ? { vault: options.vault } : {}),
    ...(options?.authorize === false
      ? {}
      : {
          authorizeMcpToolCall: (request: { readonly serverName: string; readonly toolName: string }) => {
            authorized.push(`${request.serverName}:${request.toolName}`)
          },
        }),
  })
  return { app, lifecycle, authorized }
}

const jsonRequest = (path: string, method: string, body?: object): Request =>
  new Request(`http://127.0.0.1${path}`, {
    method,
    headers,
    ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
  })

const stdioConfig = (overrides?: Record<string, unknown>) => ({
  name: "fixture",
  transport: "stdio",
  command: process.execPath,
  args: [fixturePath],
  allowedTools: ["echo", "env", "fail"],
  ...overrides,
})

describe("5.19 host MCP registry and stdio transport", () => {
  test("registers, discovers allowlisted tools, invokes, authorizes and isolates environment", async () => {
    const { app, authorized } = fixture()
    process.env["FREEHAND_HOME"] = "/tmp/should-not-leak"
    try {
      const created = await app(jsonRequest("/v1/mcp/servers", "POST", stdioConfig()))
      expect(created.status).toBe(201)
      const server = await created.json() as { id: string; hasCredential: boolean }
      expect(server.hasCredential).toBe(false)
      expect(JSON.stringify(server)).not.toContain("secretRef")

      const duplicate = await app(jsonRequest("/v1/mcp/servers", "POST", stdioConfig()))
      expect(duplicate.status).toBe(409)
      expect(await duplicate.json()).toMatchObject({ error: { code: "MCP_SERVER_EXISTS" } })

      const listed = await app(new Request("http://127.0.0.1/v1/mcp/servers", { headers }))
      expect(listed.status).toBe(200)
      expect(JSON.stringify(await listed.json())).not.toContain("secretRef")

      const tools = await app(new Request(`http://127.0.0.1/v1/mcp/servers/${server.id}/tools`, { headers }))
      expect(tools.status).toBe(200)
      const discovery = await tools.json() as { tools: Array<{ name: string }> }
      expect(discovery.tools.map((tool) => tool.name)).toEqual(["echo", "env", "fail"])

      const called = await app(jsonRequest(`/v1/mcp/servers/${server.id}/tools/call`, "POST", {
        tool: "echo", arguments: { message: "hi" },
      }))
      expect(called.status).toBe(200)
      expect(await called.json()).toMatchObject({ tool: "echo", content: 'echo:{"message":"hi"}', isError: false })
      expect(authorized).toEqual(["fixture:echo"])

      const env = await app(jsonRequest(`/v1/mcp/servers/${server.id}/tools/call`, "POST", { tool: "env" }))
      expect(await env.json()).toMatchObject({ content: "env:missing" })

      const hidden = await app(jsonRequest(`/v1/mcp/servers/${server.id}/tools/call`, "POST", { tool: "hidden" }))
      expect(hidden.status).toBe(403)
      expect(await hidden.json()).toMatchObject({ error: { code: "MCP_TOOL_NOT_ALLOWED" } })

      const failed = await app(jsonRequest(`/v1/mcp/servers/${server.id}/tools/call`, "POST", { tool: "fail" }))
      expect(failed.status).toBe(502)
      expect(await failed.json()).toMatchObject({ error: { code: "MCP_TOOL_FAILED" } })

      const badArgs = await app(jsonRequest(`/v1/mcp/servers/${server.id}/tools/call`, "POST", {
        tool: "echo", arguments: { constructor: "nope" },
      }))
      expect(badArgs.status).toBe(400)

      const disabled = await app(jsonRequest(`/v1/mcp/servers/${server.id}`, "PATCH", { enabled: false }))
      expect(disabled.status).toBe(200)
      expect(await disabled.json()).toMatchObject({ enabled: false })
      const blocked = await app(new Request(`http://127.0.0.1/v1/mcp/servers/${server.id}/tools`, { headers }))
      expect(blocked.status).toBe(409)
      expect(await blocked.json()).toMatchObject({ error: { code: "MCP_SERVER_DISABLED" } })

      const deleted = await app(new Request(`http://127.0.0.1/v1/mcp/servers/${server.id}`, { method: "DELETE", headers }))
      expect(deleted.status).toBe(200)
      expect(await deleted.json()).toMatchObject({ deleted: true })
      const missing = await app(new Request(`http://127.0.0.1/v1/mcp/servers/${server.id}/tools`, { headers }))
      expect(missing.status).toBe(404)
    } finally {
      delete process.env["FREEHAND_HOME"]
    }
  })

  test("validates definitions and fails closed without an authorizer", async () => {
    const { app } = fixture({ authorize: false })
    const bad = [
      { ...stdioConfig(), extra: true },
      { ...stdioConfig(), name: "Bad Name" },
      { ...stdioConfig(), secretRef: "vault-key" },
      { ...stdioConfig(), url: "http://127.0.0.1:1" },
      { name: "http", transport: "http", url: "http://user:pass@127.0.0.1:1", allowedTools: [] },
      { name: "http", transport: "http", url: "file:///tmp/x", allowedTools: [] },
      { name: "http", transport: "http", url: "http://127.0.0.1:1", allowedTools: ["bad tool!"] },
      { ...stdioConfig(), allowedTools: new Array<string>(65).fill("echo") },
    ]
    for (const body of bad) {
      const response = await app(jsonRequest("/v1/mcp/servers", "POST", body))
      expect(response.status).toBe(400)
    }

    const created = await app(jsonRequest("/v1/mcp/servers", "POST", stdioConfig()))
    const server = await created.json() as { id: string }
    const denied = await app(jsonRequest(`/v1/mcp/servers/${server.id}/tools/call`, "POST", { tool: "echo" }))
    expect(denied.status).toBe(403)
    expect(await denied.json()).toMatchObject({ error: { code: "MCP_APPROVAL_REQUIRED" } })
  })

  test("HTTP transport sends vault credentials and parses JSON and SSE responses", async () => {
    const seenHeaders: Array<string | null> = []
    const httpServer = Bun.serve({
      port: 0,
      hostname: "127.0.0.1",
      fetch: async (request) => {
        seenHeaders.push(request.headers.get("authorization"))
        if (request.headers.get("mcp-session-id") !== "sess-1" && request.headers.get("mcp-session-id") !== null) {
          return new Response("bad session", { status: 400 })
        }
        const body = await request.json() as { id?: number; method?: string; params?: { name?: string } }
        if (body.method === "initialize") {
          return Response.json({
            jsonrpc: "2.0", id: body.id,
            result: { protocolVersion: "2024-11-05", capabilities: {}, serverInfo: { name: "http-fixture", version: "1" } },
          }, { headers: { "mcp-session-id": "sess-1" } })
        }
        if (body.method === "notifications/initialized") {
          return new Response(null, { status: 202 })
        }
        if (body.method === "tools/list") {
          const payload = JSON.stringify({
            jsonrpc: "2.0", id: body.id,
            result: { tools: [{ name: "search", description: "HTTP search" }, { name: "other", description: "hidden" }] },
          })
          return new Response(`event: message\ndata: ${payload}\n\n`, {
            headers: { "content-type": "text/event-stream" },
          })
        }
        return Response.json({
          jsonrpc: "2.0", id: body.id,
          result: { content: [{ type: "text", text: `searched:${body.params?.name ?? ""}` }] },
        })
      },
    })
    cleanup.push(() => {
      void httpServer.stop(true)
    })

    const vault: SidecarSecretVault = {
      getSecret: async (providerId) => providerId === "mcp-key" ? { apiKey: "vault-token" } : null,
      setSecret: async () => undefined,
      deleteSecret: async () => undefined,
    }
    const { app } = fixture({ vault })
    const created = await app(jsonRequest("/v1/mcp/servers", "POST", {
      name: "remote",
      transport: "http",
      url: `http://127.0.0.1:${httpServer.port}/mcp`,
      secretRef: "mcp-key",
      allowedTools: ["search"],
    }))
    expect(created.status).toBe(201)
    const server = await created.json() as { id: string; hasCredential: boolean }
    expect(server.hasCredential).toBe(true)
    expect(JSON.stringify(server)).not.toContain("vault-token")
    expect(JSON.stringify(server)).not.toContain("mcp-key")

    const tools = await app(new Request(`http://127.0.0.1/v1/mcp/servers/${server.id}/tools`, { headers }))
    expect(tools.status).toBe(200)
    const discovered = await tools.json() as { tools: Array<{ name: string }> }
    expect(discovered.tools.map((tool) => tool.name)).toEqual(["search"])

    const called = await app(jsonRequest(`/v1/mcp/servers/${server.id}/tools/call`, "POST", {
      tool: "search", arguments: { query: "x" },
    }))
    expect(called.status).toBe(200)
    expect(await called.json()).toMatchObject({ content: "searched:search", isError: false })
    expect(seenHeaders.every((header) => header === "Bearer vault-token")).toBe(true)

    const missingSecret = await app(jsonRequest("/v1/mcp/servers", "POST", {
      name: "missing-secret",
      transport: "http",
      url: `http://127.0.0.1:${httpServer.port}/mcp`,
      secretRef: "unknown-key",
      allowedTools: ["search"],
    }))
    const missingServer = await missingSecret.json() as { id: string }
    const failedCredential = await app(jsonRequest(`/v1/mcp/servers/${missingServer.id}/tools/call`, "POST", {
      tool: "search", arguments: {},
    }))
    expect(failedCredential.status).toBe(503)
    expect(await failedCredential.json()).toMatchObject({ error: { code: "MCP_CREDENTIAL_UNAVAILABLE" } })
  })
})
