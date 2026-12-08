import { Schema } from "effect"
import { MediaAsset, MediaAssetSchema, Media } from "./media.ts"
import { CacheHintSchema } from "./options.ts"

const opt = <S extends Schema.Schema.Any>(schema: S) => Schema.optionalWith(schema, { exact: true })

export const TextPartSchema = Schema.Struct({
  type: Schema.Literal("text"),
  text: Schema.String,
  cache: opt(CacheHintSchema),
  native: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
})

export type TextPart = Schema.Schema.Type<typeof TextPartSchema>

export const ReasoningPartSchema = Schema.Struct({
  type: Schema.Literal("reasoning"),
  text: Schema.String,
  signature: opt(Schema.String),
  redacted: opt(Schema.Boolean),
  native: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
})

export type ReasoningPart = Schema.Schema.Type<typeof ReasoningPartSchema>

export const MediaPartSchema = Schema.Struct({
  type: Schema.Literal("media"),
  media: MediaAssetSchema,
  mediaType: opt(Schema.String),
  filename: opt(Schema.String),
  native: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
})

export type MediaPart = Schema.Schema.Type<typeof MediaPartSchema>

export const ToolCallPartSchema = Schema.Struct({
  type: Schema.Literal("tool-call"),
  id: Schema.String,
  name: Schema.String,
  input: Schema.Unknown,
  providerExecuted: opt(Schema.Boolean),
  native: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
})

export type ToolCallPart = Schema.Schema.Type<typeof ToolCallPartSchema>

export const ToolCallPart = {
  Schema: ToolCallPartSchema,
  make: (input: Omit<ToolCallPart, "type">): ToolCallPart => ({
    type: "tool-call",
    ...input,
  }),
} as const

export const ToolResultPartSchema = Schema.Struct({
  type: Schema.Literal("tool-result"),
  id: Schema.String,
  name: Schema.String,
  output: Schema.Unknown,
  isError: opt(Schema.Boolean),
  providerExecuted: opt(Schema.Boolean),
  cache: opt(CacheHintSchema),
  native: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
})

export type ToolResultPart = Schema.Schema.Type<typeof ToolResultPartSchema>

export const ToolResultPart = {
  Schema: ToolResultPartSchema,
  make: (input: Omit<ToolResultPart, "type">): ToolResultPart => ({
    type: "tool-result",
    ...input,
  }),
} as const

export const UserContentPartSchema = Schema.Union(TextPartSchema, MediaPartSchema)
export type UserContentPart = Schema.Schema.Type<typeof UserContentPartSchema>

export const AssistantContentPartSchema = Schema.Union(
  TextPartSchema,
  ReasoningPartSchema,
  MediaPartSchema,
  ToolCallPartSchema,
)
export type AssistantContentPart = Schema.Schema.Type<typeof AssistantContentPartSchema>

export const UserMessageSchema = Schema.Struct({
  role: Schema.Literal("user"),
  content: Schema.Array(UserContentPartSchema),
})

export type UserMessage = Schema.Schema.Type<typeof UserMessageSchema>

export const AssistantMessageSchema = Schema.Struct({
  role: Schema.Literal("assistant"),
  content: Schema.Array(AssistantContentPartSchema),
  native: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
})

export type AssistantMessage = Schema.Schema.Type<typeof AssistantMessageSchema>

export const ToolMessageSchema = Schema.Struct({
  role: Schema.Literal("tool"),
  content: Schema.Array(ToolResultPartSchema),
})

export type ToolMessage = Schema.Schema.Type<typeof ToolMessageSchema>

export const MessageSchema = Schema.Union(
  UserMessageSchema,
  AssistantMessageSchema,
  ToolMessageSchema,
)

export type Message = Schema.Schema.Type<typeof MessageSchema>

export type UserMediaInput =
  | {
      readonly type: "text"
      readonly text: string
      readonly cache?: TextPart["cache"]
      readonly native?: Record<string, unknown>
    }
  | {
      readonly type: "media"
      readonly media: MediaAsset | Uint8Array | ArrayBuffer | URL | string
      readonly mediaType?: string
      readonly filename?: string
      readonly native?: Record<string, unknown>
    }

const coerceMediaAsset = (
  media: MediaAsset | Uint8Array | ArrayBuffer | URL | string,
  mediaType?: string,
): MediaAsset => {
  if (media instanceof MediaAsset) {
    return media
  }
  if (media instanceof Uint8Array || media instanceof ArrayBuffer) {
    return Media.bytes(media, mediaType)
  }
  if (media instanceof URL) {
    return Media.url(media.toString(), mediaType !== undefined ? { mediaType } : undefined)
  }
  if (media.startsWith("data:")) {
    return Media.fromDataUrl(media)
  }
  if (media.startsWith("http://") || media.startsWith("https://")) {
    return Media.url(media, mediaType !== undefined ? { mediaType } : undefined)
  }
  return Media.base64(media, mediaType)
}

export const normalizeUserParts = (
  input: string | ReadonlyArray<UserMediaInput>,
): ReadonlyArray<UserContentPart> => {
  if (typeof input === "string") {
    return [{ type: "text", text: input }]
  }
  return input.map((part): UserContentPart => {
    if (part.type === "text") {
      return {
        type: "text",
        text: part.text,
        ...(part.cache !== undefined ? { cache: part.cache } : {}),
        ...(part.native !== undefined ? { native: part.native } : {}),
      }
    }
    const asset = coerceMediaAsset(part.media, part.mediaType)
    return {
      type: "media",
      media: asset,
      ...(part.mediaType !== undefined ? { mediaType: part.mediaType } : { mediaType: asset.mediaType }),
      ...(part.filename !== undefined ? { filename: part.filename } : {}),
      ...(part.native !== undefined ? { native: part.native } : {}),
    }
  })
}

export const Message = {
  Schema: MessageSchema,
  User: UserMessageSchema,
  Assistant: AssistantMessageSchema,
  Tool: ToolMessageSchema,
  user: (content: string | ReadonlyArray<UserMediaInput>): UserMessage => ({
    role: "user",
    content: normalizeUserParts(content),
  }),
  assistant: (
    content: string | ReadonlyArray<AssistantContentPart>,
    native?: Record<string, unknown>,
  ): AssistantMessage => ({
    role: "assistant",
    content: typeof content === "string" ? [{ type: "text", text: content }] : content,
    ...(native !== undefined ? { native } : {}),
  }),
  tool: (content: ReadonlyArray<ToolResultPart>): ToolMessage => ({
    role: "tool",
    content,
  }),
  text: (message: Message): string => {
    if (message.role === "tool") {
      return ""
    }
    let out = ""
    for (const part of message.content) {
      if (part.type === "text") {
        out += part.text
      }
    }
    return out
  },
  reasoning: (message: Message): string => {
    if (message.role !== "assistant") {
      return ""
    }
    let out = ""
    for (const part of message.content) {
      if (part.type === "reasoning") {
        out += part.text
      }
    }
    return out
  },
  toolCalls: (message: Message): ReadonlyArray<ToolCallPart> => {
    if (message.role !== "assistant") {
      return []
    }
    const calls: Array<ToolCallPart> = []
    for (const part of message.content) {
      if (part.type === "tool-call") {
        calls.push(part)
      }
    }
    return calls
  },
} as const
