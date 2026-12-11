import * as HttpClientRequest from "@effect/platform/HttpClientRequest"
import { Context, Effect, Exit, Fiber, Layer, Runtime, Stream } from "effect"
import { AIError, InvalidRequest, UnsupportedOperation, toAIError } from "../core/errors.ts"
import { MediaAsset } from "../core/media.ts"
import {
  Message,
  type AssistantContentPart,
  type AssistantMessage,
  type Message as MessageType,
  type ToolCallPart,
  type ToolResultPart,
} from "../core/message.ts"
import {
  buildLLMRequest,
  compileRequestInternal,
  type LLMRequest,
  type ModelRecord,
  type RequestInput,
} from "../core/request.ts"
import type { HttpTimeout } from "../core/options.ts"
import { decodeWithSchema, type InferSchemaType, type SchemaInput } from "../core/schema-adapter.ts"
import {
  resolveStructuredOutputToolName,
  validateToolInput,
  validateToolOutput,
  type ToolChoice,
  type ToolDefinition,
  type ToolsInput,
} from "../core/tool.ts"
import { getInvalidToolJsonMeta } from "../apis/shared/compile-helpers.ts"
import { RequestExecutorTag, type RequestExecutorService } from "../core/transport.ts"
import { getApiStreamHandler, type EffectApiStreamFn, type PromiseApiStreamFn } from "../registry/api.ts"
import { RequestExecutor, withProviderOrigin } from "./executor.ts"

import { StreamEvent, type Finish, type GenerationResponse, type Usage } from "../core/stream-event.ts"

export interface LoopStep {
  readonly message: AssistantMessage
  readonly usage?: Usage
  readonly finish: Finish
}

export interface CollectedResult<T = unknown> {
  readonly message: AssistantMessage
  readonly steps: ReadonlyArray<LoopStep>
  readonly messages: ReadonlyArray<MessageType>
  readonly usage?: Usage
  readonly finish: Finish
  readonly object?: T
}

export type EffectLoopUntilFn = (context: {
  readonly steps: ReadonlyArray<LoopStep>
}) => boolean | Promise<boolean> | Effect.Effect<boolean, unknown, never>

const loopInternalStepRequests = new WeakSet<object>()

const makeUnsupportedOp = (operation: string): Effect.Effect<never, AIError> =>
  Effect.fail(
    new AIError({
      reason: new UnsupportedOperation({
        message: `Operation "${operation}" is not supported by this model or runtime slice`,
        operation,
      }),
    }),
  )

const makeUnsupportedMediaGroup = (group: string) => ({
  request: (_input: unknown): never => {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: `Media group "${group}.request" is not implemented in this runtime slice`,
        operation: `${group}.request`,
      }),
    })
  },
  generate: (_input: unknown) => makeUnsupportedOp(`${group}.generate`),
  stream: (_input: unknown): Stream.Stream<never, AIError> => Stream.fail(
    new AIError({
      reason: new UnsupportedOperation({
        message: `Media group "${group}.stream" is not implemented in this runtime slice`,
        operation: `${group}.stream`,
      }),
    }),
  ),
  start: (_input: unknown) => makeUnsupportedOp(`${group}.start`),
  status: (_model: unknown, _id: string) => makeUnsupportedOp(`${group}.status`),
  result: (_model: unknown, _id: string) => makeUnsupportedOp(`${group}.result`),
  cancel: (_model: unknown, _id: string) => makeUnsupportedOp(`${group}.cancel`),
})

export interface AIService {
  readonly generate: <M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
  ) => Effect.Effect<GenerationResponse, AIError>

  readonly stream: <M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
  ) => Stream.Stream<StreamEvent, AIError>

  readonly image: ReturnType<typeof makeUnsupportedMediaGroup>
  readonly video: ReturnType<typeof makeUnsupportedMediaGroup>
  readonly speech: ReturnType<typeof makeUnsupportedMediaGroup>
  readonly transcription: ReturnType<typeof makeUnsupportedMediaGroup>
  readonly decision: ReturnType<typeof makeUnsupportedMediaGroup>
  readonly embedding: ReturnType<typeof makeUnsupportedMediaGroup>
}

export class AIServiceTag extends Context.Tag("@openagent/ai/AI")<AIServiceTag, AIService>() {}

export const collectEventsToGenerationResponse = (
  events: ReadonlyArray<StreamEvent>,
): GenerationResponse => {
  const textBuffers = new Map<string, string>()
  const textOrder: Array<string> = []
  const reasoningBuffers = new Map<string, string>()
  const reasoningOrder: Array<string> = []
  const mediaAssets: Array<MediaAsset> = []
  const toolCalls: Array<Extract<StreamEvent, { readonly type: "tool-call" }>> = []

  let finish: Finish = { reason: "stop" }
  let usage: Usage | undefined
  let explicitMessage: AssistantMessage | undefined
  let objectValue: unknown

  for (const event of events) {
    switch (event.type) {
      case "text-start":
        if (!textBuffers.has(event.id)) {
          textBuffers.set(event.id, "")
          textOrder.push(event.id)
        }
        break
      case "text-delta":
        if (!textBuffers.has(event.id)) {
          textBuffers.set(event.id, "")
          textOrder.push(event.id)
        }
        textBuffers.set(event.id, (textBuffers.get(event.id) ?? "") + event.text)
        break
      case "reasoning-start":
        if (!reasoningBuffers.has(event.id)) {
          reasoningBuffers.set(event.id, "")
          reasoningOrder.push(event.id)
        }
        break
      case "reasoning-delta":
        if (!reasoningBuffers.has(event.id)) {
          reasoningBuffers.set(event.id, "")
          reasoningOrder.push(event.id)
        }
        reasoningBuffers.set(event.id, (reasoningBuffers.get(event.id) ?? "") + event.text)
        break
      case "media":
        mediaAssets.push(event.asset)
        break
      case "tool-call":
        toolCalls.push(event)
        break
      case "finish":
        finish = event.finish
        if (event.usage !== undefined) {
          usage = event.usage
        }
        if (event.message !== undefined) {
          explicitMessage = event.message
        }
        if ("object" in event && event.object !== undefined) {
          objectValue = event.object
        }
        break
      default:
        break
    }
  }

  if (explicitMessage !== undefined) {
    return {
      message: explicitMessage,
      ...(usage !== undefined ? { usage } : {}),
      finish,
      ...(objectValue !== undefined ? { object: objectValue } : {}),
    }
  }

  const parts: Array<AssistantContentPart> = []
  for (const id of reasoningOrder) {
    const txt = reasoningBuffers.get(id) ?? ""
    if (txt.length > 0) {
      parts.push({ type: "reasoning", text: txt })
    }
  }
  for (const id of textOrder) {
    const txt = textBuffers.get(id) ?? ""
    if (txt.length > 0) {
      parts.push({ type: "text", text: txt })
    }
  }
  for (const asset of mediaAssets) {
    parts.push({ type: "media", media: asset, mediaType: asset.mediaType })
  }
  for (const tc of toolCalls) {
    parts.push({
      type: "tool-call",
      id: tc.id,
      name: tc.name,
      input: tc.input,
      ...(tc.providerExecuted !== undefined ? { providerExecuted: tc.providerExecuted } : {}),
    })
  }

  return {
    message: Message.assistant(parts),
    ...(usage !== undefined ? { usage } : {}),
    finish,
    ...(objectValue !== undefined ? { object: objectValue } : {}),
  }
}

const resolveStreamDeadlines = (
  timeout: HttpTimeout | undefined,
): { readonly totalMs?: number; readonly chunkMs?: number } => {
  if (timeout === undefined || timeout === false) {
    return {}
  }
  if (typeof timeout === "number") {
    return { totalMs: timeout }
  }
  return {
    ...(timeout.total !== undefined ? { totalMs: timeout.total } : {}),
    ...(timeout.chunk !== undefined ? { chunkMs: timeout.chunk } : {}),
  }
}

const makeExecutorFetch = (
  executor: RequestExecutorService,
  runtime: Runtime.Runtime<never>,
  requestOptions: {
    readonly timeout?: HttpTimeout
    readonly fetch?: typeof globalThis.fetch
  },
  signal: AbortSignal,
): typeof globalThis.fetch => {
  const bridged = async (
    input: Parameters<typeof globalThis.fetch>[0],
    init?: RequestInit,
  ): Promise<Response> => {
    const reqObj =
      input instanceof Request
        ? input
        : new Request(input instanceof URL ? input.toString() : input, init)
    let effReq = HttpClientRequest.make(reqObj.method as HttpClientRequest.HttpClientRequest["method"])(reqObj.url)

    const headers: Record<string, string> = {}
    let preservedContentType: string | undefined
    reqObj.headers.forEach((v, k) => {
      if (k.toLowerCase() === "content-type") {
        preservedContentType = "application/json"
        return
      }
      headers[k] = v
    })
    if (reqObj.body !== null) {
      headers["Content-Type"] = preservedContentType ?? "application/json"
    } else if (preservedContentType !== undefined) {
      headers["Content-Type"] = preservedContentType
    }
    effReq = HttpClientRequest.setHeaders(effReq, headers)

    if (reqObj.body !== null) {
      const bytes = new Uint8Array(await reqObj.arrayBuffer())
      effReq = HttpClientRequest.bodyUint8Array(effReq, bytes, headers["Content-Type"])
    }

    const combinedSignal = reqObj.signal
      ? AbortSignal.any([signal, reqObj.signal])
      : signal

    const startedAt = Date.now()
    const res = await Runtime.runPromise(runtime)(
      executor.execute(effReq, {
        ...(requestOptions.timeout !== undefined ? { timeout: requestOptions.timeout } : {}),
        ...(requestOptions.fetch !== undefined ? { fetch: requestOptions.fetch } : {}),
        signal: combinedSignal,
      }),
      { signal: combinedSignal },
    )

    const resHeaders = new Headers()
    for (const [k, v] of Object.entries(res.headers)) {
      resHeaders.set(k, v)
    }

    const { totalMs, chunkMs } = resolveStreamDeadlines(requestOptions.timeout)
    const remainingTotalMs = totalMs !== undefined ? Math.max(0, totalMs - (Date.now() - startedAt)) : undefined

    let fiber: Fiber.RuntimeFiber<void, AIError> | undefined
    let closed = false
    let totalTimer: ReturnType<typeof setTimeout> | undefined
    let chunkTimer: ReturnType<typeof setTimeout> | undefined
    let onAbort: (() => void) | undefined

    const clearAllTimers = (): void => {
      if (totalTimer !== undefined) {
        clearTimeout(totalTimer)
        totalTimer = undefined
      }
      if (chunkTimer !== undefined) {
        clearTimeout(chunkTimer)
        chunkTimer = undefined
      }
      if (onAbort !== undefined) {
        combinedSignal.removeEventListener("abort", onAbort)
        onAbort = undefined
      }
    }

    const bodyStream = new ReadableStream<Uint8Array>({
      start(streamController): void {
        const failStream = (err: AIError): void => {
          if (closed) {
            return
          }
          closed = true
          clearAllTimers()
          try {
            streamController.error(err)
          } catch (ctrlErr: unknown) {
            void ctrlErr
          }
          if (fiber) {
            void Runtime.runPromise(runtime)(Fiber.interruptFork(fiber))
          }
        }

        const armChunkTimer = (): void => {
          if (chunkTimer !== undefined) {
            clearTimeout(chunkTimer)
            chunkTimer = undefined
          }
          if (chunkMs !== undefined && !closed) {
            chunkTimer = setTimeout(() => {
              failStream(
                new AIError({
                  details: { kind: "timeout", timeoutMs: chunkMs },
                  message: `Stream chunk timed out after ${chunkMs}ms`,
                }),
              )
            }, chunkMs)
          }
        }

        if (remainingTotalMs !== undefined) {
          totalTimer = setTimeout(() => {
            failStream(
              new AIError({
                details: {
                  kind: "timeout",
                  ...(totalMs !== undefined ? { timeoutMs: totalMs } : {}),
                },
                message: `Request timed out after ${totalMs}ms`,
              }),
            )
          }, remainingTotalMs)
        }

        onAbort = (): void => {
          failStream(
            new AIError({
              details: { kind: "network", code: "ABORT_ERR" },
              message: "Stream aborted",
              isRetryable: false,
            }),
          )
        }

        if (combinedSignal.aborted) {
          onAbort()
          return
        }
        combinedSignal.addEventListener("abort", onAbort, { once: true })
        armChunkTimer()

        const pump = res.stream.pipe(
          Stream.mapError((err) => toAIError(err)),
          Stream.runForEach((chunk) =>
            Effect.sync(() => {
              if (!closed) {
                armChunkTimer()
                streamController.enqueue(chunk)
              }
            }),
          ),
        )

        fiber = Runtime.runFork(runtime)(pump)
        fiber.addObserver((exit) => {
          if (closed) {
            return
          }
          closed = true
          clearAllTimers()
          if (Exit.isSuccess(exit)) {
            try {
              streamController.close()
            } catch (closeErr: unknown) {
              void closeErr
            }
          } else {
            try {
              streamController.error(toAIError(exit.cause))
            } catch (errErr: unknown) {
              void errErr
            }
          }
        })
      },
      cancel(): void {
        closed = true
        clearAllTimers()
        if (fiber) {
          void Runtime.runPromise(runtime)(Fiber.interruptFork(fiber))
        }
      },
    })

    return new Response(bodyStream, { status: res.status, headers: resHeaders })
  }
  return bridged as typeof globalThis.fetch
}

const isEffectStream = (value: unknown): value is Stream.Stream<StreamEvent, AIError> =>
  typeof value === "object" && value !== null && Stream.StreamTypeId in value

const asyncIterableToStream = (
  iterable: AsyncIterable<StreamEvent>,
  controller: AbortController,
): Stream.Stream<StreamEvent, AIError> =>
  Stream.async<StreamEvent, AIError>((emit) => {
    const iterator = iterable[Symbol.asyncIterator]()
    let closed = false

    const pump = async (): Promise<void> => {
      try {
        while (!closed) {
          const step = await iterator.next()
          if (closed) {
            break
          }
          if (step.done) {
            void emit.end()
            break
          }
          void emit.single(step.value)
        }
      } catch (error: unknown) {
        if (!closed) {
          void emit.fail(toAIError(error))
        }
      }
    }

    void pump()

    return Effect.sync(() => {
      closed = true
      controller.abort()
      void iterator.return?.().catch(() => undefined)
    })
  })

const addNum = (a: number | undefined, b: number | undefined): number | undefined => {
  if (a === undefined && b === undefined) {
    return undefined
  }
  return (a ?? 0) + (b ?? 0)
}

export const sumUsage = (acc: Usage | undefined, next: Usage | undefined): Usage | undefined => {
  if (acc === undefined) {
    return next
  }
  if (next === undefined) {
    return acc
  }
  const inputTokens = addNum(acc.inputTokens, next.inputTokens)
  const outputTokens = addNum(acc.outputTokens, next.outputTokens)
  const totalTokens = addNum(acc.totalTokens, next.totalTokens)
  const reasoningTokens = addNum(acc.reasoningTokens, next.reasoningTokens)
  const cacheReadInputTokens = addNum(acc.cacheReadInputTokens, next.cacheReadInputTokens)
  const cacheWriteInputTokens = addNum(acc.cacheWriteInputTokens, next.cacheWriteInputTokens)
  const cost = addNum(acc.cost, next.cost)

  return {
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(totalTokens !== undefined ? { totalTokens } : {}),
    ...(reasoningTokens !== undefined ? { reasoningTokens } : {}),
    ...(cacheReadInputTokens !== undefined ? { cacheReadInputTokens } : {}),
    ...(cacheWriteInputTokens !== undefined ? { cacheWriteInputTokens } : {}),
    ...(cost !== undefined ? { cost } : {}),
  }
}

const convertHiddenToolCallToTextMessage = (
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

const decodeStructuredCall = async (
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

const makeMissingStructuredOutputError = (stepResponse: GenerationResponse): AIError =>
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

const applySingleTurnSchemaToStream = (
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

const executeToolCallEffect = (
  call: ToolCallPart,
  toolsByName: ReadonlyMap<string, ToolDefinition>,
  signal: AbortSignal,
): Effect.Effect<ToolResultPart> =>
  Effect.gen(function* () {
    const invalidJson = getInvalidToolJsonMeta(call.input)
    if (invalidJson !== undefined) {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: {
          error: `Invalid JSON arguments for tool "${call.name}": ${invalidJson.error}`,
          raw: invalidJson.raw,
        },
        isError: true,
      }
    }

    const toolDef = toolsByName.get(call.name)
    if (!toolDef) {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: `Unknown tool "${call.name}"` },
        isError: true,
      }
    }

    const validatedInput = yield* Effect.tryPromise({
      try: () => validateToolInput(toolDef, call.input),
      catch: (err) => toAIError(err),
    }).pipe(
      Effect.either,
    )

    if (validatedInput._tag === "Left") {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: validatedInput.left.message },
        isError: true,
      }
    }

    const execFn =
      "execute" in toolDef && typeof toolDef.execute === "function"
        ? (toolDef.execute as (
            input: unknown,
            context: { readonly signal: AbortSignal },
          ) => unknown)
        : undefined

    if (!execFn) {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: `Tool "${call.name}" has no execute handler` },
        isError: true,
      }
    }

    const rawResult = yield* Effect.tryPromise({
      try: async () => {
        const out = execFn(validatedInput.right, { signal })
        if (Effect.isEffect(out)) {
          return await Effect.runPromise(out as Effect.Effect<unknown, unknown, never>)
        }
        return await out
      },
      catch: (err) => err,
    }).pipe(Effect.either)

    if (rawResult._tag === "Left") {
      const err = rawResult.left
      const msg = err instanceof Error ? err.message : String(err)
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: msg },
        isError: true,
      }
    }

    const validatedOutput = yield* Effect.tryPromise({
      try: () => validateToolOutput(toolDef, rawResult.right),
      catch: (err) => toAIError(err),
    }).pipe(Effect.either)

    if (validatedOutput._tag === "Left") {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: validatedOutput.left.message },
        isError: true,
      }
    }

    return {
      type: "tool-result" as const,
      id: call.id,
      name: call.name,
      output: validatedOutput.right,
    }
  })

const evaluateUntilPredicate = (
  untilFn: unknown,
  steps: ReadonlyArray<LoopStep>,
): Effect.Effect<boolean, AIError> => {
  if (typeof untilFn !== "function") {
    return Effect.succeed(false)
  }
  return Effect.tryPromise({
    try: async () => {
      const res = (untilFn as (ctx: { readonly steps: ReadonlyArray<LoopStep> }) => unknown)({
        steps: [...steps],
      })
      if (Effect.isEffect(res)) {
        return Boolean(await Effect.runPromise(res as Effect.Effect<unknown, unknown, never>))
      }
      return Boolean(await res)
    },
    catch: (err) => toAIError(err),
  })
}

export const collectStreamEvents = <T = unknown>(
  events: ReadonlyArray<StreamEvent>,
): CollectedResult<T> => {
  const steps: Array<LoopStep> = []
  const messages: Array<MessageType> = []
  let hasStepEvents = false
  let currentToolResults: Array<ToolResultPart> = []
  let finalMessage: AssistantMessage | undefined
  let finalFinish: Finish = { reason: "stop" }
  let finalUsage: Usage | undefined
  let finalObject: unknown

  for (const ev of events) {
    switch (ev.type) {
      case "step-start":
        hasStepEvents = true
        currentToolResults = []
        break
      case "tool-result":
        currentToolResults.push({
          type: "tool-result",
          id: ev.id,
          name: ev.name,
          output: ev.output,
          ...(ev.isError !== undefined ? { isError: ev.isError } : {}),
          ...(ev.providerExecuted !== undefined ? { providerExecuted: ev.providerExecuted } : {}),
        })
        break
      case "step-finish": {
        const msg = ev.message ?? Message.assistant([])
        steps.push({
          message: msg,
          ...(ev.usage !== undefined ? { usage: ev.usage } : {}),
          finish: ev.finish,
        })
        messages.push(msg)
        if (currentToolResults.length > 0) {
          messages.push(Message.tool(currentToolResults))
        }
        currentToolResults = []
        break
      }
      case "finish":
        finalFinish = ev.finish
        if (ev.usage !== undefined) {
          finalUsage = ev.usage
        }
        if (ev.message !== undefined) {
          finalMessage = ev.message
        }
        if ("object" in ev && ev.object !== undefined) {
          finalObject = ev.object
        }
        break
      default:
        break
    }
  }

  if (!hasStepEvents) {
    const single = collectEventsToGenerationResponse(events)
    return {
      message: single.message,
      steps: [
        {
          message: single.message,
          ...(single.usage !== undefined ? { usage: single.usage } : {}),
          finish: single.finish,
        },
      ],
      messages: [single.message],
      ...(single.usage !== undefined ? { usage: single.usage } : {}),
      finish: single.finish,
      ...(single.object !== undefined ? { object: single.object as T } : {}),
    }
  }

  const lastStep = steps[steps.length - 1]
  const resolvedMessage = finalMessage ?? lastStep?.message ?? Message.assistant([])

  return {
    message: resolvedMessage,
    steps,
    messages,
    ...(finalUsage !== undefined ? { usage: finalUsage } : {}),
    finish: finalFinish,
    ...(finalObject !== undefined ? { object: finalObject as T } : {}),
  }
}

const isForcedToolChoice = (choice: ToolChoice | undefined): boolean =>
  choice === "required" || (typeof choice === "object" && choice !== null && choice.type === "tool")

const makeLoopStreamImpl = (
  runStepStream: (request: LLMRequest) => Stream.Stream<StreamEvent, AIError>,
  input: RequestInput | LLMRequest,
): Stream.Stream<StreamEvent, AIError> =>
  Stream.unwrapScoped(
    Effect.gen(function* () {
      const initialRequest = yield* Effect.try({
        try: () => buildLLMRequest(input),
        catch: (error) => toAIError(error),
      })

      const loopAbort = new AbortController()
      yield* Effect.addFinalizer(() => Effect.sync(() => loopAbort.abort()))

      const toolsByName = new Map<string, ToolDefinition>()
      for (const toolDef of initialRequest.tools ?? []) {
        toolsByName.set(toolDef.name, toolDef)
      }

      const hiddenName =
        initialRequest.schema !== undefined
          ? resolveStructuredOutputToolName(initialRequest.tools)
          : undefined

      return Stream.async<StreamEvent, AIError>((emit) => {
        let cancelled = false

        const runner = Effect.gen(function* () {
          let currentMessages: Array<MessageType> = [...initialRequest.messages]
          let currentToolChoice: ToolChoice | undefined = initialRequest.toolChoice
          const steps: Array<LoopStep> = []
          let totalUsage: Usage | undefined
          let stepIndex = 0

          while (!cancelled) {
            const stepRequest: LLMRequest = {
              ...initialRequest,
              messages: currentMessages,
              ...(currentToolChoice !== undefined ? { toolChoice: currentToolChoice } : {}),
            }
            loopInternalStepRequests.add(stepRequest)

            yield* Effect.sync(() => {
              void emit.single(StreamEvent.stepStart({ step: stepIndex }))
            })

            const stepEvents: Array<StreamEvent> = []
            yield* runStepStream(stepRequest).pipe(
              Stream.runForEach((ev) =>
                Effect.sync(() => {
                  stepEvents.push(ev)
                  if (ev.type !== "finish") {
                    void emit.single(ev)
                  }
                }),
              ),
            )

            const stepResponse = collectEventsToGenerationResponse(stepEvents)
            const stepRecord: LoopStep = {
              message: stepResponse.message,
              ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
              finish: stepResponse.finish,
            }
            steps.push(stepRecord)
            totalUsage = sumUsage(totalUsage, stepResponse.usage)

            const stepCalls = Message.toolCalls(stepResponse.message).filter(
              (tc) => !tc.providerExecuted,
            )

            if (hiddenName !== undefined && initialRequest.schema !== undefined) {
              const hiddenCall = stepCalls.find((tc) => tc.name === hiddenName)
              const normalCalls = stepCalls.filter((tc) => tc.name !== hiddenName)

              if (hiddenCall !== undefined) {
                const decoded = yield* Effect.tryPromise({
                  try: () => decodeStructuredCall(initialRequest.schema, hiddenCall, stepResponse),
                  catch: (err) => toAIError(err),
                })

                if (normalCalls.length === 0) {
                  const transformedMsg = convertHiddenToolCallToTextMessage(
                    stepResponse.message,
                    hiddenCall.id,
                    decoded,
                  )
                  yield* Effect.sync(() => {
                    void emit.single(
                      StreamEvent.stepFinish({
                        finish: stepResponse.finish,
                        ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
                        message: transformedMsg,
                      }),
                    )
                    void emit.single(
                      StreamEvent.finish({
                        finish: stepResponse.finish,
                        ...(totalUsage !== undefined ? { usage: totalUsage } : {}),
                        message: transformedMsg,
                        object: decoded,
                      }),
                    )
                  })
                  return
                }

                // Mixed hidden tool + normal tools: execute normal tools, keep hidden call with plain success result
                const results = yield* Effect.forEach(
                  stepCalls,
                  (tc) =>
                    tc.id === hiddenCall.id
                      ? Effect.succeed<ToolResultPart>({
                          type: "tool-result",
                          id: tc.id,
                          name: tc.name,
                          output: { ok: true },
                        })
                      : executeToolCallEffect(tc, toolsByName, loopAbort.signal),
                  { concurrency: "unbounded" },
                )

                yield* Effect.sync(() => {
                  for (const res of results) {
                    void emit.single(StreamEvent.toolResult(res))
                  }
                  void emit.single(
                    StreamEvent.stepFinish({
                      finish: stepResponse.finish,
                      ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
                      message: stepResponse.message,
                    }),
                  )
                  void emit.single(
                    StreamEvent.finish({
                      finish: stepResponse.finish,
                      ...(totalUsage !== undefined ? { usage: totalUsage } : {}),
                      message: stepResponse.message,
                      object: decoded,
                    }),
                  )
                })
                return
              }
            }

            if (stepCalls.length === 0 || stepResponse.finish.reason === "length") {
              if (hiddenName !== undefined && initialRequest.schema !== undefined) {
                return yield* Effect.fail(makeMissingStructuredOutputError(stepResponse))
              }
              yield* Effect.sync(() => {
                void emit.single(
                  StreamEvent.stepFinish({
                    finish: stepResponse.finish,
                    ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
                    message: stepResponse.message,
                  }),
                )
                void emit.single(
                  StreamEvent.finish({
                    finish: stepResponse.finish,
                    ...(totalUsage !== undefined ? { usage: totalUsage } : {}),
                    message: stepResponse.message,
                  }),
                )
              })
              return
            }

            if (initialRequest.until !== undefined) {
              const shouldStop = yield* evaluateUntilPredicate(initialRequest.until, steps)
              if (shouldStop) {
                if (hiddenName !== undefined && initialRequest.schema !== undefined) {
                  return yield* Effect.fail(makeMissingStructuredOutputError(stepResponse))
                }
                yield* Effect.sync(() => {
                  void emit.single(
                    StreamEvent.stepFinish({
                      finish: stepResponse.finish,
                      ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
                      message: stepResponse.message,
                    }),
                  )
                  void emit.single(
                    StreamEvent.finish({
                      finish: stepResponse.finish,
                      ...(totalUsage !== undefined ? { usage: totalUsage } : {}),
                      message: stepResponse.message,
                    }),
                  )
                })
                return
              }
            }

            const results = yield* Effect.forEach(
              stepCalls,
              (tc) => executeToolCallEffect(tc, toolsByName, loopAbort.signal),
              { concurrency: "unbounded" },
            )

            yield* Effect.sync(() => {
              for (const res of results) {
                void emit.single(StreamEvent.toolResult(res))
              }
              void emit.single(
                StreamEvent.stepFinish({
                  finish: stepResponse.finish,
                  ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
                  message: stepResponse.message,
                }),
              )
            })

            currentMessages = [...currentMessages, stepResponse.message, Message.tool(results)]
            if (isForcedToolChoice(currentToolChoice)) {
              currentToolChoice = "auto"
            }
            stepIndex += 1
          }
        })

        const fiber = Effect.runFork(runner)
        fiber.addObserver((exit) => {
          if (cancelled) {
            return
          }
          if (Exit.isSuccess(exit)) {
            void emit.end()
          } else {
            void emit.fail(toAIError(exit.cause))
          }
        })

        return Effect.sync(() => {
          cancelled = true
          loopAbort.abort()
          void Effect.runFork(Fiber.interrupt(fiber))
        })
      })
    }),
  )

const makeAIService = (executor: RequestExecutorService): AIService => {
  const stream: AIService["stream"] = (input) => {
    return Stream.unwrapScoped(
      Effect.gen(function* () {
        const isLoopStep = typeof input === "object" && input !== null && loopInternalStepRequests.has(input)
        const request = yield* Effect.try({
          try: () => buildLLMRequest(input),
          catch: (error) => toAIError(error),
        })

        // Validate compilation, required baseURL, and option layering before any network I/O
        const compiled = yield* Effect.try({
          try: () => compileRequestInternal(request, { redactSecrets: false }),
          catch: (error) => toAIError(error),
        })

        const handler = getApiStreamHandler(request.model.api)
        if (!handler) {
          return Stream.fail(
            new AIError({
              reason: new UnsupportedOperation({
                message: `API "${request.model.api.name}" has no stream implementation`,
                operation: request.model.api.name,
              }),
            }),
          )
        }

        let origin: string | undefined
        try {
          origin = new URL(compiled.url).origin
        } catch (error: unknown) {
          void error
          origin = undefined
        }

        const runtime = yield* Effect.runtime<never>()
        const controller = new AbortController()

        const executorFetch = makeExecutorFetch(
          executor,
          runtime,
          {
            ...(compiled.timeout !== undefined ? { timeout: compiled.timeout } : {}),
            ...(request.http?.fetch !== undefined ? { fetch: request.http.fetch } : {}),
          },
          controller.signal,
        )

        // Probe whether handler returns an Effect Stream or Promise AsyncIterable
        const executeBound: RequestExecutorService["execute"] = (req, opts) =>
          executor.execute(req, {
            ...(compiled.timeout !== undefined ? { timeout: compiled.timeout } : {}),
            ...(request.http?.fetch !== undefined ? { fetch: request.http.fetch } : {}),
            ...opts,
          })

        const rawResult = yield* Effect.try({
          try: () => {
            if (handler.length >= 3) {
              // Provide both `execute` and `fetch`/`signal` on context so either API style works cleanly
              const combinedCtx = {
                execute: executeBound,
                fetch: executorFetch,
                signal: controller.signal,
              }
              return (handler as unknown as (
                r: typeof request,
                m: typeof request.model,
                c: typeof combinedCtx,
              ) => unknown)(request, request.model, combinedCtx)
            }
            return (handler as EffectApiStreamFn<"language">)(request, request.model, { execute: executeBound })
          },
          catch: (error) => toAIError(error),
        })

        const baseStream: Stream.Stream<StreamEvent, AIError> = isEffectStream(rawResult)
          ? rawResult
          : asyncIterableToStream(rawResult as AsyncIterable<StreamEvent>, controller)

        const filteredStream = request.includeRaw
          ? baseStream
          : baseStream.pipe(Stream.filter((event) => event.type !== "raw"))

        const schemaWrappedStream =
          !isLoopStep && request.schema !== undefined
            ? applySingleTurnSchemaToStream(
                filteredStream,
                request.schema,
                resolveStructuredOutputToolName(request.tools),
              )
            : filteredStream

        return withProviderOrigin(origin, schemaWrappedStream)
      }),
    )
  }

  const generate: AIService["generate"] = (input) => {
    return Stream.runCollect(stream(input)).pipe(
      Effect.map((chunk) => collectEventsToGenerationResponse([...chunk])),
    )
  }

  return {
    generate,
    stream,
    image: makeUnsupportedMediaGroup("image"),
    video: makeUnsupportedMediaGroup("video"),
    speech: makeUnsupportedMediaGroup("speech"),
    transcription: makeUnsupportedMediaGroup("transcription"),
    decision: makeUnsupportedMediaGroup("decision"),
    embedding: makeUnsupportedMediaGroup("embedding"),
  }
}

export const AILayer: Layer.Layer<AIServiceTag, never, RequestExecutorTag> = Layer.effect(
  AIServiceTag,
  Effect.map(RequestExecutorTag, makeAIService),
)

export const AI = {
  Service: AIServiceTag,
  layer: AILayer,
  fetchLayer: AILayer.pipe(Layer.provideMerge(RequestExecutor.fetchLayer)),
  layerWith: (executorLayer: Layer.Layer<RequestExecutorTag>): Layer.Layer<AIServiceTag | RequestExecutorTag> =>
    AILayer.pipe(Layer.provideMerge(executorLayer)),
} as const

type MediaGroupName = "image" | "video" | "speech" | "transcription" | "decision" | "embedding"

const makeDelegatingMediaGroup = (group: MediaGroupName) => ({
  request: (_input: unknown): never => {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: `ai.${group} is not implemented in this slice`,
        operation: group,
      }),
    })
  },
  generate: (input: unknown) =>
    Effect.flatMap(AIServiceTag, (service) => service[group].generate(input)),
  stream: (input: unknown) =>
    Stream.unwrap(Effect.map(AIServiceTag, (service) => service[group].stream(input))),
  start: (input: unknown) =>
    Effect.flatMap(AIServiceTag, (service) => service[group].start(input)),
  status: (model: unknown, id: string) =>
    Effect.flatMap(AIServiceTag, (service) => service[group].status(model, id)),
  result: (model: unknown, id: string) =>
    Effect.flatMap(AIServiceTag, (service) => service[group].result(model, id)),
  cancel: (model: unknown, id: string) =>
    Effect.flatMap(AIServiceTag, (service) => service[group].cancel(model, id)),
})

export type EffectRequestInput<
  M extends ModelRecord<"language", Record<string, unknown>> = ModelRecord<"language", Record<string, unknown>>,
  Tools extends ToolsInput = ToolsInput,
  S = unknown,
> = Omit<RequestInput<M, S>, "tools" | "toolChoice" | "until"> & {
  readonly tools?: Tools
  readonly toolChoice?:
    | "auto"
    | "none"
    | "required"
    | {
        readonly type: "tool"
        readonly name: Tools extends ReadonlyArray<infer Item>
          ? Item extends { readonly name: infer N extends string }
            ? string extends N
              ? string
              : N
            : string
          : Tools extends Readonly<Record<string, infer Item>>
            ? Item extends { readonly name: infer N extends string }
              ? string extends N
                ? string
                : N
              : string
            : string
      }
  readonly until?: EffectLoopUntilFn
}

const aiRequest = <
  M extends ModelRecord<"language", Record<string, unknown>>,
  Tools extends ToolsInput = ToolsInput,
  S extends SchemaInput<unknown> | undefined = undefined,
>(
  input: EffectRequestInput<M, Tools, InferSchemaType<S>> | LLMRequest<M, InferSchemaType<S>>,
): LLMRequest<M, InferSchemaType<S>> => buildLLMRequest(input as RequestInput<M>) as LLMRequest<M, InferSchemaType<S>>

export const ai = {
  request: aiRequest,
  generate: <
    M extends ModelRecord<"language", Record<string, unknown>>,
    Tools extends ToolsInput = ToolsInput,
    S extends SchemaInput<unknown> | undefined = undefined,
  >(
    input:
      | (EffectRequestInput<M, Tools, InferSchemaType<S>> & { readonly schema?: S })
      | LLMRequest<M, InferSchemaType<S>>,
  ): Effect.Effect<
    S extends undefined
      ? GenerationResponse
      : Omit<GenerationResponse, "object"> & { readonly object: InferSchemaType<S> },
    AIError,
    AIServiceTag
  > =>
    Effect.flatMap(AIServiceTag, (service) => {
      const req = buildLLMRequest(input as RequestInput<M>)
      // Ensure single-turn schema decoding runs even when AIService is a test double (TestLLM/TestAI)
      if (req.schema !== undefined) {
        const hiddenName = resolveStructuredOutputToolName(req.tools)
        loopInternalStepRequests.add(req)
        return Stream.runCollect(
          applySingleTurnSchemaToStream(service.stream(req), req.schema, hiddenName),
        ).pipe(Effect.map((chunk) => collectEventsToGenerationResponse([...chunk])))
      }
      return service.generate(req)
    }) as Effect.Effect<
      S extends undefined
        ? GenerationResponse
        : Omit<GenerationResponse, "object"> & { readonly object: InferSchemaType<S> },
      AIError,
      AIServiceTag
    >,
  stream: <
    M extends ModelRecord<"language", Record<string, unknown>>,
    Tools extends ToolsInput = ToolsInput,
    S extends SchemaInput<unknown> | undefined = undefined,
  >(
    input: EffectRequestInput<M, Tools, InferSchemaType<S>> | LLMRequest<M, InferSchemaType<S>>,
  ): Stream.Stream<StreamEvent, AIError, AIServiceTag> =>
    Stream.unwrap(
      Effect.map(AIServiceTag, (service) => {
        const req = buildLLMRequest(input as RequestInput<M>)
        if (req.schema !== undefined) {
          const hiddenName = resolveStructuredOutputToolName(req.tools)
          loopInternalStepRequests.add(req)
          return applySingleTurnSchemaToStream(service.stream(req), req.schema, hiddenName)
        }
        return service.stream(req)
      }),
    ),
  loop: <
    M extends ModelRecord<"language", Record<string, unknown>>,
    Tools extends ToolsInput = ToolsInput,
    S extends SchemaInput<unknown> | undefined = undefined,
  >(
    input: EffectRequestInput<M, Tools, InferSchemaType<S>> | LLMRequest<M, InferSchemaType<S>>,
  ): Stream.Stream<StreamEvent, AIError, AIServiceTag> =>
    Stream.unwrap(
      Effect.map(AIServiceTag, (service) =>
        makeLoopStreamImpl((stepReq) => service.stream(stepReq), input as RequestInput<M>),
      ),
    ),
  collect: <T = unknown>(
    stream: Stream.Stream<StreamEvent, AIError, AIServiceTag>,
  ): Effect.Effect<CollectedResult<T>, AIError, AIServiceTag> =>
    Stream.runCollect(stream).pipe(
      Effect.map((chunk) => collectStreamEvents<T>([...chunk])),
    ),
  object: <
    M extends ModelRecord<"language", Record<string, unknown>>,
    S extends SchemaInput<unknown>,
    Tools extends ToolsInput = ToolsInput,
  >(
    input: EffectRequestInput<M, Tools, InferSchemaType<S>> & { readonly schema: S },
  ): Effect.Effect<InferSchemaType<S>, AIError, AIServiceTag> =>
    Effect.flatMap(AIServiceTag, (service) => {
      const req = buildLLMRequest(input as RequestInput<M>)
      const hiddenName = resolveStructuredOutputToolName(req.tools)
      loopInternalStepRequests.add(req)
      return Stream.runCollect(
        applySingleTurnSchemaToStream(service.stream(req), req.schema, hiddenName),
      ).pipe(
        Effect.flatMap((chunk) => {
          const res = collectEventsToGenerationResponse([...chunk])
          if (res.object === undefined && res.finish.reason !== "stop") {
            return Effect.fail(makeMissingStructuredOutputError(res))
          }
          return Effect.succeed(res.object as InferSchemaType<S>)
        }),
      )
    }),
  image: makeDelegatingMediaGroup("image"),
  video: makeDelegatingMediaGroup("video"),
  speech: makeDelegatingMediaGroup("speech"),
  transcription: makeDelegatingMediaGroup("transcription"),
  decision: makeDelegatingMediaGroup("decision"),
  embedding: makeDelegatingMediaGroup("embedding"),
} as const

export type { PromiseApiStreamFn }
