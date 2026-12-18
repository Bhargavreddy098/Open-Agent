import { createHmac, randomBytes, timingSafeEqual } from "node:crypto"
import { chmodSync, mkdirSync, writeFileSync } from "node:fs"
import { join, resolve } from "node:path"
import { ToolCallPart } from "@openagent/ai"
import {
  validateAndExecuteToolCall,
  type AgentToolRegistry,
  type ToolAuthorizationCheck,
} from "../../agent/tools.ts"
import {
  SandboxError,
  SandboxErrorCode,
  type SandboxExecutionResult,
  type SandboxSecurityPolicy,
} from "../../sandbox/backend.ts"
import { WEB_TOOL_NAMES } from "../../web/contracts.ts"
import { MCP_HOST_TOOL_NAMES } from "../../mcp/tools.ts"
import { timingSafeEqualStrings } from "./inference-bridge.ts"
import type { HarnessClock } from "./process-contracts.ts"

/**
 * Host tool bridge (016B).
 *
 * One loopback HTTP endpoint that the supervised Freehand worker calls from its
 * Python `tool_bridge.py`. It reuses the single host-authorized tool boundary
 * (`validateAndExecuteToolCall`) for the existing Hound web tools and routes
 * Bash exclusively through the host approval seam and `SandboxManager`. There is
 * no second agent loop, no native shell fallback and no direct host execution.
 */
export const TOOL_BRIDGE_ROUTE_PREFIX = "/openagent/tool"
export const TOOL_BRIDGE_BASH_PATH = `${TOOL_BRIDGE_ROUTE_PREFIX}/bash`
export const TOOL_BRIDGE_WEB_PATH = `${TOOL_BRIDGE_ROUTE_PREFIX}/web`
export const TOOL_BRIDGE_MCP_PATH = `${TOOL_BRIDGE_ROUTE_PREFIX}/mcp`

export const TOOL_BRIDGE_TOKEN_TTL_MS = 15 * 60 * 1000
export const MAX_TOOL_BRIDGE_BODY_BYTES = 1024 * 1024
export const MAX_TOOL_BRIDGE_HEADER_BYTES = 16 * 1024
export const MIN_BASH_TIMEOUT_MS = 1_000
export const HARD_MAX_BASH_TIMEOUT_MS = 120_000
export const DEFAULT_MAX_TOOL_OUTPUT_CHARS = 40_000
export const MAX_TOOL_ARTIFACT_BYTES = 2 * 1024 * 1024
export const MAX_RUN_ARTIFACT_BYTES = 4 * 1024 * 1024
export const MAX_RUN_ARTIFACT_COUNT = 16
export const MAX_BASH_COMMAND_CHARS = 32_000
export const MAX_BASH_DESCRIPTION_CHARS = 2_000

const TOOL_BRIDGE_TOKEN_DOMAIN = "openagent:tool-bridge-token:v1"
const RUN_ID_PATTERN = /^[a-zA-Z0-9_-]{1,64}$/
const ALLOWED_WEB_TOOL_NAMES: ReadonlyArray<string> = [
  WEB_TOOL_NAMES.webSearch,
  WEB_TOOL_NAMES.webFetch,
  WEB_TOOL_NAMES.webCrawl,
]

const defaultClock: HarnessClock = {
  now: () => Date.now(),
  setTimeout: (callback, delayMs) => globalThis.setTimeout(callback, delayMs),
  clearTimeout: (handle) => globalThis.clearTimeout(handle),
}

export type ToolBridgeErrorCode =
  | "ROUTE_FORBIDDEN"
  | "METHOD_NOT_ALLOWED"
  | "AUTH_INVALID"
  | "TOKEN_EXPIRED"
  | "INVALID_REQUEST"
  | "PAYLOAD_TOO_LARGE"
  | "APPROVAL_DENIED"
  | "SANDBOX_UNAVAILABLE"
  | "TOOL_UNAVAILABLE"
  | "EXECUTION_FAILED"
  | "BRIDGE_CLOSED"

export class ToolBridgeError extends Error {
  readonly status: number
  readonly code: ToolBridgeErrorCode

  constructor(status: number, code: ToolBridgeErrorCode, message: string, options?: { cause?: unknown }) {
    super(message, options)
    this.name = "ToolBridgeError"
    this.status = status
    this.code = code
  }
}

export interface ToolBridgeToken {
  readonly token: string
  readonly expiresAt: number
}

export interface ToolBridgeApprovalRequest {
  readonly runId: string
  readonly tool: "bash"
  readonly command: string
  readonly description: string
  readonly timeoutMs: number
}

export type ToolBridgeApprovalDecision = "approve" | "deny"
export type ToolBridgeApprovalFn = (
  request: ToolBridgeApprovalRequest,
) => Promise<ToolBridgeApprovalDecision> | ToolBridgeApprovalDecision

export interface ToolBridgeSandbox {
  executeInRun(
    runId: string,
    command: ReadonlyArray<string>,
    cwd?: string,
    timeoutMs?: number,
    signal?: AbortSignal,
  ): Promise<SandboxExecutionResult>
  getDefaultPolicy(): SandboxSecurityPolicy
}

export interface ToolBridgeOptions {
  readonly hostSessionSecret: string
  readonly runId: string
  readonly sandbox?: ToolBridgeSandbox
  readonly toolRegistry?: AgentToolRegistry
  readonly artifactDirectory?: string
  readonly requestApproval?: ToolBridgeApprovalFn
  readonly authorizeToolCall?: ToolAuthorizationCheck
  readonly maxOutputChars?: number
  readonly maxTimeoutMs?: number
  readonly clock?: HarnessClock
}

export interface ToolBridgeHandle {
  readonly url: string
  readonly port: number
  readonly token: string
  readonly expiresAt: number
  close(): Promise<void>
}

const isPlainObject = (value: unknown): value is Record<string, unknown> => {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false
  }
  const proto = Object.getPrototypeOf(value) as object | null
  return proto === Object.prototype || proto === null
}

const lengthDelimitedPart = (value: Buffer | string): Buffer => {
  const bytes = typeof value === "string" ? Buffer.from(value, "utf8") : value
  const length = Buffer.allocUnsafe(4)
  length.writeUInt32BE(bytes.byteLength, 0)
  return Buffer.concat([length, bytes])
}

export const issueToolBridgeToken = (
  hostSessionSecret: string,
  params: {
    readonly runId: string
    readonly clock?: HarnessClock
    readonly nonce?: Uint8Array
  },
): ToolBridgeToken => {
  if (hostSessionSecret.trim().length === 0) {
    throw new ToolBridgeError(401, "AUTH_INVALID", "Missing host session secret")
  }
  if (!RUN_ID_PATTERN.test(params.runId)) {
    throw new ToolBridgeError(400, "INVALID_REQUEST", "Invalid tool bridge run ID")
  }
  const clock = params.clock ?? defaultClock
  const nonce = params.nonce ?? new Uint8Array(randomBytes(32))
  if (nonce.byteLength !== 32) {
    throw new ToolBridgeError(400, "INVALID_REQUEST", "Tool bridge nonce must be 32 bytes")
  }
  const expiresAt = clock.now() + TOOL_BRIDGE_TOKEN_TTL_MS
  const input = Buffer.concat([
    lengthDelimitedPart(TOOL_BRIDGE_TOKEN_DOMAIN),
    lengthDelimitedPart(params.runId),
    lengthDelimitedPart(Buffer.from(nonce)),
    lengthDelimitedPart(String(expiresAt)),
  ])
  const token = createHmac("sha256", Buffer.from(hostSessionSecret, "utf8"))
    .update(input)
    .digest("base64url")
  return { token, expiresAt }
}

const verifyBearer = (authorizationHeader: string | null, expectedToken: string): boolean => {
  if (authorizationHeader === null || authorizationHeader.includes(",")) {
    return false
  }
  if (!authorizationHeader.startsWith("Bearer ")) {
    return false
  }
  return timingSafeEqualStrings(authorizationHeader.slice("Bearer ".length), expectedToken)
}

const jsonErrorResponse = (status: number, code: ToolBridgeErrorCode, message: string): Response =>
  new Response(JSON.stringify({ error: { code, message } }), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8" },
  })

const jsonResponse = (body: unknown): Response =>
  new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json; charset=utf-8" },
  })

interface ParsedBashRequest {
  readonly command: string
  readonly description: string
  readonly timeoutMs: number
  readonly timeoutClamped: boolean
}

const parseBashRequest = (
  raw: unknown,
  minTimeoutMs: number,
  maxTimeoutMs: number,
): ParsedBashRequest => {
  if (!isPlainObject(raw)) {
    throw new ToolBridgeError(400, "INVALID_REQUEST", "Bash request body must be a JSON object")
  }
  for (const key of Object.keys(raw)) {
    if (key !== "command" && key !== "description" && key !== "timeout_s") {
      throw new ToolBridgeError(400, "INVALID_REQUEST", `Unknown property "${key}"`)
    }
  }
  const command = raw.command
  if (typeof command !== "string" || command.trim().length === 0) {
    throw new ToolBridgeError(400, "INVALID_REQUEST", 'Property "command" must be a non-empty string')
  }
  if (command.length > MAX_BASH_COMMAND_CHARS) {
    throw new ToolBridgeError(400, "INVALID_REQUEST", 'Property "command" is too long')
  }
  const description = raw.description
  if (typeof description !== "string" || description.trim().length === 0) {
    throw new ToolBridgeError(400, "INVALID_REQUEST", 'Property "description" must be a non-empty string')
  }
  if (description.length > MAX_BASH_DESCRIPTION_CHARS) {
    throw new ToolBridgeError(400, "INVALID_REQUEST", 'Property "description" is too long')
  }
  let requestedTimeoutMs = maxTimeoutMs
  if (raw.timeout_s !== undefined) {
    const seconds = raw.timeout_s
    if (typeof seconds !== "number" || !Number.isFinite(seconds) || seconds < 1 || seconds > 86_400) {
      throw new ToolBridgeError(
        400,
        "INVALID_REQUEST",
        'Property "timeout_s" must be a number of seconds between 1 and 86400',
      )
    }
    requestedTimeoutMs = Math.round(seconds * 1000)
  }
  const clampedTimeoutMs = Math.min(Math.max(requestedTimeoutMs, minTimeoutMs), maxTimeoutMs)
  return {
    command,
    description,
    timeoutMs: clampedTimeoutMs,
    timeoutClamped: clampedTimeoutMs !== requestedTimeoutMs,
  }
}

interface ParsedWebRequest {
  readonly name: string
  readonly input: unknown
  readonly callId: string
}

const parseToolRequest = (
  raw: unknown,
  allowedNames: ReadonlyArray<string>,
  prefix: string,
  boundary: string,
): ParsedWebRequest => {
  if (!isPlainObject(raw)) {
    throw new ToolBridgeError(400, "INVALID_REQUEST", `${boundary} tool request body must be a JSON object`)
  }
  for (const key of Object.keys(raw)) {
    if (key !== "name" && key !== "input" && key !== "callId") {
      throw new ToolBridgeError(400, "INVALID_REQUEST", `Unknown property "${key}"`)
    }
  }
  const name = raw.name
  if (typeof name !== "string" || !allowedNames.includes(name)) {
    throw new ToolBridgeError(403, "TOOL_UNAVAILABLE", `Tool is not exposed through the ${boundary} tool boundary`)
  }
  const callId =
    typeof raw.callId === "string" && raw.callId.trim().length > 0
      ? raw.callId.trim()
      : `${prefix}-${crypto.randomUUID()}`
  return { name, input: raw.input, callId }
}

const parseWebRequest = (raw: unknown): ParsedWebRequest =>
  parseToolRequest(raw, ALLOWED_WEB_TOOL_NAMES, "web", "web")

const parseMcpRequest = (raw: unknown): ParsedWebRequest =>
  parseToolRequest(raw, Object.values(MCP_HOST_TOOL_NAMES), "mcp", "MCP")

const boundArtifactContent = (text: string): Buffer => {
  const data = Buffer.from(text, "utf8")
  if (data.byteLength <= MAX_TOOL_ARTIFACT_BYTES) {
    return data
  }
  const half = Math.floor(MAX_TOOL_ARTIFACT_BYTES / 2)
  const omitted = data.byteLength - half * 2
  const marker = Buffer.from(`\n…[${omitted} bytes omitted from artifact]…\n`, "utf8")
  return Buffer.concat([data.subarray(0, half), marker, data.subarray(data.byteLength - half)])
}

const middleTruncateOutput = (
  text: string,
  maxChars: number,
  artifactName: string | null,
): { readonly output: string; readonly truncated: boolean } => {
  if (text.length <= maxChars) {
    return { output: text, truncated: false }
  }
  const head = Math.floor(maxChars / 2)
  const tail = maxChars - head
  const removed = text.length - head - tail
  const where = artifactName !== null
    ? `; full output saved as artifact ${artifactName}`
    : "; full output artifact unavailable"
  return {
    output: `${text.slice(0, head)}\n…[${removed} chars truncated${where}]…\n${text.slice(text.length - tail)}`,
    truncated: true,
  }
}

const combinedOutput = (result: SandboxExecutionResult): string => {
  const stdout = result.stdout ?? ""
  const stderr = result.stderr ?? ""
  if (stdout.length === 0) return stderr
  if (stderr.length === 0) return stdout
  return `${stdout}\n${stderr}`
}

const sandboxErrorResponse = (error: SandboxError): Response => {
  switch (error.code) {
    case SandboxErrorCode.PolicyViolation:
      return jsonErrorResponse(403, "APPROVAL_DENIED", "Sandbox policy rejected the command")
    case SandboxErrorCode.EngineUnavailable:
      return jsonErrorResponse(503, "SANDBOX_UNAVAILABLE", "Sandbox engine is unavailable")
    case SandboxErrorCode.ContainerNotFound:
    case SandboxErrorCode.Disposed:
      return jsonErrorResponse(409, "SANDBOX_UNAVAILABLE", "No active sandbox container for this run")
    case SandboxErrorCode.TimeoutExceeded:
      return jsonErrorResponse(504, "EXECUTION_FAILED", "Sandbox run exceeded its lifetime")
    case SandboxErrorCode.Aborted:
      return jsonErrorResponse(499, "BRIDGE_CLOSED", "Tool execution was cancelled")
    default:
      return jsonErrorResponse(502, "EXECUTION_FAILED", "Sandbox execution failed")
  }
}

/**
 * Starts the per-run loopback tool bridge. Without an approval callback every
 * Bash request is denied (fail-closed) until the 016C permission engine wires
 * real decisions; the default sandbox policy bounds timeouts and output.
 */
export function createToolBridge(options: ToolBridgeOptions): ToolBridgeHandle {
  if (options.hostSessionSecret.trim().length === 0) {
    throw new ToolBridgeError(401, "AUTH_INVALID", "Missing host session secret")
  }
  if (!RUN_ID_PATTERN.test(options.runId)) {
    throw new ToolBridgeError(400, "INVALID_REQUEST", "Invalid tool bridge run ID")
  }
  const clock = options.clock ?? defaultClock
  const token = issueToolBridgeToken(options.hostSessionSecret, {
    runId: options.runId,
    clock,
  })
  const maxOutputChars = Math.max(
    1_000,
    Math.trunc(options.maxOutputChars ?? DEFAULT_MAX_TOOL_OUTPUT_CHARS),
  )
  const sandboxPolicyTimeoutMs = options.sandbox?.getDefaultPolicy().commandTimeoutMs
  const maxTimeoutMs = Math.min(
    HARD_MAX_BASH_TIMEOUT_MS,
    Math.max(
      MIN_BASH_TIMEOUT_MS,
      Math.trunc(options.maxTimeoutMs ?? sandboxPolicyTimeoutMs ?? HARD_MAX_BASH_TIMEOUT_MS),
    ),
  )
  const artifactRoot =
    options.artifactDirectory !== undefined
      ? resolve(options.artifactDirectory, options.runId)
      : undefined
  let artifactCount = 0
  let artifactBytes = 0
  let closed = false
  const activeControllers = new Set<AbortController>()

  const persistArtifact = (content: string): string | null => {
    if (artifactRoot === undefined) {
      return null
    }
    if (artifactCount >= MAX_RUN_ARTIFACT_COUNT) {
      return null
    }
    const data = boundArtifactContent(content)
    if (artifactBytes + data.byteLength > MAX_RUN_ARTIFACT_BYTES) {
      return null
    }
    const name = `tool-output-${String(artifactCount + 1).padStart(4, "0")}.log`
    try {
      mkdirSync(artifactRoot, { recursive: true, mode: 0o700 })
      chmodSync(artifactRoot, 0o700)
      const target = join(artifactRoot, name)
      writeFileSync(target, data, { mode: 0o600 })
      artifactCount += 1
      artifactBytes += data.byteLength
      return name
    } catch {
      return null
    }
  }

  const authorizeRequest = (request: Request, url: URL, serverPort: number): Response | null => {
    if (closed) {
      return jsonErrorResponse(403, "BRIDGE_CLOSED", "Tool bridge is closed")
    }
    if (url.search !== "") {
      return jsonErrorResponse(403, "ROUTE_FORBIDDEN", "Query parameters are forbidden")
    }
    const hostHeader = request.headers.get("host")
    const expectedHost = `127.0.0.1:${serverPort}`
    if (hostHeader !== null && hostHeader !== expectedHost && hostHeader !== `localhost:${serverPort}`) {
      return jsonErrorResponse(403, "ROUTE_FORBIDDEN", "Unexpected Host header")
    }
    let headerSize = 0
    request.headers.forEach((value, key) => {
      headerSize += key.length + value.length + 4
    })
    if (headerSize > MAX_TOOL_BRIDGE_HEADER_BYTES) {
      return jsonErrorResponse(413, "PAYLOAD_TOO_LARGE", "Headers exceed 16 KiB")
    }
    if (request.headers.get("content-encoding") !== null) {
      return jsonErrorResponse(400, "INVALID_REQUEST", "Compressed requests are forbidden")
    }
    const sessionHeader = request.headers.get("x-openagent-session")
    if (
      sessionHeader === null ||
      sessionHeader.includes(",") ||
      !timingSafeEqualStrings(sessionHeader, options.hostSessionSecret)
    ) {
      return jsonErrorResponse(401, "AUTH_INVALID", "Missing or invalid host session header")
    }
    if (!verifyBearer(request.headers.get("authorization"), token.token)) {
      return jsonErrorResponse(401, "AUTH_INVALID", "Missing or invalid tool bridge token")
    }
    if (clock.now() >= token.expiresAt) {
      return jsonErrorResponse(403, "TOKEN_EXPIRED", "Tool bridge token has expired")
    }
    return null
  }

  const readBoundedBody = async (request: Request): Promise<unknown> => {
    const contentLength = request.headers.get("content-length")
    if (contentLength !== null) {
      const parsed = Number.parseInt(contentLength, 10)
      if (!Number.isSafeInteger(parsed) || parsed < 0 || parsed > MAX_TOOL_BRIDGE_BODY_BYTES) {
        throw new ToolBridgeError(413, "PAYLOAD_TOO_LARGE", "Request body exceeds 1 MiB")
      }
    }
    const buffer = Buffer.from(await request.arrayBuffer())
    if (buffer.byteLength > MAX_TOOL_BRIDGE_BODY_BYTES) {
      throw new ToolBridgeError(413, "PAYLOAD_TOO_LARGE", "Request body exceeds 1 MiB")
    }
    if (buffer.byteLength === 0) {
      throw new ToolBridgeError(400, "INVALID_REQUEST", "Request body is required")
    }
    try {
      return JSON.parse(buffer.toString("utf8")) as unknown
    } catch {
      throw new ToolBridgeError(400, "INVALID_REQUEST", "Request body must be valid JSON")
    }
  }

  const executeBash = async (request: Request): Promise<Response> => {
    const parsed = parseBashRequest(await readBoundedBody(request), MIN_BASH_TIMEOUT_MS, maxTimeoutMs)
    if (options.sandbox === undefined) {
      return jsonErrorResponse(403, "SANDBOX_UNAVAILABLE", "No sandbox is wired for this run")
    }
    let approval: ToolBridgeApprovalDecision = "deny"
    if (options.requestApproval !== undefined) {
      try {
        approval = await options.requestApproval({
          runId: options.runId,
          tool: "bash",
          command: parsed.command,
          description: parsed.description,
          timeoutMs: parsed.timeoutMs,
        })
      } catch {
        approval = "deny"
      }
    }
    if (approval !== "approve") {
      return jsonErrorResponse(403, "APPROVAL_DENIED", "Bash execution was not approved")
    }
    const controller = new AbortController()
    activeControllers.add(controller)
    const abortFromRequest = (): void => {
      controller.abort(request.signal.reason)
    }
    request.signal.addEventListener("abort", abortFromRequest, { once: true })
    try {
      if (request.signal.aborted) {
        throw new ToolBridgeError(499, "BRIDGE_CLOSED", "Tool execution was cancelled")
      }
      const result = await options.sandbox.executeInRun(
        options.runId,
        ["/bin/bash", "-lc", parsed.command],
        undefined,
        parsed.timeoutMs,
        controller.signal,
      )
      const rawOutput = combinedOutput(result)
      const artifactName = rawOutput.length > maxOutputChars ? persistArtifact(rawOutput) : null
      const bounded = middleTruncateOutput(rawOutput, maxOutputChars, artifactName)
      return jsonResponse({
        exitCode: result.exitCode,
        output: bounded.output,
        truncated: bounded.truncated,
        artifact: artifactName,
        timedOut: result.timedOut,
        durationMs: result.durationMs,
        timeoutMs: parsed.timeoutMs,
        timeoutClamped: parsed.timeoutClamped,
      })
    } finally {
      activeControllers.delete(controller)
      request.signal.removeEventListener("abort", abortFromRequest)
    }
  }

  const executeHostTool = async (
    request: Request,
    parsed: ParsedWebRequest,
    allowedNames: ReadonlySet<string>,
    missingLabel: string,
  ): Promise<Response> => {
    if (options.toolRegistry === undefined) {
      return jsonErrorResponse(403, "TOOL_UNAVAILABLE", "Host tool registry is unavailable")
    }
    if (!options.toolRegistry.has(parsed.name)) {
      return jsonErrorResponse(404, "TOOL_UNAVAILABLE", `Requested ${missingLabel} tool is not available`)
    }
    const controller = new AbortController()
    activeControllers.add(controller)
    const abortFromRequest = (): void => {
      controller.abort(request.signal.reason)
    }
    request.signal.addEventListener("abort", abortFromRequest, { once: true })
    try {
      const result = await validateAndExecuteToolCall(
        ToolCallPart.make({ id: parsed.callId, name: parsed.name, input: parsed.input }),
        options.toolRegistry,
        allowedNames,
        controller.signal,
        undefined,
        options.authorizeToolCall,
      )
      return jsonResponse({
        ok: result.isError !== true,
        output: result.output,
        isError: result.isError === true,
      })
    } finally {
      activeControllers.delete(controller)
      request.signal.removeEventListener("abort", abortFromRequest)
    }
  }

  const executeWebTool = async (request: Request): Promise<Response> => {
    const parsed = parseWebRequest(await readBoundedBody(request))
    return await executeHostTool(request, parsed, new Set(ALLOWED_WEB_TOOL_NAMES), "web")
  }

  const executeMcpTool = async (request: Request): Promise<Response> => {
    const parsed = parseMcpRequest(await readBoundedBody(request))
    return await executeHostTool(request, parsed, new Set(Object.values(MCP_HOST_TOOL_NAMES)), "MCP")
  }

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(request) {
      const url = new URL(request.url)
      const serverPort = server.port ?? 0
      if (
        url.pathname !== TOOL_BRIDGE_BASH_PATH &&
        url.pathname !== TOOL_BRIDGE_WEB_PATH &&
        url.pathname !== TOOL_BRIDGE_MCP_PATH
      ) {
        return jsonErrorResponse(404, "ROUTE_FORBIDDEN", "Unknown tool bridge route")
      }
      if (request.method !== "POST") {
        return jsonErrorResponse(405, "METHOD_NOT_ALLOWED", "Only POST is allowed")
      }
      const authFailure = authorizeRequest(request, url, serverPort)
      if (authFailure !== null) {
        return authFailure
      }
      try {
        if (url.pathname === TOOL_BRIDGE_BASH_PATH) {
          return await executeBash(request)
        }
        if (url.pathname === TOOL_BRIDGE_MCP_PATH) {
          return await executeMcpTool(request)
        }
        return await executeWebTool(request)
      } catch (error: unknown) {
        if (error instanceof ToolBridgeError) {
          return jsonErrorResponse(error.status, error.code, error.message)
        }
        if (error instanceof SandboxError) {
          return sandboxErrorResponse(error)
        }
        return jsonErrorResponse(500, "EXECUTION_FAILED", "Tool bridge execution failed")
      }
    },
  })

  const port = server.port ?? 0
  return {
    url: `http://127.0.0.1:${port}`,
    port,
    token: token.token,
    expiresAt: token.expiresAt,
    close: async () => {
      if (closed) return
      closed = true
      for (const controller of activeControllers) {
        if (!controller.signal.aborted) {
          controller.abort(new Error("Tool bridge closed"))
        }
      }
      activeControllers.clear()
      await server.stop(true)
    },
  }
}
