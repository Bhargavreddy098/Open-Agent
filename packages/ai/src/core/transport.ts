import type { HttpClientRequest, HttpClientResponse } from "@effect/platform"
import * as HttpClientRequestMod from "@effect/platform/HttpClientRequest"
import * as HttpClientResponseMod from "@effect/platform/HttpClientResponse"
import { Context, Effect, FiberRef, Runtime } from "effect"
import { toAIError, type AIError } from "./errors.ts"

export type HttpMiddleware = (
  request: HttpClientRequest.HttpClientRequest,
  next: (
    request: HttpClientRequest.HttpClientRequest,
  ) => Effect.Effect<HttpClientResponse.HttpClientResponse, AIError>,
) => Effect.Effect<HttpClientResponse.HttpClientResponse, AIError>

export type FetchMiddleware = (
  request: Request,
  next: (request: Request) => Promise<Response>,
) => Promise<Response>

export interface RequestExecutorService {
  readonly execute: (
    request: HttpClientRequest.HttpClientRequest,
    options?: {
      readonly timeout?: number | false | { readonly total?: number; readonly headers?: number; readonly chunk?: number }
      readonly fetch?: typeof globalThis.fetch
      readonly signal?: AbortSignal
      readonly bypassScopedMiddleware?: boolean
      readonly explicitMiddleware?: HttpMiddleware
    },
  ) => Effect.Effect<HttpClientResponse.HttpClientResponse, AIError>
  readonly activeScopedMiddleware: () => Effect.Effect<HttpMiddleware | undefined>
}

export class RequestExecutorTag extends Context.Tag("@openagent/ai/RequestExecutor")<
  RequestExecutorTag,
  RequestExecutorService
>() {}

export const activeProviderOriginRef = FiberRef.unsafeMake<string | undefined>(undefined)
export const scopedMiddlewareRef = FiberRef.unsafeMake<ReadonlyArray<HttpMiddleware>>([])

export const fetchMiddlewareToHttpMiddleware = (mw: FetchMiddleware): HttpMiddleware => {
  return (request, next) => {
    const headers = new Headers()
    for (const [key, value] of Object.entries(request.headers)) {
      headers.set(key, value)
    }

    const reqInit: RequestInit = { method: request.method, headers }
    if (request.body._tag === "Uint8Array") {
      const copy = new Uint8Array(request.body.body.byteLength)
      copy.set(request.body.body)
      reqInit.body = copy
    } else if (request.body._tag === "Raw" && typeof request.body.body === "string") {
      reqInit.body = request.body.body
    }

    const webRequest = new Request(request.url, reqInit)
    return Effect.flatMap(Effect.runtime<never>(), (runtime) =>
      Effect.tryPromise({
        try: async (signal) => {
          const syncedRequest = new Request(webRequest, { signal })
          const response = await mw(syncedRequest, async (modifiedReq) => {
            let updated = HttpClientRequestMod.make(
              modifiedReq.method as HttpClientRequest.HttpClientRequest["method"],
            )(modifiedReq.url)

            const headerEntries: Record<string, string> = {}
            modifiedReq.headers.forEach((v, k) => {
              headerEntries[k] = v
            })
            updated = HttpClientRequestMod.setHeaders(updated, headerEntries)

            if (modifiedReq.body !== null) {
              const bytes = new Uint8Array(await modifiedReq.arrayBuffer())
              updated = HttpClientRequestMod.bodyUint8Array(updated, bytes)
            } else if (request.body._tag !== "Empty") {
              updated = { ...updated, body: request.body }
            }

            const effRes = await Runtime.runPromise(runtime)(next(updated))
            const resBytes = await Runtime.runPromise(runtime)(
              effRes.arrayBuffer.pipe(
                Effect.map((ab) => new Uint8Array(ab)),
                Effect.mapError((e) => toAIError(e)),
              ),
            )
            const resHeaders = new Headers()
            for (const [k, v] of Object.entries(effRes.headers)) {
              resHeaders.set(k, v)
            }
            return new Response(resBytes, { status: effRes.status, headers: resHeaders })
          })
          return HttpClientResponseMod.fromWeb(request, response)
        },
        catch: (error) => toAIError(error),
      }),
    )
  }
}
