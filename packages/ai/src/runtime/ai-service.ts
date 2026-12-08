import * as HttpClientRequest from "@effect/platform/HttpClientRequest"
import { Context, Effect, Layer, Runtime, Stream } from "effect"
import { AIError, UnsupportedOperation, toAIError } from "../core/errors.ts"
import { MediaAsset } from "../core/media.ts"
import { Message, type AssistantContentPart, type AssistantMessage } from "../core/message.ts"
import {
  buildLLMRequest,
  compileRequestInternal,
  type LLMRequest,
  type ModelRecord,
  type RequestInput,
} from "../core/request.ts"
import type { HttpTimeout } from "../core/options.ts"
import { RequestExecutorTag, type RequestExecutorService } from "../core/transport.ts"
import { getApiStreamHandler, type EffectApiStreamFn, type PromiseApiStreamFn } from "../registry/api.ts"
import { RequestExecutor, withProviderOrigin } from "./executor.ts"

import type { Finish, GenerationResponse, StreamEvent, Usage } from "../core/stream-event.ts"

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
    reqObj.headers.forEach((v, k) => {
      headers[k] = v
    })
    effReq = HttpClientRequest.setHeaders(effReq, headers)

    if (reqObj.body !== null) {
      const bytes = new Uint8Array(await reqObj.arrayBuffer())
      effReq = HttpClientRequest.bodyUint8Array(effReq, bytes)
    }

    const eff = executor
      .execute(effReq, {
        ...(requestOptions.timeout !== undefined ? { timeout: requestOptions.timeout } : {}),
        ...(requestOptions.fetch !== undefined ? { fetch: requestOptions.fetch } : {}),
        signal: reqObj.signal,
      })
      .pipe(
        Effect.flatMap((res) =>
          res.arrayBuffer.pipe(
            Effect.map((ab) => {
              const resHeaders = new Headers()
              for (const [k, v] of Object.entries(res.headers)) {
                resHeaders.set(k, v)
              }
              return new Response(new Uint8Array(ab), { status: res.status, headers: resHeaders })
            }),
            Effect.mapError((err) => toAIError(err)),
          ),
        ),
      )

    return Runtime.runPromise(runtime)(eff, { signal })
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

const makeAIService = (executor: RequestExecutorService): AIService => {
  const stream: AIService["stream"] = (input) => {
    return Stream.unwrapScoped(
      Effect.gen(function* () {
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

        return withProviderOrigin(origin, filteredStream)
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

export const ai = {
  request: buildLLMRequest,
  generate: <M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
  ): Effect.Effect<GenerationResponse, AIError, AIServiceTag> =>
    Effect.flatMap(AIServiceTag, (service) => service.generate(input)),
  stream: <M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
  ): Stream.Stream<StreamEvent, AIError, AIServiceTag> =>
    Stream.unwrap(Effect.map(AIServiceTag, (service) => service.stream(input))),
  image: makeDelegatingMediaGroup("image"),
  video: makeDelegatingMediaGroup("video"),
  speech: makeDelegatingMediaGroup("speech"),
  transcription: makeDelegatingMediaGroup("transcription"),
  decision: makeDelegatingMediaGroup("decision"),
  embedding: makeDelegatingMediaGroup("embedding"),
} as const

export type { PromiseApiStreamFn }
