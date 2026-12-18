import {
  ToolDefinition as SdkToolDefinition,
  ToolResultPart as SdkToolResultPart,
  type ToolCallPart,
  type ToolResultPart,
} from "@openagent/ai"
import { SidecarRequestError } from "../http/errors.ts"

export type AgentSdkToolDefinition = ReturnType<typeof SdkToolDefinition.make>

const INVALID_TOOL_JSON_SYMBOL = Symbol.for("@openagent/ai/invalid-tool-json")

export type ToolInputParseResult =
  | { readonly ok: true; readonly value: unknown }
  | { readonly ok: false; readonly error: string }

export interface HostAgentToolContext {
  readonly signal: AbortSignal
  readonly callId?: string
  /** True only after the host authorization seam returned allow for this call. */
  readonly authorized?: boolean
}

export const AGENT_TOOL_CAPABILITY_KINDS = [
  "host-fixture",
  "host-network",
  "host-mcp",
  "sandbox",
] as const

export type AgentToolCapabilityKind = (typeof AGENT_TOOL_CAPABILITY_KINDS)[number]

/**
 * Declares the execution capability a tool needs. This metadata is structural:
 * the architecture gate and the registry enforce readiness from it, never from
 * the name of the variable a tool happens to be registered from. It is a
 * declaration of resource class, not a runtime authorization grant.
 */
export interface AgentToolCapability {
  readonly kind: AgentToolCapabilityKind
}

export interface HostAgentTool {
  readonly name: string
  readonly description: string
  readonly parameters: Record<string, unknown>
  readonly capability: AgentToolCapability
  readonly parseInput: (raw: unknown) => ToolInputParseResult
  readonly execute: (input: unknown, context: HostAgentToolContext) => Promise<unknown>
}

export interface ToolAuthorizationDecision {
  readonly allow: boolean
  readonly reason?: string
}

/**
 * Host authorization seam consulted after argument validation and before
 * execution. It is supplied by the run composition, never by the model.
 */
export type ToolAuthorizationCheck = (
  call: ToolCallPart,
  tool: HostAgentTool,
  parsedInput: unknown,
  signal: AbortSignal,
) => Promise<ToolAuthorizationDecision> | ToolAuthorizationDecision

const isKnownCapabilityKind = (value: unknown): value is AgentToolCapabilityKind =>
  typeof value === "string" && (AGENT_TOOL_CAPABILITY_KINDS as ReadonlyArray<string>).includes(value)

const assertToolCapability = (toolName: string, capability: unknown): AgentToolCapability => {
  if (typeof capability !== "object" || capability === null) {
    throw new Error(`Agent tool "${toolName}" must declare execution capability metadata`)
  }
  const kind = (capability as { readonly kind?: unknown }).kind
  if (!isKnownCapabilityKind(kind)) {
    throw new Error(`Agent tool "${toolName}" declares an unknown execution capability kind`)
  }
  return { kind }
}

const isPlainObject = (value: unknown): value is Record<string, unknown> => {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false
  }
  const proto = Object.getPrototypeOf(value) as object | null
  return proto === Object.prototype || proto === null
}

export const createAbortError = (reason?: unknown): Error => {
  if (reason instanceof Error) {
    return reason
  }
  const message =
    typeof reason === "string" && reason.trim().length > 0 ? reason : "Operation aborted"
  return new DOMException(message, "AbortError")
}

const waitWithAbort = async (delayMs: number, signal: AbortSignal): Promise<void> => {
  if (signal.aborted) {
    throw createAbortError(signal.reason)
  }
  if (delayMs <= 0) {
    return
  }

  let timer: ReturnType<typeof setTimeout> | undefined
  let onAbort: (() => void) | undefined

  try {
    await new Promise<void>((resolve, reject) => {
      onAbort = (): void => {
        reject(createAbortError(signal.reason))
      }
      signal.addEventListener("abort", onAbort, { once: true })
      timer = setTimeout(() => {
        resolve()
      }, delayMs)
    })
  } finally {
    if (timer !== undefined) {
      clearTimeout(timer)
      timer = undefined
    }
    if (onAbort !== undefined) {
      signal.removeEventListener("abort", onAbort)
      onAbort = undefined
    }
  }
}

export class AgentToolRegistry {
  private readonly tools = new Map<string, HostAgentTool>()

  constructor(initialTools?: ReadonlyArray<HostAgentTool>) {
    for (const tool of initialTools ?? []) {
      this.register(tool)
    }
  }

  register(tool: HostAgentTool): void {
    const trimmed = tool.name.trim()
    if (trimmed.length === 0 || trimmed !== tool.name) {
      throw new Error(`Invalid agent tool name "${tool.name}"`)
    }
    assertToolCapability(tool.name, (tool as { readonly capability?: unknown }).capability)
    this.tools.set(tool.name, tool)
  }

  get(name: string): HostAgentTool | undefined {
    return this.tools.get(name)
  }

  has(name: string): boolean {
    return this.tools.has(name)
  }

  list(): ReadonlyArray<HostAgentTool> {
    return Array.from(this.tools.values())
  }

  toToolDefinitions(allowedNames?: ReadonlyArray<string>): ReadonlyArray<AgentSdkToolDefinition> {
    const selected: Array<HostAgentTool> = []
    if (allowedNames !== undefined) {
      const seen = new Set<string>()
      for (const name of allowedNames) {
        if (seen.has(name)) {
          continue
        }
        seen.add(name)
        const tool = this.tools.get(name)
        if (!tool) {
          throw new SidecarRequestError(400, "INVALID_REQUEST", `Unknown tool "${name}"`)
        }
        selected.push(tool)
      }
    } else {
      selected.push(...this.tools.values())
    }

    return selected.map((tool) =>
      SdkToolDefinition.make({
        name: tool.name,
        description: tool.description,
        parameters: tool.parameters,
      }),
    )
  }
}

interface FixtureEchoInput {
  readonly text: string
  readonly delayMs?: number
}

const isFixtureEchoInput = (value: unknown): value is FixtureEchoInput =>
  isPlainObject(value) &&
  typeof value.text === "string" &&
  (value.delayMs === undefined ||
    (typeof value.delayMs === "number" &&
      Number.isInteger(value.delayMs) &&
      value.delayMs >= 0 &&
      value.delayMs <= 5000))

export const fixtureEchoTool: HostAgentTool = {
  name: "fixture_echo",
  description: "Deterministic test fixture tool that echoes input text.",
  capability: { kind: "host-fixture" },
  parameters: {
    type: "object",
    properties: {
      text: { type: "string" },
      delayMs: { type: "integer", minimum: 0, maximum: 5000 },
    },
    required: ["text"],
    additionalProperties: false,
  },
  parseInput: (raw: unknown): ToolInputParseResult => {
    if (!isPlainObject(raw)) {
      return { ok: false, error: "Input must be a plain JSON object" }
    }
    for (const key of Object.keys(raw)) {
      if (key !== "text" && key !== "delayMs") {
        return { ok: false, error: `Unknown property "${key}"` }
      }
    }
    if (typeof raw.text !== "string") {
      return { ok: false, error: 'Property "text" must be a string' }
    }
    if (raw.delayMs !== undefined) {
      if (
        typeof raw.delayMs !== "number" ||
        !Number.isInteger(raw.delayMs) ||
        raw.delayMs < 0 ||
        raw.delayMs > 5000
      ) {
        return { ok: false, error: 'Property "delayMs" must be an integer between 0 and 5000' }
      }
    }
    return {
      ok: true,
      value: {
        text: raw.text,
        ...(raw.delayMs !== undefined ? { delayMs: raw.delayMs } : {}),
      },
    }
  },
  execute: async (input: unknown, context: HostAgentToolContext): Promise<unknown> => {
    if (context.signal.aborted) {
      throw createAbortError(context.signal.reason)
    }
    if (!isFixtureEchoInput(input)) {
      throw new Error("Invalid fixture_echo input")
    }
    if (input.delayMs !== undefined && input.delayMs > 0) {
      await waitWithAbort(input.delayMs, context.signal)
    }
    return {
      echoed: input.text,
      length: input.text.length,
    }
  },
}

const isToolAllowed = (
  name: string,
  allowedToolNames?: ReadonlySet<string> | ReadonlyArray<string>,
): boolean => {
  if (allowedToolNames === undefined) {
    return true
  }
  return "has" in allowedToolNames ? allowedToolNames.has(name) : allowedToolNames.includes(name)
}

const extractInvalidJsonMessage = (input: unknown): string => {
  if (typeof input === "object" && input !== null && "error" in input) {
    const err = (input as { readonly error?: unknown }).error
    if (typeof err === "string" && err.trim().length > 0) {
      return `Invalid JSON tool arguments: ${err}`
    }
  }
  return "Invalid JSON tool arguments"
}

const makeToolErrorResult = (call: ToolCallPart, message: string): ToolResultPart =>
  SdkToolResultPart.make({
    id: call.id,
    name: call.name,
    output: { error: message },
    isError: true,
  })

/**
 * Validates tool authorization, JSON integrity, and schema arguments before executing a host tool.
 */
export const validateAndExecuteToolCall = async (
  call: ToolCallPart,
  registry: AgentToolRegistry,
  allowedToolNames: ReadonlySet<string> | ReadonlyArray<string> | undefined,
  signal: AbortSignal,
  executedToolCallIds?: Set<string>,
  authorizeToolCall?: ToolAuthorizationCheck,
): Promise<ToolResultPart> => {
  if (signal.aborted) {
    throw createAbortError(signal.reason)
  }

  if (executedToolCallIds !== undefined) {
    if (executedToolCallIds.has(call.id)) {
      return makeToolErrorResult(call, "Tool call was already executed and will not be retried")
    }
    executedToolCallIds.add(call.id)
  }

  if (typeof call.input === "object" && call.input !== null && INVALID_TOOL_JSON_SYMBOL in call.input) {
    return makeToolErrorResult(call, extractInvalidJsonMessage(call.input))
  }

  const tool = registry.get(call.name)
  if (!tool || !isToolAllowed(call.name, allowedToolNames)) {
    return makeToolErrorResult(call, `Tool "${call.name}" is unknown or not permitted for this run`)
  }

  const parsed = tool.parseInput(call.input)
  if (!parsed.ok) {
    return makeToolErrorResult(call, `Invalid arguments for "${call.name}": ${parsed.error}`)
  }

  let authorized = false
  if (authorizeToolCall !== undefined) {
    let decision: ToolAuthorizationDecision
    try {
      decision = await authorizeToolCall(call, tool, parsed.value, signal)
    } catch (error: unknown) {
      if (signal.aborted) {
        throw createAbortError(signal.reason)
      }
      const message = error instanceof Error ? error.message : String(error)
      return makeToolErrorResult(call, `Tool authorization failed: ${message}`)
    }
    if (!decision.allow) {
      return makeToolErrorResult(call, decision.reason ?? `Tool "${call.name}" was not approved`)
    }
    authorized = true
  }

  try {
    const output = await tool.execute(parsed.value, { signal, callId: call.id, authorized })
    if (signal.aborted) {
      throw createAbortError(signal.reason)
    }
    return SdkToolResultPart.make({
      id: call.id,
      name: call.name,
      output,
      isError: false,
    })
  } catch (error: unknown) {
    if (signal.aborted) {
      throw createAbortError(signal.reason)
    }
    const message = error instanceof Error ? error.message : String(error)
    return makeToolErrorResult(call, message)
  }
}
