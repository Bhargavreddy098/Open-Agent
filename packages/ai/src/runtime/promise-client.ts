import { Chunk, Effect, Exit, Fiber, ManagedRuntime, Queue, Scope, Stream } from "effect"
import { AIError, InvalidRequest, toAIError } from "../core/errors.ts"
import {
  Media as InternalMedia,
  MediaAsset as InternalMediaAsset,
  sniffMediaType,
  tagFetchMiddleware,
} from "../core/media.ts"
import {
  Message as InternalMessage,
  ToolCallPart as InternalToolCallPart,
  ToolResultPart as InternalToolResultPart,
} from "../core/message.ts"
import { buildLLMRequest } from "../core/request.ts"
import { StreamEvent as InternalStreamEvent } from "../core/stream-event.ts"
import {
  ToolDefinition as InternalToolDefinition,
  makePromiseTool,
} from "../core/tool.ts"
import { RequestExecutorTag, fetchMiddlewareToHttpMiddleware } from "../core/transport.ts"
import type {
  AIClient,
  AssistantContentPart,
  AssistantMessage,
  CallOptions,
  CollectedResult,
  FetchMiddleware,
  Finish as FinishType,
  FinishReason,
  GenerationOptions as GenerationOptionsType,
  InferPublicSchema,
  LLMRequest,
  MediaAsset,
  Message as MessageType,
  ModelKind,
  ModelRecord,
  PromiseApiDefinition,
  PromiseApiMakeConfig,
  PromiseProviderApisConfig,
  PromiseProviderFactory,
  PromiseProviderMakeConfig,
  PromiseTool,
  ProviderAuthConfig,
  PublicSchemaInput,
  RequestInput,
  StreamEvent as StreamEventType,
  ToolCallPart as ToolCallPartType,
  ToolDefinition as ToolDefinitionType,
  ToolExecuteContext,
  ToolMessage,
  ToolResultPart as ToolResultPartType,
  TypedGenerationResponse,
  Usage as UsageType,
  UserMediaInput,
  UserMessage,
} from "../public-types.ts"
import { Api as InternalApi } from "../registry/api.ts"
import { Provider as InternalProvider } from "../registry/provider.ts"
import { AI as EffectAI, AIServiceTag, ai as effectAi, collectStreamEvents } from "./ai-service.ts"
import { RequestExecutor } from "./executor.ts"

const makeDisposedError = (): AIError =>
  new AIError({
    details: { kind: "invalid-request", code: "CLIENT_DISPOSED" },
    message: "AI client has been disposed",
    isRetryable: false,
  })

const linkAbortSignals = (
  clientControllers: Set<AbortController>,
  callerSignal?: AbortSignal,
): { readonly controller: AbortController; readonly cleanup: () => void } => {
  const controller = new AbortController()
  clientControllers.add(controller)

  const onCallerAbort = (): void => {
    controller.abort(callerSignal?.reason)
  }

  if (callerSignal) {
    if (callerSignal.aborted) {
      controller.abort(callerSignal.reason)
    } else {
      callerSignal.addEventListener("abort", onCallerAbort, { once: true })
    }
  }

  return {
    controller,
    cleanup: (): void => {
      clientControllers.delete(controller)
      if (callerSignal) {
        callerSignal.removeEventListener("abort", onCallerAbort)
      }
    },
  }
}

const makePromiseClient = (options?: {
  readonly fetch?: typeof globalThis.fetch
  readonly middleware?: FetchMiddleware
}): AIClient => {
  const baseFetch = options?.fetch ?? globalThis.fetch
  const baseExecutorLayer = RequestExecutor.makeLayer(baseFetch)
  const executorLayer = options?.middleware
    ? RequestExecutor.middleware(fetchMiddlewareToHttpMiddleware(options.middleware), baseExecutorLayer)
    : baseExecutorLayer
  const runtime = ManagedRuntime.make(EffectAI.layerWith(executorLayer))

  let disposed = false
  const activeControllers = new Set<AbortController>()
  const activeFibers = new Set<Fiber.RuntimeFiber<unknown, unknown>>()

  const assertActive = (): void => {
    if (disposed) {
      throw makeDisposedError()
    }
  }

  const runEffect = async <A>(
    effect: Effect.Effect<A, AIError, AIServiceTag | RequestExecutorTag>,
    callOptions?: CallOptions,
  ): Promise<A> => {
    assertActive()
    const { controller, cleanup } = linkAbortSignals(activeControllers, callOptions?.signal)
    const wrapped = callOptions?.middleware
      ? RequestExecutor.withMiddleware(fetchMiddlewareToHttpMiddleware(callOptions.middleware))(effect)
      : effect

    const fiber = runtime.runFork(wrapped)
    activeFibers.add(fiber)

    const onAbort = (): void => {
      void runtime.runPromise(Fiber.interruptFork(fiber))
    }
    if (controller.signal.aborted) {
      onAbort()
    } else {
      controller.signal.addEventListener("abort", onAbort, { once: true })
    }

    try {
      const exit = await runtime.runPromise(Fiber.await(fiber))
      if (Exit.isSuccess(exit)) {
        return exit.value
      }
      throw toAIError(exit.cause)
    } catch (error: unknown) {
      throw toAIError(error)
    } finally {
      activeFibers.delete(fiber)
      controller.signal.removeEventListener("abort", onAbort)
      cleanup()
    }
  }

  const toInternalAsset = (asset: MediaAsset): InternalMediaAsset => {
    if (asset instanceof InternalMediaAsset) {
      return asset
    }
    throw new AIError({
      reason: new InvalidRequest({ message: "Invalid Media.Asset instance", parameter: "asset" }),
    })
  }

  const request: AIClient["request"] = ((
    input: RequestInput | LLMRequest,
  ): LLMRequest => {
    assertActive()
    try {
      return buildLLMRequest(input as Parameters<typeof buildLLMRequest>[0]) as unknown as LLMRequest
    } catch (error: unknown) {
      throw toAIError(error)
    }
  }) as AIClient["request"]

  const generate: AIClient["generate"] = (async (
    input: RequestInput | LLMRequest,
    callOptions?: CallOptions,
  ): Promise<TypedGenerationResponse> => {
    try {
      const req = request(input)
      return (await runEffect(
        effectAi.generate(req as unknown as Parameters<typeof effectAi.generate>[0]),
        callOptions,
      )) as unknown as TypedGenerationResponse
    } catch (error: unknown) {
      throw toAIError(error)
    }
  }) as AIClient["generate"]

  const text: AIClient["text"] = async <M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
    callOptions?: CallOptions,
  ): Promise<string> => {
    try {
      const response = await generate(input, callOptions)
      return InternalMessage.text(response.message as unknown as Parameters<typeof InternalMessage.text>[0])
    } catch (error: unknown) {
      throw toAIError(error)
    }
  }

  const runStreamBridge = (
    effStreamFactory: (req: ReturnType<typeof request>) => Stream.Stream<InternalStreamEvent, AIError, AIServiceTag>,
    input: RequestInput | LLMRequest,
    callOptions?: CallOptions,
  ): AsyncIterable<StreamEventType> => {
    return {
      async *[Symbol.asyncIterator](): AsyncIterator<StreamEventType> {
        assertActive()
        const req = request(input)
        const { controller, cleanup } = linkAbortSignals(activeControllers, callOptions?.signal)

        let fiberHandle: ReturnType<typeof runtime.runFork> | undefined
        try {
          const baseEffStream = effStreamFactory(req)
          const effStream = callOptions?.middleware
            ? RequestExecutor.withStreamMiddleware(fetchMiddlewareToHttpMiddleware(callOptions.middleware))(
                baseEffStream,
              )
            : baseEffStream

          const queue = await runtime.runPromise(
            Queue.unbounded<
              | { readonly _tag: "event"; readonly value: StreamEventType }
              | { readonly _tag: "end" }
              | { readonly _tag: "fail"; readonly error: AIError }
            >(),
          )

          const producer = Effect.scoped(
            Effect.gen(function* () {
              yield* Stream.runForEach(effStream, (ev) =>
                Queue.offer(queue, { _tag: "event", value: ev as unknown as StreamEventType }),
              )
              yield* Queue.offer(queue, { _tag: "end" })
            }),
          ).pipe(
            Effect.catchAllCause((cause) =>
              Queue.offer(queue, { _tag: "fail", error: toAIError(cause) }),
            ),
          )

          fiberHandle = runtime.runFork(producer)
          activeFibers.add(fiberHandle)
          const onAbort = (): void => {
            void runtime.runPromise(
              Queue.offer(queue, {
                _tag: "fail",
                error: new AIError({
                  details: { kind: "network", code: "ABORT_ERR" },
                  message: "Stream aborted",
                  isRetryable: false,
                }),
              }),
            )
            if (fiberHandle) {
              void runtime.runPromise(Fiber.interruptFork(fiberHandle))
            }
          }

          if (controller.signal.aborted) {
            onAbort()
          } else {
            controller.signal.addEventListener("abort", onAbort, { once: true })
          }

          try {
            while (true) {
              const item = await runtime.runPromise(Queue.take(queue))
              if (item._tag === "end") {
                break
              }
              if (item._tag === "fail") {
                throw item.error
              }
              yield item.value
            }
          } finally {
            controller.signal.removeEventListener("abort", onAbort)
            if (!disposed) {
              try {
                await runtime.runPromise(Queue.shutdown(queue))
              } catch (shutdownErr: unknown) {
                void shutdownErr
              }
            }
          }
        } catch (error: unknown) {
          throw toAIError(error)
        } finally {
          if (fiberHandle) {
            activeFibers.delete(fiberHandle)
            if (!disposed) {
              try {
                await runtime.runPromise(Fiber.interrupt(fiberHandle))
              } catch (interruptError: unknown) {
                void interruptError
              }
            }
          }
          cleanup()
        }
      },
    }
  }

  const stream: AIClient["stream"] = (
    input: RequestInput | LLMRequest,
    callOptions?: CallOptions,
  ): AsyncIterable<StreamEventType> =>
    runStreamBridge(
      (req) => effectAi.stream(req as unknown as Parameters<typeof effectAi.stream>[0]),
      input,
      callOptions,
    )

  const loop: AIClient["loop"] = (
    input: RequestInput | LLMRequest,
    callOptions?: CallOptions,
  ): AsyncIterable<StreamEventType> =>
    runStreamBridge(
      (req) => effectAi.loop(req as unknown as Parameters<typeof effectAi.loop>[0]),
      input,
      callOptions,
    )

  const collect: AIClient["collect"] = (async <T = unknown>(
    events: AsyncIterable<StreamEventType>,
    callOptions?: CallOptions,
  ): Promise<CollectedResult<T>> => {
    assertActive()
    const { controller, cleanup } = linkAbortSignals(activeControllers, callOptions?.signal)
    const collected: Array<InternalStreamEvent> = []
    try {
      for await (const ev of events) {
        if (controller.signal.aborted) {
          throw new AIError({
            details: { kind: "network", code: "ABORT_ERR" },
            message: "Collect aborted",
            isRetryable: false,
          })
        }
        collected.push(ev as unknown as InternalStreamEvent)
      }
      return collectStreamEvents<T>(collected) as unknown as CollectedResult<T>
    } catch (error: unknown) {
      throw toAIError(error)
    } finally {
      cleanup()
    }
  }) as AIClient["collect"]

  const object: AIClient["object"] = (async (
    input: RequestInput & { readonly schema: PublicSchemaInput<unknown> },
    callOptions?: CallOptions,
  ): Promise<unknown> => {
    try {
      const req = request(input)
      return await runEffect(
        effectAi.object(req as unknown as Parameters<typeof effectAi.object>[0]),
        callOptions,
      )
    } catch (error: unknown) {
      throw toAIError(error)
    }
  }) as AIClient["object"]

  const file: AIClient["file"] = async (path, fileOptions) => {
    assertActive()
    try {
      const fsPromises = await import("node:fs/promises")
      const buf = await fsPromises.readFile(path)
      const bytes = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength)
      const mediaType = fileOptions?.mediaType ?? sniffMediaType(bytes)
      return InternalMedia.bytes(bytes, mediaType) as unknown as MediaAsset
    } catch (error: unknown) {
      throw toAIError(error, `Failed to read media file: ${path}`)
    }
  }

  const bytes: AIClient["bytes"] = async (asset, callOptions) => {
    assertActive()
    const { controller, cleanup } = linkAbortSignals(activeControllers, callOptions?.signal)
    try {
      const internal = toInternalAsset(asset)
      // Check if AbortSignal already aborted before reading/fetching
      if (controller.signal.aborted) {
        throw new AIError({
          details: { kind: "network", code: "ABORT_ERR" },
          message: "Asset read aborted",
          isRetryable: false,
        })
      }
      if (internal.source.type === "url") {
        // Bypass call-scoped middleware on Media.url; executor-wide and explicit asset.middleware still run
        return await runEffect(internal.bytes(), {
          ...(callOptions?.signal !== undefined ? { signal: callOptions.signal } : {}),
        })
      }
      return await runEffect(internal.bytes(), callOptions)
    } catch (error: unknown) {
      throw toAIError(error)
    } finally {
      cleanup()
    }
  }

  const base64: AIClient["base64"] = async (asset, callOptions) => {
    try {
      const data = await bytes(asset, callOptions)
      return Buffer.from(data).toString("base64")
    } catch (error: unknown) {
      throw toAIError(error)
    }
  }

  const dataUrl: AIClient["dataUrl"] = async (asset, callOptions) => {
    try {
      const data = await bytes(asset, callOptions)
      const mime =
        asset.mediaType === "application/octet-stream"
          ? sniffMediaType(data, asset.mediaType)
          : asset.mediaType
      return `data:${mime};base64,${Buffer.from(data).toString("base64")}`
    } catch (error: unknown) {
      throw toAIError(error)
    }
  }

  const materialize: AIClient["materialize"] = async (asset, callOptions) => {
    try {
      const data = await bytes(asset, callOptions)
      const mime =
        asset.mediaType === "application/octet-stream"
          ? sniffMediaType(data, asset.mediaType)
          : asset.mediaType
      return InternalMedia.bytes(data, mime) as unknown as MediaAsset
    } catch (error: unknown) {
      throw toAIError(error)
    }
  }

  const write: AIClient["write"] = async (asset, path) => {
    assertActive()
    try {
      const data = await bytes(asset)
      const fsPromises = await import("node:fs/promises")
      await fsPromises.writeFile(path, data)
    } catch (error: unknown) {
      throw toAIError(error, `Failed to write media file: ${path}`)
    }
  }

  const chunks: AIClient["chunks"] = (asset, callOptions): AsyncIterable<Uint8Array> => ({
    async *[Symbol.asyncIterator](): AsyncIterator<Uint8Array> {
      try {
        const data = await bytes(asset, callOptions)
        const chunkSize = 65_536
        for (let offset = 0; offset < data.byteLength; offset += chunkSize) {
          yield data.subarray(offset, Math.min(offset + chunkSize, data.byteLength))
        }
      } catch (error: unknown) {
        throw toAIError(error)
      }
    },
  })

  const dispose: AIClient["dispose"] = async (): Promise<void> => {
    if (disposed) {
      return
    }
    disposed = true
    for (const controller of activeControllers) {
      controller.abort(makeDisposedError())
    }
    activeControllers.clear()
    try {
      if (activeFibers.size > 0) {
        const fibers = [...activeFibers]
        activeFibers.clear()
        await runtime.runPromise(Fiber.interruptAll(fibers))
      }
      await runtime.dispose()
    } catch (error: unknown) {
      throw toAIError(error)
    }
  }

  return {
    request,
    text,
    generate,
    stream,
    loop,
    collect,
    object,
    file,
    write,
    bytes,
    base64,
    dataUrl,
    chunks,
    materialize,
    dispose,
  }
}

export const AI = {
  make: makePromiseClient,
} as const

export const ai: AIClient = makePromiseClient()

export type Message = MessageType
export const Message: {
  readonly user: (content: string | ReadonlyArray<UserMediaInput>) => UserMessage
  readonly assistant: (
    content: string | ReadonlyArray<AssistantContentPart>,
    native?: Record<string, unknown>,
  ) => AssistantMessage
  readonly tool: (content: ReadonlyArray<ToolResultPartType>) => ToolMessage
  readonly text: (message: MessageType) => string
  readonly reasoning: (message: MessageType) => string
  readonly toolCalls: (message: MessageType) => ReadonlyArray<ToolCallPartType>
} = InternalMessage as unknown as {
  readonly user: (content: string | ReadonlyArray<UserMediaInput>) => UserMessage
  readonly assistant: (
    content: string | ReadonlyArray<AssistantContentPart>,
    native?: Record<string, unknown>,
  ) => AssistantMessage
  readonly tool: (content: ReadonlyArray<ToolResultPartType>) => ToolMessage
  readonly text: (message: MessageType) => string
  readonly reasoning: (message: MessageType) => string
  readonly toolCalls: (message: MessageType) => ReadonlyArray<ToolCallPartType>
}

export type ToolCallPart = ToolCallPartType
export const ToolCallPart: {
  readonly make: (input: Omit<ToolCallPartType, "type">) => ToolCallPartType
} = {
  make: (input) => InternalToolCallPart.make(input) as unknown as ToolCallPartType,
}

export type ToolResultPart = ToolResultPartType
export const ToolResultPart: {
  readonly make: (input: Omit<ToolResultPartType, "type">) => ToolResultPartType
} = {
  make: (input) => InternalToolResultPart.make(input) as unknown as ToolResultPartType,
}

export const Media: {
  readonly bytes: (data: Uint8Array | ArrayBuffer, mediaType?: string) => MediaAsset
  readonly base64: (data: string, mediaType?: string) => MediaAsset
  readonly url: (
    url: string,
    options?: { readonly mediaType?: string; readonly middleware?: FetchMiddleware; readonly origin?: string },
  ) => MediaAsset
  readonly ref: (provider: string, id: string, options?: { readonly mediaType?: string }) => MediaAsset
  readonly fromDataUrl: (dataUrl: string) => MediaAsset
  readonly image: (input: MediaAsset | Uint8Array | ArrayBuffer | string, mediaType?: string) => MediaAsset
} = {
  bytes: (data, mediaType) => InternalMedia.bytes(data, mediaType) as unknown as MediaAsset,
  base64: (data, mediaType) => InternalMedia.base64(data, mediaType) as unknown as MediaAsset,
  url: (url, opts) =>
    InternalMedia.url(
      url,
      opts?.middleware !== undefined
        ? { ...opts, middleware: tagFetchMiddleware(opts.middleware) }
        : opts,
    ) as unknown as MediaAsset,
  ref: (provider, id, opts) => InternalMedia.ref(provider, id, opts) as unknown as MediaAsset,
  fromDataUrl: (dataUrl) => InternalMedia.fromDataUrl(dataUrl) as unknown as MediaAsset,
  image: (input, mediaType) =>
    InternalMedia.image(input as Parameters<typeof InternalMedia.image>[0], mediaType) as unknown as MediaAsset,
}

export const Api: {
  readonly make: <
    K extends ModelKind,
    NativeOpts extends Record<string, unknown> = Record<string, unknown>,
  >(
    config: PromiseApiMakeConfig<K, NativeOpts>,
  ) => PromiseApiDefinition<K, NativeOpts>
} = InternalApi as unknown as {
  readonly make: <
    K extends ModelKind,
    NativeOpts extends Record<string, unknown> = Record<string, unknown>,
  >(
    config: PromiseApiMakeConfig<K, NativeOpts>,
  ) => PromiseApiDefinition<K, NativeOpts>
}

export const Provider: {
  readonly apiKey: (
    env: string | ReadonlyArray<string>,
    opts?: {
      readonly header?: string
      readonly prefix?: string
      readonly authToken?: boolean
    },
  ) => ProviderAuthConfig
  readonly make: <Apis extends PromiseProviderApisConfig>(
    config: PromiseProviderMakeConfig<Apis>,
  ) => PromiseProviderFactory<Apis>
} = InternalProvider as unknown as {
  readonly apiKey: (
    env: string | ReadonlyArray<string>,
    opts?: {
      readonly header?: string
      readonly prefix?: string
      readonly authToken?: boolean
    },
  ) => ProviderAuthConfig
  readonly make: <Apis extends PromiseProviderApisConfig>(
    config: PromiseProviderMakeConfig<Apis>,
  ) => PromiseProviderFactory<Apis>
}

export const ToolDefinition: {
  readonly make: (input: ToolDefinitionType) => ToolDefinitionType
} = {
  make: (input) => InternalToolDefinition.make(input) as unknown as ToolDefinitionType,
}

export function tool<
  Name extends string,
  InputSchema extends PublicSchemaInput<unknown>,
  OutputSchema extends PublicSchemaInput<unknown> | undefined = undefined,
>(config: {
  readonly name: Name
  readonly description?: string
  readonly input: InputSchema
  readonly output?: OutputSchema
  readonly cache?: { readonly type: "ephemeral"; readonly ttl?: string }
  readonly execute: (
    input: InferPublicSchema<InputSchema>,
    context: ToolExecuteContext,
  ) =>
    | (OutputSchema extends undefined ? unknown : InferPublicSchema<OutputSchema>)
    | Promise<OutputSchema extends undefined ? unknown : InferPublicSchema<OutputSchema>>
}): PromiseTool<
  Name,
  InferPublicSchema<InputSchema>,
  OutputSchema extends undefined ? unknown : InferPublicSchema<OutputSchema>
> {
  return makePromiseTool(config as unknown as Parameters<typeof makePromiseTool>[0]) as unknown as PromiseTool<
    Name,
    InferPublicSchema<InputSchema>,
    OutputSchema extends undefined ? unknown : InferPublicSchema<OutputSchema>
  >
}

export type StreamEvent = StreamEventType
export const StreamEvent: {
  readonly raw: (data: unknown) => StreamEventType
  readonly textStart: (input: { readonly id: string }) => StreamEventType
  readonly textDelta: (input: { readonly id: string; readonly text: string }) => StreamEventType
  readonly textEnd: (input: { readonly id: string }) => StreamEventType
  readonly reasoningStart: (input: { readonly id: string }) => StreamEventType
  readonly reasoningDelta: (input: { readonly id: string; readonly text: string }) => StreamEventType
  readonly reasoningEnd: (input: { readonly id: string }) => StreamEventType
  readonly media: (input: { readonly asset: MediaAsset }) => StreamEventType
  readonly toolCallStart: (input: { readonly id: string; readonly name: string }) => StreamEventType
  readonly toolCallDelta: (input: { readonly id: string; readonly delta: string }) => StreamEventType
  readonly toolCall: (input: {
    readonly id: string
    readonly name: string
    readonly input: unknown
    readonly providerExecuted?: boolean
  }) => StreamEventType
  readonly toolResult: (input: {
    readonly id: string
    readonly name: string
    readonly output: unknown
    readonly isError?: boolean
    readonly providerExecuted?: boolean
  }) => StreamEventType
  readonly stepStart: (input?: { readonly step?: number }) => StreamEventType
  readonly stepFinish: (input: {
    readonly reason?: FinishReason
    readonly finish?: FinishType
    readonly detail?: string
    readonly raw?: string
    readonly usage?: UsageType
    readonly message?: AssistantMessage
    readonly native?: Record<string, unknown>
  }) => StreamEventType
  readonly finish: (input: {
    readonly reason?: FinishReason
    readonly finish?: FinishType
    readonly detail?: string
    readonly raw?: string
    readonly usage?: UsageType
    readonly message?: AssistantMessage
    readonly object?: unknown
    readonly native?: Record<string, unknown>
  }) => StreamEventType
} = InternalStreamEvent as unknown as {
  readonly raw: (data: unknown) => StreamEventType
  readonly textStart: (input: { readonly id: string }) => StreamEventType
  readonly textDelta: (input: { readonly id: string; readonly text: string }) => StreamEventType
  readonly textEnd: (input: { readonly id: string }) => StreamEventType
  readonly reasoningStart: (input: { readonly id: string }) => StreamEventType
  readonly reasoningDelta: (input: { readonly id: string; readonly text: string }) => StreamEventType
  readonly reasoningEnd: (input: { readonly id: string }) => StreamEventType
  readonly media: (input: { readonly asset: MediaAsset }) => StreamEventType
  readonly toolCallStart: (input: { readonly id: string; readonly name: string }) => StreamEventType
  readonly toolCallDelta: (input: { readonly id: string; readonly delta: string }) => StreamEventType
  readonly toolCall: (input: {
    readonly id: string
    readonly name: string
    readonly input: unknown
    readonly providerExecuted?: boolean
  }) => StreamEventType
  readonly toolResult: (input: {
    readonly id: string
    readonly name: string
    readonly output: unknown
    readonly isError?: boolean
    readonly providerExecuted?: boolean
  }) => StreamEventType
  readonly stepStart: (input?: { readonly step?: number }) => StreamEventType
  readonly stepFinish: (input: {
    readonly reason?: FinishReason
    readonly finish?: FinishType
    readonly detail?: string
    readonly raw?: string
    readonly usage?: UsageType
    readonly message?: AssistantMessage
    readonly native?: Record<string, unknown>
  }) => StreamEventType
  readonly finish: (input: {
    readonly reason?: FinishReason
    readonly finish?: FinishType
    readonly detail?: string
    readonly raw?: string
    readonly usage?: UsageType
    readonly message?: AssistantMessage
    readonly object?: unknown
    readonly native?: Record<string, unknown>
  }) => StreamEventType
}

export type GenerationOptions = GenerationOptionsType
export const GenerationOptions = {
  // Pure placeholder namespace for structural parity without leaking Schema types
  kind: "GenerationOptions" as const,
} as const

void Chunk
void Scope
