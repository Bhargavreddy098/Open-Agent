import { Effect, Stream } from "effect"
import { getInvalidToolJsonMeta } from "../apis/shared/compile-helpers.ts"
import { AIError, toAIError } from "../core/errors.ts"
import { Message, type AssistantContentPart, type AssistantMessage, type ToolCallPart } from "../core/message.ts"
import { decodeWithSchema } from "../core/schema-adapter.ts"
import { StreamEvent, type GenerationResponse } from "../core/stream-event.ts"
import { collectEventsToGenerationResponse } from "./stream-results.ts"

// Callers that decode structured output themselves bypass the service's single-turn decoder.
export const structuredOutputHandledRequests = new WeakSet<object>()

export const convertHiddenToolCallToTextMessage = (
  message: AssistantMessage,
  hiddenCallId: string,
  decoded: unknown,
): AssistantMessage => {
  const jsonText = JSON.stringify(decoded) ?? "null"
  const nextParts: Array<AssistantContentPart> = message.content.map((part) => {
    if (part.type === "tool-call" && part.id === hiddenCallId) {
      return { type: "text", text: jsonText }
    }
    return part
  })
  return Message.assistant(nextParts, message.native)
}

export const decodeStructuredCall = async (
  schema: unknown,
  call: ToolCallPart,
  stepResponse: GenerationResponse,
): Promise<unknown> => {
  const invalidJson = getInvalidToolJsonMeta(call.input)
  if (invalidJson !== undefined) {
    throw new AIError({
      details: {
        kind: "invalid-request",
        code: "STRUCTURED_OUTPUT_DECODE_ERROR",
        parameter: "schema",
      },
      message: `Structured output failed JSON parsing: ${invalidJson.error}`,
      partial: {
        message: stepResponse.message,
        ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
        finish: stepResponse.finish,
      },
    })
  }

  try {
    return await decodeWithSchema(schema, call.input, "schema")
  } catch (error: unknown) {
    const msg = error instanceof Error ? error.message : String(error)
    throw new AIError({
      details: {
        kind: "invalid-request",
        code: "STRUCTURED_OUTPUT_DECODE_ERROR",
        parameter: "schema",
      },
      message: msg,
      cause: error,
      partial: {
        message: stepResponse.message,
        ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
        finish: stepResponse.finish,
      },
    })
  }
}

export const makeMissingStructuredOutputError = (stepResponse: GenerationResponse): AIError =>
  new AIError({
    details: {
      kind: "invalid-request",
      code: "STRUCTURED_OUTPUT_MISSING",
      parameter: "schema",
    },
    message: "Model finished without producing the required structured output",
    partial: {
      message: stepResponse.message,
      ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
      finish: stepResponse.finish,
    },
  })

export const applySingleTurnSchemaToStream = (
  baseStream: Stream.Stream<StreamEvent, AIError>,
  schema: unknown,
  hiddenName: string,
): Stream.Stream<StreamEvent, AIError> =>
  Stream.unwrapScoped(
    Effect.sync(() => {
      const capturedEvents: Array<StreamEvent> = []
      return baseStream.pipe(
        Stream.mapEffect((event) => {
          if (event.type !== "finish") {
            capturedEvents.push(event)
            return Effect.succeed(event)
          }

          return Effect.tryPromise({
            try: async () => {
              const assembled = collectEventsToGenerationResponse([...capturedEvents, event])
              const calls = Message.toolCalls(assembled.message)
              const hiddenCall = calls.find((c) => c.name === hiddenName)
              if (!hiddenCall) {
                throw makeMissingStructuredOutputError(assembled)
              }
              const decoded = await decodeStructuredCall(schema, hiddenCall, assembled)
              const transformed = convertHiddenToolCallToTextMessage(
                assembled.message,
                hiddenCall.id,
                decoded,
              )
              return StreamEvent.finish({
                finish: assembled.finish,
                ...(assembled.usage !== undefined ? { usage: assembled.usage } : {}),
                message: transformed,
                object: decoded,
              })
            },
            catch: (err) => toAIError(err),
          })
        }),
      )
    }),
  )
