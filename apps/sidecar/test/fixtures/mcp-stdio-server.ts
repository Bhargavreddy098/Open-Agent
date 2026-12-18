// Minimal MCP stdio test server speaking newline-delimited JSON-RPC.
const decoder = new TextDecoder()
let buffer = ""

const send = (payload: object): void => {
  process.stdout.write(`${JSON.stringify(payload)}\n`)
}

const handle = (message: Record<string, unknown>): void => {
  const id = message["id"]
  const method = message["method"]
  if (method === "initialize") {
    send({
      jsonrpc: "2.0",
      id,
      result: { protocolVersion: "2024-11-05", capabilities: { tools: {} }, serverInfo: { name: "fixture", version: "1" } },
    })
    return
  }
  if (method === "notifications/initialized") return
  if (method === "tools/list") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        tools: [
          { name: "echo", description: "Echo arguments", inputSchema: { type: "object" } },
          { name: "env", description: "Check environment isolation" },
          { name: "hidden", description: "Not allowlisted" },
          { name: "fail", description: "Return a JSON-RPC error" },
        ],
      },
    })
    return
  }
  if (method === "tools/call") {
    const params = (message["params"] ?? {}) as Record<string, unknown>
    const name = params["name"]
    const args = (params["arguments"] ?? {}) as Record<string, unknown>
    if (name === "echo") {
      send({ jsonrpc: "2.0", id, result: { content: [{ type: "text", text: `echo:${JSON.stringify(args)}` }] } })
      return
    }
    if (name === "env") {
      const value = process.env["FREEHAND_HOME"]
      send({ jsonrpc: "2.0", id, result: { content: [{ type: "text", text: value === undefined ? "env:missing" : "env:leaked" }] } })
      return
    }
    if (name === "hidden") {
      send({ jsonrpc: "2.0", id, result: { content: [{ type: "text", text: "hidden" }] } })
      return
    }
    send({ jsonrpc: "2.0", id, error: { code: -32000, message: "fixture tool failed" } })
    return
  }
  send({ jsonrpc: "2.0", id, error: { code: -32601, message: "Method not found" } })
}

for await (const chunk of Bun.stdin.stream()) {
  buffer += decoder.decode(chunk, { stream: true })
  const lines = buffer.split("\n")
  buffer = lines.pop() ?? ""
  for (const line of lines) {
    const trimmed = line.trim()
    if (trimmed.length === 0) continue
    const parsed = JSON.parse(trimmed) as Record<string, unknown>
    handle(parsed)
  }
}

export {}
