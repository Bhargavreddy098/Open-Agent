import type { HttpClientRequest, HttpClientResponse } from "@effect/platform"
import * as HttpClientRequestMod from "@effect/platform/HttpClientRequest"
import * as HttpClientResponseMod from "@effect/platform/HttpClientResponse"
import { Effect, FiberRef, Layer, Stream } from "effect"
import { AIError, normalizeHttpError, toAIError } from "../core/errors.ts"
import {
  activeProviderOriginRef,
  RequestExecutorTag,
  scopedMiddlewareRef,
  type HttpMiddleware,
  type RequestExecutorService,
} from "../core/transport.ts"

const resolveTimeoutMs = (
  timeout: number | false | { readonly total?: number; readonly headers?: number; readonly chunk?: number } | undefined,
): number | undefined => {
  if (timeout === undefined || timeout === false) {
    return undefined
  }
  if (typeof timeout === "number") {
    return timeout
  }
  return timeout.total ?? timeout.headers ?? timeout.chunk
}

const toWebRequest = (req: HttpClientRequest.HttpClientRequest, signal: AbortSignal): Request => {
  const url = new URL(req.url)
  for (const [key, value] of req.urlParams) {
    url.searchParams.append(key, value)
  }

  const headers = new Headers()
  for (const [key, value] of Object.entries(req.headers)) {
    headers.set(key, value)
  }

  const init: RequestInit = {
    method: req.method,
    headers,
    signal,
  }

  if (req.body._tag === "Uint8Array") {
    const copy = new Uint8Array(req.body.body.byteLength)
    copy.set(req.body.body)
    init.body = copy
  } else if (req.body._tag === "Raw") {
    if (typeof req.body.body === "string" || req.body.body instanceof Uint8Array) {
      init.body = req.body.body
    }
  }

  return new Request(url.toString(), init)
}

type TerminalExecute = (
  request: HttpClientRequest.HttpClientRequest,
) => Effect.Effect<HttpClientResponse.HttpClientResponse, AIError>

const composeMiddlewares = (
  middlewares: ReadonlyArray<HttpMiddleware>,
  terminal: TerminalExecute,
): TerminalExecute => {
  return middlewares.reduceRight<TerminalExecute>(
    (next, mw) => (req) => mw(req, next),
    terminal,
  )
}

const makeExecutorService = (
  defaultFetch: typeof globalThis.fetch,
  executorMiddlewares: ReadonlyArray<HttpMiddleware> = [],
): RequestExecutorService => {
  const execute: RequestExecutorService["execute"] = (request, options) => {
    return Effect.gen(function* () {
      const scoped = options?.bypassScopedMiddleware ? [] : yield* FiberRef.get(scopedMiddlewareRef)
      const explicit = options?.explicitMiddleware ? [options.explicitMiddleware] : []

      // Executor-wide middleware wraps call-scoped or explicit asset middleware
      const chain = [...executorMiddlewares, ...scoped, ...explicit]

      const terminal = (
        finalReq: HttpClientRequest.HttpClientRequest,
      ): Effect.Effect<HttpClientResponse.HttpClientResponse, AIError> => {
        const timeoutMs = resolveTimeoutMs(options?.timeout)
        const fetcher = options?.fetch ?? defaultFetch

        return Effect.async<HttpClientResponse.HttpClientResponse, AIError>((resume) => {
          const controller = new AbortController()
          let timedOut = false
          let timer: ReturnType<typeof setTimeout> | undefined

          const onCallerAbort = (): void => {
            controller.abort()
          }
          if (options?.signal) {
            if (options.signal.aborted) {
              controller.abort()
            } else {
              options.signal.addEventListener("abort", onCallerAbort, { once: true })
            }
          }

          if (timeoutMs !== undefined) {
            timer = setTimeout(() => {
              timedOut = true
              controller.abort()
            }, timeoutMs)
          }

          const run = async (): Promise<void> => {
            try {
              const webReq = toWebRequest(finalReq, controller.signal)
              const webRes = await fetcher(webReq)
              const effectRes = HttpClientResponseMod.fromWeb(finalReq, webRes)
              resume(Effect.succeed(effectRes))
            } catch (error: unknown) {
              if (timedOut) {
                resume(
                  Effect.fail(
                    new AIError({
                      details: { kind: "timeout", ...(timeoutMs !== undefined ? { timeoutMs } : {}) },
                      message: `Request timed out after ${timeoutMs}ms`,
                      cause: error,
                    }),
                  ),
                )
                return
              }
              resume(Effect.fail(toAIError(error, "HTTP request failed")))
            } finally {
              if (timer !== undefined) {
                clearTimeout(timer)
              }
              if (options?.signal) {
                options.signal.removeEventListener("abort", onCallerAbort)
              }
            }
          }

          void run()

          return Effect.sync(() => {
            if (timer !== undefined) {
              clearTimeout(timer)
            }
            if (options?.signal) {
              options.signal.removeEventListener("abort", onCallerAbort)
            }
            controller.abort()
          })
        })
      }

      return yield* composeMiddlewares(chain, terminal)(request)
    })
  }

  return {
    execute,
    activeScopedMiddleware: () =>
      Effect.map(FiberRef.get(scopedMiddlewareRef), (mws) =>
        mws.length === 0
          ? undefined
          : (req, next) => composeMiddlewares(mws, next)(req),
      ),
  }
}

export const makeRequestExecutorLayer = (
  fetchImpl: typeof globalThis.fetch = globalThis.fetch,
): Layer.Layer<RequestExecutorTag> =>
  Layer.succeed(RequestExecutorTag, makeExecutorService(fetchImpl))

export const withMiddleware = (mw: HttpMiddleware) =>
  <A, E, R>(effect: Effect.Effect<A, E, R>): Effect.Effect<A, E, R> =>
    Effect.locallyWith(effect, scopedMiddlewareRef, (prev) => [...prev, mw])

export const withStreamMiddleware = (mw: HttpMiddleware) =>
  <A, E, R>(stream: Stream.Stream<A, E, R>): Stream.Stream<A, E, R> =>
    Stream.unwrapScoped(
      Effect.as(
        Effect.locallyScopedWith(scopedMiddlewareRef, (prev) => [...prev, mw]),
        stream,
      ),
    )

export const withProviderOrigin = <A, E, R>(
  origin: string | undefined,
  stream: Stream.Stream<A, E, R>,
): Stream.Stream<A, E, R> => {
  if (origin === undefined) {
    return stream
  }
  return Stream.unwrapScoped(
    Effect.as(Effect.locallyScoped(activeProviderOriginRef, origin), stream),
  )
}

export const RequestExecutor = {
  Service: RequestExecutorTag,
  fetchLayer: makeRequestExecutorLayer(globalThis.fetch),
  makeLayer: makeRequestExecutorLayer,
  middleware: (
    mw: HttpMiddleware,
    baseLayer: Layer.Layer<RequestExecutorTag> = makeRequestExecutorLayer(globalThis.fetch),
  ): Layer.Layer<RequestExecutorTag> =>
    Layer.effect(
      RequestExecutorTag,
      Effect.gen(function* () {
        const inner = yield* RequestExecutorTag
        return {
          execute: (req, options) => mw(req, (nextReq) => inner.execute(nextReq, options)),
          activeScopedMiddleware: inner.activeScopedMiddleware,
        } satisfies RequestExecutorService
      }),
    ).pipe(Layer.provide(baseLayer)),
  withMiddleware,
  withStreamMiddleware,
  normalizeHttpError,
  buildRequest: HttpClientRequestMod,
} as const
