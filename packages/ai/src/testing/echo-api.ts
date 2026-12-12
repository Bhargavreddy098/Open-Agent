import { normalizeHttpError, toAIError } from "../core/errors.ts"
import { compileRequestInternal } from "../core/request.ts"
import { StreamEvent, type Usage } from "../core/stream-event.ts"
import { Api, type ApiDefinition } from "../registry/api.ts"
import { Provider } from "../registry/provider.ts"

export interface EchoNativeOptions extends Record<string, unknown> {
  readonly prefix?: string
  readonly simulateStreamRaw?: boolean
}

export const createEchoApi = (options?: {
  readonly baseURL?: string
}): ApiDefinition<"language", EchoNativeOptions> =>
  Api.make<"language", EchoNativeOptions>({
    name: "echo",
    kind: "language",
    baseURL: options?.baseURL ?? "https://echo.openagent.local/v1",
    async *stream(request, _model, { fetch, signal }) {
      const compiled = compileRequestInternal(request, { redactSecrets: false })
      const url = new URL(`${compiled.url.replace(/\/+$/, "")}/echo`)
      for (const [k, v] of Object.entries(compiled.query)) {
        url.searchParams.set(k, String(v))
      }

      try {
        const response = await fetch(url.toString(), {
          method: "POST",
          headers: {
            "content-type": "application/json",
            ...compiled.headers,
          },
          body: JSON.stringify(compiled.body),
          signal,
        })

        if (!response.ok) {
          let errBody: unknown
          let message: string | undefined
          let code: string | undefined
          try {
            errBody = await response.json()
            if (typeof errBody === "object" && errBody !== null) {
              const obj = errBody as Record<string, unknown>
              if (typeof obj.message === "string") message = obj.message
              if (typeof obj.code === "string") code = obj.code
            }
          } catch (parseErr: unknown) {
            // Fall back to plain text when the error response is not JSON
            void parseErr
            try {
              errBody = await response.text()
            } catch (textErr: unknown) {
              // Unreadable error body falls back to HTTP status normalization
              void textErr
              errBody = undefined
            }
          }
          throw normalizeHttpError({
            status: response.status,
            ...(message !== undefined ? { message } : {}),
            ...(code !== undefined ? { code } : {}),
            retryAfterHeader: response.headers.get("retry-after"),
            body: errBody,
          })
        }

        const payload = (await response.json()) as {
          readonly text?: string
          readonly usage?: Usage
          readonly rawFrame?: unknown
        }

        if (payload.rawFrame !== undefined) {
          yield StreamEvent.raw(payload.rawFrame)
        }

        const textId = "text-0"
        yield StreamEvent.textStart({ id: textId })
        if (payload.text !== undefined && payload.text.length > 0) {
          yield StreamEvent.textDelta({ id: textId, text: payload.text })
        }
        yield StreamEvent.textEnd({ id: textId })
        yield StreamEvent.finish({
          reason: "stop",
          ...(payload.usage !== undefined ? { usage: payload.usage } : {}),
        })
      } catch (error: unknown) {
        throw toAIError(error, "Echo API execution failed")
      }
    },
  })

export const echoApi = createEchoApi()

export const echoProvider = Provider.make({
  id: "echo",
  baseURL: "https://echo.openagent.local/v1",
  auth: Provider.apiKey("ECHO_API_KEY"),
  apis: {
    language: echoApi,
  },
})
