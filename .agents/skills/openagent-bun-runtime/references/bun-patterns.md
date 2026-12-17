# OpenAgent Bun Runtime Patterns

Derived from `apps/sidecar/src/server.ts`, `apps/sidecar/src/http/respond.ts`, `apps/sidecar/src/http/sse.ts`, and `apps/sidecar/src/main.ts`.

## 1. Flat Authenticated Route Handler (`apps/sidecar/src/http/respond.ts` style)

```typescript
import { readJsonObject, sendError, sendJson } from "../../../apps/sidecar/src/http/respond.ts"

export const handleExamplePost = async (
  request: Request,
  corsHeaders: Record<string, string>,
): Promise<Response> => {
  const body = await readJsonObject(request)
  if (!body) {
    return sendError(400, "INVALID_JSON", "Request body must be a JSON object", corsHeaders)
  }

  const name = typeof body.name === "string" ? body.name.trim() : ""
  if (name.length === 0 || name.length > 128) {
    return sendError(400, "INVALID_REQUEST", "name must be 1..128 characters", corsHeaders)
  }

  try {
    return sendJson(200, { ok: true, name }, corsHeaders)
  } catch (error: unknown) {
    const message = error instanceof Error ? error.message : "Internal request error"
    return sendError(500, "INTERNAL_ERROR", message, corsHeaders)
  }
}
```

## 2. Cancellable SSE `ReadableStream<Uint8Array>`

```typescript
const textEncoder = new TextEncoder()

export const encodeSseFrame = (event: string, payload: unknown, id?: string): Uint8Array => {
  const idLine = id !== undefined ? `id: ${id}\n` : ""
  return textEncoder.encode(`${idLine}event: ${event}\ndata: ${JSON.stringify(payload)}\n\n`)
}

export const makeCancellableSseStream = (
  requestSignal: AbortSignal,
  producer: (signal: AbortSignal, emit: (chunk: Uint8Array) => void) => Promise<void>,
): ReadableStream<Uint8Array> => {
  const controllerAbort = new AbortController()
  const onAbort = (): void => {
    controllerAbort.abort(requestSignal.reason)
  }

  if (requestSignal.aborted) {
    controllerAbort.abort(requestSignal.reason)
  } else {
    requestSignal.addEventListener("abort", onAbort, { once: true })
  }

  const detach = (): void => {
    requestSignal.removeEventListener("abort", onAbort)
  }

  return new ReadableStream<Uint8Array>({
    async start(controller) {
      try {
        await producer(controllerAbort.signal, (chunk) => {
          if (!controllerAbort.signal.aborted) {
            controller.enqueue(chunk)
          }
        })
      } catch (error: unknown) {
        if (!controllerAbort.signal.aborted) {
          const message = error instanceof Error ? error.message : "Stream failure"
          try {
            controller.enqueue(encodeSseFrame("error", { code: "STREAM_ERROR", message }))
          } catch (enqueueError: unknown) {
            console.debug("SSE error enqueue skipped:", enqueueError)
          }
        }
      } finally {
        detach()
        try {
          controller.close()
        } catch (closeError: unknown) {
          console.debug("SSE controller already closed:", closeError)
        }
      }
    },
    cancel(reason?: unknown) {
      controllerAbort.abort(reason)
      detach()
    },
  })
}
```

## 3. Loopback `Bun.serve` & Graceful Shutdown

- Always bind `hostname: "127.0.0.1"` and `port: options.port ?? 0`.
- Call `nativeServer.timeout(request, 0)` only for streaming SSE or long-running provider connection mutations.
- Use `await server.stop(true)` during shutdown after draining/cancelling active runs and before closing SQLite databases (`store.close()`, `lifecycle.close()`).

## 4. `bun:test` Isolation Pattern

- Use `mkdtempSync` / `afterEach` cleanup for filesystem or SQLite tests, and `port: 0` for loopback HTTP tests so parallel tests never collide on fixed ports or temp directories.
