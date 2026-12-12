import { Message, type RequestInput } from "@openagent/ai"
import {
  SidecarRequestError,
} from "./model-resolver.ts"

const VALID_PROVIDER_ID_PATTERN = /^[a-z0-9][a-z0-9._-]{0,63}$/

export interface ChatInputTextPart {
  readonly type: "text"
  readonly text: string
}

export interface ChatInputMessage {
  readonly role: "user" | "assistant" | "system"
  readonly content: string | ReadonlyArray<ChatInputTextPart>
}

export interface ChatStreamPayload {
  readonly prompt?: string
  readonly messages?: ReadonlyArray<ChatInputMessage>
  readonly system?: string
  readonly connectionId?: string
  readonly provider?: string
  readonly model?: string
  readonly baseURL?: string
}

export interface AgentRunPayload extends ChatStreamPayload {
  readonly sessionId?: string
  readonly maxTurns?: number
  readonly maxDurationMs?: number
  readonly tools?: ReadonlyArray<string>
}

const DIRECT_FORBIDDEN_KEYS = new Set(["apiKey", "authToken", "secret"])

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value)

const hasForbiddenCredentialFields = (value: unknown): string | undefined => {
  if (Array.isArray(value)) {
    for (const item of value) {
      const hit = hasForbiddenCredentialFields(item)
      if (hit !== undefined) {
        return hit
      }
    }
    return undefined
  }
  if (!isRecord(value)) {
    return undefined
  }

  for (const [key, nested] of Object.entries(value)) {
    if (DIRECT_FORBIDDEN_KEYS.has(key)) {
      return key
    }
    if (key.toLowerCase() === "headers" && isRecord(nested)) {
      for (const headerKey of Object.keys(nested)) {
        if (headerKey.toLowerCase() === "authorization") {
          return "headers.authorization"
        }
      }
    }
    if (key.toLowerCase() === "http" && isRecord(nested)) {
      for (const [httpSubKey, httpSubVal] of Object.entries(nested)) {
        if (httpSubKey.toLowerCase() === "headers" && isRecord(httpSubVal)) {
          for (const headerKey of Object.keys(httpSubVal)) {
            if (headerKey.toLowerCase() === "authorization") {
              return "http.headers.authorization"
            }
          }
        }
      }
    }
    const nestedHit = hasForbiddenCredentialFields(nested)
    if (nestedHit !== undefined) {
      return nestedHit
    }
  }
  return undefined
}

const extractMessageTextParts = (content: unknown, index: number): string => {
  if (typeof content === "string") {
    if (content.trim().length === 0) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        `messages[${index}].content must be a non-empty string`,
      )
    }
    return content
  }
  if (!Array.isArray(content) || content.length === 0) {
    throw new SidecarRequestError(
      400,
      "INVALID_REQUEST",
      `messages[${index}].content must be a string or non-empty text part array`,
    )
  }

  let combined = ""
  for (const part of content) {
    if (!isRecord(part) || part.type !== "text" || typeof part.text !== "string") {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        `messages[${index}].content parts must be { type: "text", text: string }`,
      )
    }
    combined += part.text
  }
  if (combined.trim().length === 0) {
    throw new SidecarRequestError(
      400,
      "INVALID_REQUEST",
      `messages[${index}].content text must not be empty`,
    )
  }
  return combined
}

const validateMessages = (raw: unknown): ReadonlyArray<ChatInputMessage> => {
  if (!Array.isArray(raw) || raw.length === 0) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "messages must be a non-empty array")
  }

  const parsed: Array<ChatInputMessage> = []
  for (let i = 0; i < raw.length; i += 1) {
    const entry = raw[i]
    if (!isRecord(entry)) {
      throw new SidecarRequestError(400, "INVALID_REQUEST", `messages[${i}] must be an object`)
    }
    const role = entry.role
    if (role !== "user" && role !== "assistant" && role !== "system") {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        `messages[${i}].role must be "user", "assistant", or "system"`,
      )
    }
    const normalizedText = extractMessageTextParts(entry.content, i)
    parsed.push({
      role,
      content: typeof entry.content === "string" ? normalizedText : [{ type: "text", text: normalizedText }],
    })
  }
  return parsed
}

const parseBaseChatRequest = (
  rawText: string,
): { readonly decoded: Record<string, unknown>; readonly payload: ChatStreamPayload } => {
  let decoded: unknown
  try {
    decoded = JSON.parse(rawText) as unknown
  } catch (error: unknown) {
    throw new SidecarRequestError(400, "INVALID_JSON", "Request body must be valid JSON", {
      cause: error,
    })
  }

  if (!isRecord(decoded)) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "Request body must be a JSON object")
  }

  const forbiddenField = hasForbiddenCredentialFields(decoded)
  if (forbiddenField !== undefined) {
    throw new SidecarRequestError(
      400,
      "FORBIDDEN_CREDENTIAL_FIELD",
      `Credential field "${forbiddenField}" is forbidden from WebView requests`,
    )
  }

  const hasPrompt = decoded.prompt !== undefined
  const hasMessages = decoded.messages !== undefined
  if (hasPrompt === hasMessages) {
    throw new SidecarRequestError(
      400,
      "INVALID_REQUEST",
      "Request must specify exactly one of prompt or messages",
    )
  }

  let prompt: string | undefined
  if (hasPrompt) {
    if (typeof decoded.prompt !== "string" || decoded.prompt.trim().length === 0) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "prompt must be a non-empty string",
      )
    }
    prompt = decoded.prompt
  }

  const messages = hasMessages ? validateMessages(decoded.messages) : undefined

  let system: string | undefined
  if (decoded.system !== undefined) {
    if (typeof decoded.system !== "string") {
      throw new SidecarRequestError(400, "INVALID_REQUEST", "system must be a string")
    }
    system = decoded.system
  }

  const { connectionId } = decoded
  if (connectionId !== undefined && (typeof connectionId !== "string" || !/^[a-z0-9_-]{1,64}$/.test(connectionId))) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "Invalid connection ID")
  }
  let provider: string | undefined
  if (decoded.provider !== undefined) {
    if (typeof decoded.provider !== "string" || !VALID_PROVIDER_ID_PATTERN.test(decoded.provider)) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "provider must be a valid lowercase provider identifier",
      )
    }
    provider = decoded.provider
  }

  let model: string | undefined
  if (decoded.model !== undefined) {
    if (typeof decoded.model !== "string" || decoded.model.trim().length === 0) {
      throw new SidecarRequestError(400, "INVALID_REQUEST", "model must be a non-empty string")
    }
    model = decoded.model.trim()
  }

  let baseURL: string | undefined
  if (decoded.baseURL !== undefined) {
    if (typeof decoded.baseURL !== "string" || decoded.baseURL.trim().length === 0) {
      throw new SidecarRequestError(400, "INVALID_REQUEST", "baseURL must be a non-empty string")
    }
    baseURL = decoded.baseURL.trim()
  }

  return {
    decoded,
    payload: {
      ...(prompt !== undefined ? { prompt } : {}),
      ...(messages !== undefined ? { messages } : {}),
      ...(system !== undefined ? { system } : {}),
      ...(connectionId !== undefined ? { connectionId } : {}),
      ...(provider !== undefined ? { provider } : {}),
      ...(model !== undefined ? { model } : {}),
      ...(baseURL !== undefined ? { baseURL } : {}),
    },
  }
}

/**
 * Parses and validates raw JSON for POST /v1/chat/stream against ChatStreamPayload rules.
 */
export const parseChatStreamPayload = (rawText: string): ChatStreamPayload =>
  parseBaseChatRequest(rawText).payload

const parsePositiveIntegerField = (value: unknown, fieldName: string): number | undefined => {
  if (value === undefined) {
    return undefined
  }
  if (typeof value !== "number" || !Number.isInteger(value) || value < 1) {
    throw new SidecarRequestError(
      400,
      "INVALID_REQUEST",
      `${fieldName} must be a positive integer`,
    )
  }
  return value
}

/**
 * Parses and validates raw JSON for POST /v1/agent/run against AgentRunPayload rules.
 */
export const parseAgentRunPayload = (rawText: string): AgentRunPayload => {
  const { decoded, payload } = parseBaseChatRequest(rawText)
  const sessionId = decoded.sessionId
  if (sessionId !== undefined && (typeof sessionId !== "string" || sessionId.length === 0 || sessionId.length > 128)) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "Invalid session ID")
  }
  const maxTurns = parsePositiveIntegerField(decoded.maxTurns, "maxTurns")
  const maxDurationMs = parsePositiveIntegerField(decoded.maxDurationMs, "maxDurationMs")

  let tools: ReadonlyArray<string> | undefined
  if (decoded.tools !== undefined) {
    if (!Array.isArray(decoded.tools)) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "tools must be an array of non-empty tool name strings",
      )
    }
    const uniqueTools: Array<string> = []
    const seen = new Set<string>()
    for (let i = 0; i < decoded.tools.length; i += 1) {
      const entry = decoded.tools[i]
      if (typeof entry !== "string" || entry.trim().length === 0) {
        throw new SidecarRequestError(
          400,
          "INVALID_REQUEST",
          `tools[${i}] must be a non-empty string`,
        )
      }
      const normalized = entry.trim()
      if (!seen.has(normalized)) {
        seen.add(normalized)
        uniqueTools.push(normalized)
      }
    }
    tools = uniqueTools
  }

  return {
    ...payload,
    ...(sessionId === undefined ? {} : { sessionId }),
    ...(maxTurns !== undefined ? { maxTurns } : {}),
    ...(maxDurationMs !== undefined ? { maxDurationMs } : {}),
    ...(tools !== undefined ? { tools } : {}),
  }
}

/**
 * Converts validated ChatStreamPayload fields into @openagent/ai RequestInput prompt/messages/system fields.
 */
export const toSdkInputFields = (
  payload: ChatStreamPayload,
): Pick<RequestInput, "prompt" | "messages" | "system"> => {
  if (payload.prompt !== undefined) {
    return {
      prompt: payload.prompt,
      ...(payload.system !== undefined ? { system: payload.system } : {}),
    }
  }

  const systemChunks: Array<string> = []
  if (payload.system !== undefined && payload.system.trim().length > 0) {
    systemChunks.push(payload.system)
  }

  const sdkMessages: Array<Message> = []
  for (const item of payload.messages ?? []) {
    const text =
      typeof item.content === "string"
        ? item.content
        : item.content.map((part) => part.text).join("")
    if (item.role === "system") {
      systemChunks.push(text)
    } else if (item.role === "user") {
      sdkMessages.push(Message.user(text))
    } else {
      sdkMessages.push(Message.assistant(text))
    }
  }

  if (sdkMessages.length === 0) {
    throw new SidecarRequestError(
      400,
      "INVALID_REQUEST",
      "messages must include at least one user or assistant message",
    )
  }

  return {
    messages: sdkMessages,
    ...(systemChunks.length > 0 ? { system: systemChunks.join("\n\n") } : {}),
  }
}

/**
 * Converts validated ChatStreamPayload fields into canonical initial Message[] and optional system prompt.
 */
export const toAgentInitialInput = (
  payload: ChatStreamPayload,
): { readonly messages: ReadonlyArray<Message>; readonly system?: string } => {
  const sdkInput = toSdkInputFields(payload)
  const messages: ReadonlyArray<Message> =
    sdkInput.messages !== undefined
      ? sdkInput.messages
      : [Message.user(typeof sdkInput.prompt === "string" ? sdkInput.prompt : "")]
  const system = typeof sdkInput.system === "string" ? sdkInput.system : undefined
  return {
    messages,
    ...(system !== undefined ? { system } : {}),
  }
}
