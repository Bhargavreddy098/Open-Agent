import * as HttpClientRequest from "effect/http/HttpClientRequest"
import { Context, Effect, Exit, Fiber, Queue, Stream } from "effect"
import { AIError, toAIError } from "../core/errors.ts"
import type { HttpTimeout } from "../core/options.ts"
import type { StreamEvent } from "../core/stream-event.ts"
import type { RequestExecutorService } from "../core/transport.ts"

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

export const makeExecutorFetch = (
  executor: RequestExecutorService,
  requestOptions: {
    readonly timeout?: HttpTimeout
    readonly fetch?: typeof globalThis.fetch
  },
  signal: AbortSignal,
  callerContext?: Context.Context<never>,
): typeof globalThis.fetch => {
  const bridged = async (
    input: Parameters<typeof globalThis.fetch>[0],
    init?: RequestInit,
  ): Promise<Response> => {
    const reqObj =
      input instanceof Request
        ? input
        : new Request(input instanceof URL ? input.toString() : input, init)
    let effReq = HttpClientRequest.make(
      reqObj.method as import("effect/http/HttpMethod").HttpMethod,
    )(reqObj.url)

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
    const execEffect = executor.execute(effReq, {
      ...(requestOptions.timeout !== undefined ? { timeout: requestOptions.timeout } : {}),
      ...(requestOptions.fetch !== undefined ? { fetch: requestOptions.fetch } : {}),
      signal: combinedSignal,
    })
    const res = await Effect.runPromise(
      callerContext !== undefined ? execEffect.pipe(Effect.provideContext(callerContext)) : execEffect,
      { signal: combinedSignal },
    )

    const resHeaders = new Headers()
    for (const [k, v] of Object.entries(res.headers)) {
      resHeaders.set(k, v)
    }

    const { totalMs, chunkMs } = resolveStreamDeadlines(requestOptions.timeout)
    const remainingTotalMs = totalMs !== undefined ? Math.max(0, totalMs - (Date.now() - startedAt)) : undefined

    let fiber: Fiber.Fiber<void, AIError> | undefined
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
            // Stream controller may already be closed by a concurrent cancel
            void ctrlErr
          }
          if (fiber) {
            void Effect.runPromise(Fiber.interrupt(fiber))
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

        fiber = Effect.runFork(pump)
        fiber.addObserver((exit: Exit.Exit<void, AIError>) => {
          if (closed) {
            return
          }
          closed = true
          clearAllTimers()
          if (Exit.isSuccess(exit)) {
            try {
              streamController.close()
            } catch (closeErr: unknown) {
              // Stream controller may already be closed by a concurrent cancel
              void closeErr
            }
          } else {
            try {
              streamController.error(toAIError(exit.cause))
            } catch (errErr: unknown) {
              // Stream controller may already be closed by a concurrent cancel
              void errErr
            }
          }
        })
      },
      cancel(): void {
        closed = true
        clearAllTimers()
        if (fiber) {
          void Effect.runPromise(Fiber.interrupt(fiber))
        }
      },
    })

    return new Response(bodyStream, { status: res.status, headers: resHeaders })
  }
  return bridged as typeof globalThis.fetch
}

export const isEffectStream = (value: unknown): value is Stream.Stream<StreamEvent, AIError> =>
  typeof value === "object" && value !== null && Stream.TypeId in value

export const asyncIterableToStream = (
  iterable: AsyncIterable<StreamEvent>,
  controller: AbortController,
): Stream.Stream<StreamEvent, AIError> =>
  Stream.callback<StreamEvent, AIError>((queue) =>
    Effect.gen(function* () {
      const iterator = iterable[Symbol.asyncIterator]()

      yield* Effect.addFinalizer(() =>
        Effect.sync(() => {
          controller.abort()
          void closeIteratorQuietly(iterator)
        }),
      )

      while (true) {
        const step = yield* Effect.tryPromise({
          try: () => iterator.next(),
          catch: (error) => toAIError(error),
        })
        if (step.done) {
          yield* Queue.end(queue)
          return
        }
        yield* Queue.offer(queue, step.value)
      }
    }),
  )

const closeIteratorQuietly = async (iterator: AsyncIterator<StreamEvent>): Promise<void> => {
  if (typeof iterator.return !== "function") {
    return
  }
  try {
    await iterator.return()
  } catch (closeErr: unknown) {
    // Returning an already-closed iterator on abort is a no-op
    void closeErr
  }
}
