import { Message, type RequestInput } from "@openagent/ai"
import {
  SidecarRequestError,
  isSupportedProvider,
  type SupportedProviderId,
} from "./model-resolver.ts"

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
  readonly provider?: SupportedProviderId
  readonly model?: string
  readonly baseURL?: string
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

/**
 * Parses and validates raw JSON for POST /v1/chat/stream against ChatStreamPayload rules.
 */
export const parseChatStreamPayload = (rawText: string): ChatStreamPayload => {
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

  let provider: SupportedProviderId | undefined
  if (decoded.provider !== undefined) {
    if (typeof decoded.provider !== "string" || !isSupportedProvider(decoded.provider)) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "provider must be one of openai, anthropic, google, openai-compatible, anthropic-compatible",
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
    ...(prompt !== undefined ? { prompt } : {}),
    ...(messages !== undefined ? { messages } : {}),
    ...(system !== undefined ? { system } : {}),
    ...(provider !== undefined ? { provider } : {}),
    ...(model !== undefined ? { model } : {}),
    ...(baseURL !== undefined ? { baseURL } : {}),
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
