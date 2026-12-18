import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { ToolCallPart } from "@openagent/ai"
import {
  AgentToolRegistry,
  validateAndExecuteToolCall,
  type ToolAuthorizationCheck,
} from "../../src/agent/tools.ts"
import {
  TOOL_BRIDGE_MCP_PATH,
  createToolBridge,
} from "../../src/harness/freehand/index.ts"
import { createMcpRegistry } from "../../src/mcp/index.ts"
import { MCP_HOST_TOOL_NAMES, createMcpHostTools } from "../../src/mcp/tools.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { SYNTHETIC_HOST_SESSION_SECRET } from "../fixtures/freehand.ts"

const cleanup: Array<() => Promise<void> | void> = []
afterEach(async () => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) await fn()
  }
})

const fixturePath = resolve(import.meta.dir, "..", "fixtures", "mcp-stdio-server.ts")

const setup = () => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-mcp-tools-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const lifecycle = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => lifecycle.close())
  const mcp = createMcpRegistry({ store: lifecycle })
  const server = mcp.createServer({
    name: "fixture",
    transport: "stdio",
    command: process.execPath,
    args: [fixturePath],
    allowedTools: ["echo", "env"],
  })
  const tools = new AgentToolRegistry(createMcpHostTools(mcp))
  return { mcp, server, tools }
}

const allow: ToolAuthorizationCheck = () => ({ allow: true })
const signal = new AbortController().signal

const call = (name: string, input: unknown, id = "call-1") =>
  ToolCallPart.make({ id, name, input })

describe("5.19 MCP host tools and Freehand bridge binding", () => {
  test("host tools fail closed without an authorization decision and work after allow", async () => {
    const { server, tools } = setup()

    const unapproved = await validateAndExecuteToolCall(
      call(MCP_HOST_TOOL_NAMES.listTools, {}),
      tools,
      new Set(Object.values(MCP_HOST_TOOL_NAMES)),
      signal,
    )
    expect(unapproved.isError).toBe(true)
    expect(JSON.stringify(unapproved.output)).toContain("requires host approval")

    const servers = await validateAndExecuteToolCall(
      call(MCP_HOST_TOOL_NAMES.listTools, {}),
      tools,
      new Set(Object.values(MCP_HOST_TOOL_NAMES)),
      signal,
      undefined,
      allow,
    )
    expect(servers.isError).toBe(false)
    expect(JSON.stringify(servers.output)).toContain("\"name\":\"fixture\"")
    expect(JSON.stringify(servers.output)).toContain("\"allowedTools\":[\"echo\",\"env\"]")

    const discovered = await validateAndExecuteToolCall(
      call(MCP_HOST_TOOL_NAMES.listTools, { server: "fixture" }),
      tools,
      new Set(Object.values(MCP_HOST_TOOL_NAMES)),
      signal,
      undefined,
      allow,
    )
    expect(discovered.isError).toBe(false)
    expect(JSON.stringify(discovered.output)).toContain("\"name\":\"echo\"")
    expect(JSON.stringify(discovered.output)).not.toContain("\"name\":\"hidden\"")

    const invoked = await validateAndExecuteToolCall(
      call(MCP_HOST_TOOL_NAMES.callTool, { server: server.id, tool: "echo", arguments: { message: "hi" } }),
      tools,
      new Set(Object.values(MCP_HOST_TOOL_NAMES)),
      signal,
      undefined,
      allow,
    )
    expect(invoked.isError).toBe(false)
    expect(invoked.output).toMatchObject({ serverId: server.id, tool: "echo", content: 'echo:{"message":"hi"}', isError: false })

    const hidden = await validateAndExecuteToolCall(
      call(MCP_HOST_TOOL_NAMES.callTool, { server: "fixture", tool: "hidden", arguments: {} }),
      tools,
      new Set(Object.values(MCP_HOST_TOOL_NAMES)),
      signal,
      undefined,
      allow,
    )
    expect(hidden.isError).toBe(true)
    expect(JSON.stringify(hidden.output)).toContain("allowlist")

    const invalid = await validateAndExecuteToolCall(
      call(MCP_HOST_TOOL_NAMES.callTool, { server: "fixture", tool: "echo", arguments: { constructor: "x" } }),
      tools,
      new Set(Object.values(MCP_HOST_TOOL_NAMES)),
      signal,
      undefined,
      allow,
    )
    expect(invalid.isError).toBe(true)

    const unknownServer = await validateAndExecuteToolCall(
      call(MCP_HOST_TOOL_NAMES.callTool, { server: "missing", tool: "echo", arguments: {} }),
      tools,
      new Set(Object.values(MCP_HOST_TOOL_NAMES)),
      signal,
      undefined,
      allow,
    )
    expect(unknownServer.isError).toBe(true)
    expect(JSON.stringify(unknownServer.output)).toContain("not found or is disabled")
  })

  test("Freehand tool bridge MCP route enforces the host authorization seam", async () => {
    const { server, tools } = setup()
    const bridge = createToolBridge({
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      runId: "mcp-bridge-run",
      toolRegistry: tools,
    })
    cleanup.push(() => bridge.close())
    const headers = {
      "Content-Type": "application/json",
      Authorization: `Bearer ${bridge.token}`,
      "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
    }
    const post = (body: unknown) => fetch(`${bridge.url}${TOOL_BRIDGE_MCP_PATH}`, {
      method: "POST",
      headers,
      body: JSON.stringify(body),
    })

    const denied = await post({
      name: MCP_HOST_TOOL_NAMES.callTool,
      input: { server: server.id, tool: "echo", arguments: { message: "blocked" } },
      callId: "mcp-1",
    })
    expect(denied.status).toBe(200)
    expect(await denied.json()).toMatchObject({ ok: false, isError: true })
    expect(JSON.stringify(await post({
      name: MCP_HOST_TOOL_NAMES.listTools,
      input: {},
      callId: "mcp-2",
    }).then((response) => response.json()))).toContain("requires host approval")

    const wrongTool = await post({ name: "fixture_echo", input: {}, callId: "mcp-3" })
    expect(wrongTool.status).toBe(403)
    expect(await wrongTool.json()).toMatchObject({ error: { code: "TOOL_UNAVAILABLE" } })

    const allowBridge = createToolBridge({
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      runId: "mcp-bridge-run-2",
      toolRegistry: tools,
      authorizeToolCall: allow,
    })
    cleanup.push(() => allowBridge.close())
    const allowedHeaders = { ...headers, Authorization: `Bearer ${allowBridge.token}` }
    const allowed = await fetch(`${allowBridge.url}${TOOL_BRIDGE_MCP_PATH}`, {
      method: "POST",
      headers: allowedHeaders,
      body: JSON.stringify({
        name: MCP_HOST_TOOL_NAMES.callTool,
        input: { server: server.id, tool: "echo", arguments: { message: "ok" } },
        callId: "mcp-4",
      }),
    })
    expect(allowed.status).toBe(200)
    expect(await allowed.json()).toMatchObject({
      ok: true,
      isError: false,
      output: { tool: "echo", content: 'echo:{"message":"ok"}', isError: false },
    })
  })
})
