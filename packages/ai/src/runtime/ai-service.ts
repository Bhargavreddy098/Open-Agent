import { Context, Effect, Layer, Stream } from "effect"
import { AIError, UnsupportedOperation, toAIError } from "../core/errors.ts"
import { buildLLMRequest, compileRequestInternal, type LLMRequest, type ModelRecord, type RequestInput } from "../core/request.ts"
import type { GenerationResponse, StreamEvent } from "../core/stream-event.ts"
import { resolveStructuredOutputToolName } from "../core/tool.ts"
import { RequestExecutorTag, activeProviderOriginRef, type RequestExecutorService } from "../core/transport.ts"
import { getApiStreamHandler, type EffectApiStreamFn } from "../registry/api.ts"
import { RequestExecutor, withProviderOrigin } from "./executor.ts"
import { collectEventsToGenerationResponse } from "./stream-results.ts"
import { asyncIterableToStream, isEffectStream, makeExecutorFetch } from "./stream-transport.ts"
import { applySingleTurnSchemaToStream, structuredOutputHandledRequests } from "./structured-output.ts"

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

export class AIServiceTag extends Context.Service<AIServiceTag, AIService>()("@openagent/ai/AI") {}

const makeAIService = (executor: RequestExecutorService): AIService => {
  const stream: AIService["stream"] = (input) => {
    return Stream.unwrap(
      Effect.gen(function* () {
        const schemaHandledByCaller = typeof input === "object" && input !== null && structuredOutputHandledRequests.has(input)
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
          // Relative or malformed URLs have no origin to scope call middleware against
          void error
          origin = undefined
        }

        const controller = new AbortController()

        const baseContext = yield* Effect.context<never>()
        const callerContext =
          origin !== undefined
            ? Context.add(baseContext, activeProviderOriginRef, origin)
            : baseContext

        const executorFetch = makeExecutorFetch(
          executor,
          {
            ...(compiled.timeout !== undefined ? { timeout: compiled.timeout } : {}),
            ...(request.http?.fetch !== undefined ? { fetch: request.http.fetch } : {}),
          },
          controller.signal,
          callerContext,
        )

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
          !schemaHandledByCaller && request.schema !== undefined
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

export const AILayer: Layer.Layer<AIServiceTag, never, RequestExecutorTag> = Layer.effect(AIServiceTag)(
  Effect.map(Effect.service(RequestExecutorTag), makeAIService),
)

export const AI = {
  Service: AIServiceTag,
  layer: AILayer,
  fetchLayer: AILayer.pipe(Layer.provideMerge(RequestExecutor.fetchLayer)),
  layerWith: (executorLayer: Layer.Layer<RequestExecutorTag>): Layer.Layer<AIServiceTag | RequestExecutorTag> =>
    AILayer.pipe(Layer.provideMerge(executorLayer)),
} as const
