import * as HttpClientRequestMod from "effect/http/HttpClientRequest"
import * as HttpClientResponseMod from "effect/http/HttpClientResponse"
import { Context, Effect } from "effect"
import { toAIError, type AIError } from "./errors.ts"

type HttpClientRequest = HttpClientRequestMod.HttpClientRequest
type HttpClientResponse = HttpClientResponseMod.HttpClientResponse

export type HttpMiddleware = (
  request: HttpClientRequestMod.HttpClientRequest,
  next: (
    request: HttpClientRequestMod.HttpClientRequest,
  ) => Effect.Effect<HttpClientResponseMod.HttpClientResponse, AIError>,
) => Effect.Effect<HttpClientResponseMod.HttpClientResponse, AIError>

export type FetchMiddleware = (
  request: Request,
  next: (request: Request) => Promise<Response>,
) => Promise<Response>

export interface RequestExecutorService {
  readonly execute: (
    request: HttpClientRequestMod.HttpClientRequest,
    options?: {
      readonly timeout?: number | false | { readonly total?: number; readonly headers?: number; readonly chunk?: number }
      readonly fetch?: typeof globalThis.fetch
      readonly signal?: AbortSignal
      readonly bypassScopedMiddleware?: boolean
      readonly explicitMiddleware?: HttpMiddleware
    },
  ) => Effect.Effect<HttpClientResponseMod.HttpClientResponse, AIError>
  readonly activeScopedMiddleware: () => Effect.Effect<HttpMiddleware | undefined>
}

export class RequestExecutorTag extends Context.Service<RequestExecutorTag, RequestExecutorService>()(
  "@openagent/ai/RequestExecutor",
) {}

export const activeProviderOriginRef = Context.Reference<string | undefined>(
  "@openagent/ai/ActiveProviderOrigin",
  { defaultValue: () => undefined },
)
export const scopedMiddlewareRef = Context.Reference<ReadonlyArray<HttpMiddleware>>(
  "@openagent/ai/ScopedMiddleware",
  { defaultValue: () => [] },
)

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
    return Effect.flatMap(Effect.context<never>(), (callerContext) =>
      Effect.tryPromise({
        try: async (signal) => {
          const syncedRequest = new Request(webRequest, { signal })
          const response = await mw(syncedRequest, async (modifiedReq) => {
            let updated = HttpClientRequestMod.make(
              modifiedReq.method as import("effect/http/HttpMethod").HttpMethod,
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

            const effRes = await Effect.runPromise(
              next(updated).pipe(Effect.provideContext(callerContext)),
            )
            const resBytes = await Effect.runPromise(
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
