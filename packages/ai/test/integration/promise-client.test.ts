import { describe, expect, test } from "bun:test"
import { AI, AIError } from "../../src/index.ts"
import { echoProvider } from "../../src/testing/echo-api.ts"

describe("AI.make Promise client lifecycle & dispose()", () => {
  test("dispose() is idempotent, aborts in-flight calls, and rejects post-disposal calls with AIError", async () => {
    let fetchCalls = 0
    let observedAbort = false
    let markFetchStarted!: () => void
    const fetchStarted = new Promise<void>((resolve) => {
      markFetchStarted = resolve
    })

    const hangingFetch = ((input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
      fetchCalls += 1
      markFetchStarted()
      return new Promise<Response>((_resolve, reject) => {
        const sig = input instanceof Request ? input.signal : init?.signal
        if (sig) {
          if (sig.aborted) {
            observedAbort = true
            reject(new DOMException("Aborted", "AbortError"))
            return
          }
          sig.addEventListener(
            "abort",
            () => {
              observedAbort = true
              reject(new DOMException("Aborted", "AbortError"))
            },
            { once: true },
          )
        }
      })
    }) as typeof globalThis.fetch

    const client = AI.make({ fetch: hangingFetch })
    const model = echoProvider({ apiKey: false }).model("echo-1")

    const inFlight = client.generate({ model, prompt: "wait" }).then(
      () => undefined,
      (err: unknown) => err,
    )
    await fetchStarted

    await client.dispose()
    await client.dispose() // idempotent second call

    expect(observedAbort).toBe(true)

    const caughtInFlight = await inFlight
    expect(caughtInFlight).toBeInstanceOf(AIError)

    const callsBeforePostDispose = fetchCalls
    let caughtPostDispose: unknown
    try {
      await client.text({ model, prompt: "after-dispose" })
    } catch (err: unknown) {
      caughtPostDispose = err
    }
    expect(caughtPostDispose).toBeInstanceOf(AIError)
    expect(fetchCalls).toBe(callsBeforePostDispose)
  })

  test("AbortSignal cancels an active stream cleanly", async () => {
    const slowFetch = ((input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
      return new Promise<Response>((_resolve, reject) => {
        const sig = input instanceof Request ? input.signal : init?.signal
        sig?.addEventListener(
          "abort",
          () => {
            reject(new DOMException("Caller aborted", "AbortError"))
          },
          { once: true },
        )
      })
    }) as typeof globalThis.fetch

    const client = AI.make({ fetch: slowFetch })
    const model = echoProvider({ apiKey: false }).model("echo-1")
    const controller = new AbortController()

    const iter = client.stream({ model, prompt: "cancel me" }, { signal: controller.signal })
    setTimeout(() => controller.abort(), 10)

    let caught: unknown
    try {
      for await (const event of iter) {
        void event
      }
    } catch (err: unknown) {
      caught = err
    } finally {
      await client.dispose()
    }

    expect(caught).toBeInstanceOf(AIError)
    expect((caught as AIError).isRetryable).toBe(false)
  })
})
