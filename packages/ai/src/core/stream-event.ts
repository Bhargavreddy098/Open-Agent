import { Schema } from "effect"
import { MediaAssetSchema } from "./media.ts"
import { AssistantMessageSchema, type AssistantMessage } from "./message.ts"

const opt = <S extends Schema.Schema.Any>(schema: S) => Schema.optionalWith(schema, { exact: true })

export const UsageSchema = Schema.Struct({
  inputTokens: opt(Schema.Number),
  outputTokens: opt(Schema.Number),
  totalTokens: opt(Schema.Number),
  reasoningTokens: opt(Schema.Number),
  cacheReadInputTokens: opt(Schema.Number),
  cacheWriteInputTokens: opt(Schema.Number),
  contextTokens: opt(Schema.Number),
  cost: opt(Schema.Number),
  native: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
})

export type Usage = Schema.Schema.Type<typeof UsageSchema>

export const FinishReasonSchema = Schema.Literal(
  "stop",
  "length",
  "tool-calls",
  "content-filter",
  "error",
  "unknown",
)

export type FinishReason = Schema.Schema.Type<typeof FinishReasonSchema>

export const FinishSchema = Schema.Struct({
  reason: FinishReasonSchema,
  detail: opt(Schema.String),
  raw: opt(Schema.String),
  native: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
})

export type Finish = Schema.Schema.Type<typeof FinishSchema>

export const GenerationResponseSchema = Schema.Struct({
  message: AssistantMessageSchema,
  usage: opt(UsageSchema),
  finish: FinishSchema,
  object: opt(Schema.Unknown),
})

export type GenerationResponse = Schema.Schema.Type<typeof GenerationResponseSchema>

export const RawEventSchema = Schema.Struct({
  type: Schema.Literal("raw"),
  data: Schema.Unknown,
})

export const TextStartEventSchema = Schema.Struct({
  type: Schema.Literal("text-start"),
  id: Schema.String,
})

export const TextDeltaEventSchema = Schema.Struct({
  type: Schema.Literal("text-delta"),
  id: Schema.String,
  text: Schema.String,
})

export const TextEndEventSchema = Schema.Struct({
  type: Schema.Literal("text-end"),
  id: Schema.String,
})

export const ReasoningStartEventSchema = Schema.Struct({
  type: Schema.Literal("reasoning-start"),
  id: Schema.String,
})

export const ReasoningDeltaEventSchema = Schema.Struct({
  type: Schema.Literal("reasoning-delta"),
  id: Schema.String,
  text: Schema.String,
})

export const ReasoningEndEventSchema = Schema.Struct({
  type: Schema.Literal("reasoning-end"),
  id: Schema.String,
})

export const MediaEventSchema = Schema.Struct({
  type: Schema.Literal("media"),
  asset: MediaAssetSchema,
})

export const ToolCallStartEventSchema = Schema.Struct({
  type: Schema.Literal("tool-call-start"),
  id: Schema.String,
  name: Schema.String,
})

export const ToolCallDeltaEventSchema = Schema.Struct({
  type: Schema.Literal("tool-call-delta"),
  id: Schema.String,
  delta: Schema.String,
})

export const ToolCallEventSchema = Schema.Struct({
  type: Schema.Literal("tool-call"),
  id: Schema.String,
  name: Schema.String,
  input: Schema.Unknown,
  providerExecuted: opt(Schema.Boolean),
})

export const ToolResultEventSchema = Schema.Struct({
  type: Schema.Literal("tool-result"),
  id: Schema.String,
  name: Schema.String,
  output: Schema.Unknown,
  isError: opt(Schema.Boolean),
  providerExecuted: opt(Schema.Boolean),
})

export const StepStartEventSchema = Schema.Struct({
  type: Schema.Literal("step-start"),
  step: opt(Schema.Number),
})

export const StepFinishEventSchema = Schema.Struct({
  type: Schema.Literal("step-finish"),
  finish: FinishSchema,
  usage: opt(UsageSchema),
  message: opt(AssistantMessageSchema),
})

export const FinishEventSchema = Schema.Struct({
  type: Schema.Literal("finish"),
  finish: FinishSchema,
  usage: opt(UsageSchema),
  message: opt(AssistantMessageSchema),
  object: opt(Schema.Unknown),
})

export const StreamEventSchema = Schema.Union(
  RawEventSchema,
  TextStartEventSchema,
  TextDeltaEventSchema,
  TextEndEventSchema,
  ReasoningStartEventSchema,
  ReasoningDeltaEventSchema,
  ReasoningEndEventSchema,
  MediaEventSchema,
  ToolCallStartEventSchema,
  ToolCallDeltaEventSchema,
  ToolCallEventSchema,
  ToolResultEventSchema,
  StepStartEventSchema,
  StepFinishEventSchema,
  FinishEventSchema,
)

export type RawEvent = Schema.Schema.Type<typeof RawEventSchema>
export type StreamEvent = Schema.Schema.Type<typeof StreamEventSchema>

export const Usage = {
  Schema: UsageSchema,
} as const

export const Finish = {
  Schema: FinishSchema,
  ReasonSchema: FinishReasonSchema,
} as const

export const StreamEvent = {
  Schema: StreamEventSchema,
  raw: (data: unknown): RawEvent => ({ type: "raw", data }),
  textStart: (input: { readonly id: string }): StreamEvent => ({ type: "text-start", id: input.id }),
  textDelta: (input: { readonly id: string; readonly text: string }): StreamEvent => ({
    type: "text-delta",
    id: input.id,
    text: input.text,
  }),
  textEnd: (input: { readonly id: string }): StreamEvent => ({ type: "text-end", id: input.id }),
  reasoningStart: (input: { readonly id: string }): StreamEvent => ({ type: "reasoning-start", id: input.id }),
  reasoningDelta: (input: { readonly id: string; readonly text: string }): StreamEvent => ({
    type: "reasoning-delta",
    id: input.id,
    text: input.text,
  }),
  reasoningEnd: (input: { readonly id: string }): StreamEvent => ({ type: "reasoning-end", id: input.id }),
  media: (input: { readonly asset: Schema.Schema.Type<typeof MediaAssetSchema> }): StreamEvent => ({
    type: "media",
    asset: input.asset,
  }),
  toolCallStart: (input: { readonly id: string; readonly name: string }): StreamEvent => ({
    type: "tool-call-start",
    id: input.id,
    name: input.name,
  }),
  toolCallDelta: (input: { readonly id: string; readonly delta: string }): StreamEvent => ({
    type: "tool-call-delta",
    id: input.id,
    delta: input.delta,
  }),
  toolCall: (input: {
    readonly id: string
    readonly name: string
    readonly input: unknown
    readonly providerExecuted?: boolean
  }): StreamEvent => ({
    type: "tool-call",
    id: input.id,
    name: input.name,
    input: input.input,
    ...(input.providerExecuted !== undefined ? { providerExecuted: input.providerExecuted } : {}),
  }),
  toolResult: (input: {
    readonly id: string
    readonly name: string
    readonly output: unknown
    readonly isError?: boolean
    readonly providerExecuted?: boolean
  }): StreamEvent => ({
    type: "tool-result",
    id: input.id,
    name: input.name,
    output: input.output,
    ...(input.isError !== undefined ? { isError: input.isError } : {}),
    ...(input.providerExecuted !== undefined ? { providerExecuted: input.providerExecuted } : {}),
  }),
  stepStart: (input?: { readonly step?: number }): StreamEvent => ({
    type: "step-start",
    ...(input?.step !== undefined ? { step: input.step } : {}),
  }),
  stepFinish: (input: {
    readonly reason?: FinishReason
    readonly finish?: Finish
    readonly detail?: string
    readonly raw?: string
    readonly usage?: Usage
    readonly message?: AssistantMessage
    readonly native?: Record<string, unknown>
  }): StreamEvent => {
    const finish: Finish = input.finish ?? {
      reason: input.reason ?? "stop",
      ...(input.detail !== undefined ? { detail: input.detail } : {}),
      ...(input.raw !== undefined ? { raw: input.raw } : {}),
      ...(input.native !== undefined ? { native: input.native } : {}),
    }
    return {
      type: "step-finish",
      finish,
      ...(input.usage !== undefined ? { usage: input.usage } : {}),
      ...(input.message !== undefined ? { message: input.message } : {}),
    }
  },
  finish: (input: {
    readonly reason?: FinishReason
    readonly finish?: Finish
    readonly detail?: string
    readonly raw?: string
    readonly usage?: Usage
    readonly message?: AssistantMessage
    readonly object?: unknown
    readonly native?: Record<string, unknown>
  }): StreamEvent => {
    const finish: Finish = input.finish ?? {
      reason: input.reason ?? "stop",
      ...(input.detail !== undefined ? { detail: input.detail } : {}),
      ...(input.raw !== undefined ? { raw: input.raw } : {}),
      ...(input.native !== undefined ? { native: input.native } : {}),
    }
    return {
      type: "finish",
      finish,
      ...(input.usage !== undefined ? { usage: input.usage } : {}),
      ...(input.message !== undefined ? { message: input.message } : {}),
      ...(input.object !== undefined ? { object: input.object } : {}),
    }
  },
} as const
