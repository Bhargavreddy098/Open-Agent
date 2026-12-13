import { describe, expect, test } from "bun:test"
import { Cause, Chunk, Deferred, Effect, Exit, Fiber, Scope, Stream } from "effect"
import { ai, AIError, Message, Provider, Api, StreamEvent } from "../../src/effect.ts"
import { TestAI, TestLLM, compileRequest, echoProvider } from "../../src/testing.ts"

describe("@openagent/ai/testing deterministic harness", () => {
  const model = echoProvider({ apiKey: "secret-key-val" }).model("echo-test")

  test("TestLLM push FIFO, always/serve fallback replacement, lazy execution, and exhausted-queue defect", async () => {
    const out = await Effect.runPromise(
      Effect.gen(function* () {
        const testClient = yield* TestLLM.Test

        // Constructing stream/generate does not record or consume queue
        const unrunEffect = ai.generate({ model, prompt: "not-yet" })
        expect((yield* testClient.requests()).length).toBe(0)

        yield* testClient.push(TestLLM.text("first", "t1"), TestLLM.textWithUsage("second", "t2", 42))
        yield* testClient.always(TestLLM.text("fallback-always", "t3"))
        yield* testClient.serve((req) => TestLLM.text(`served:${Message.text(req.messages[0]!)}`, "t4"))

        // Queued items take precedence over serve/always
        const r1 = yield* unrunEffect
        const r2 = yield* ai.generate({ model, prompt: "two" })
        const r3 = yield* ai.generate({ model, prompt: "three" })

        const recorded = yield* testClient.requests()
        return { r1, r2, r3, recorded }
      }).pipe(Effect.provide(TestLLM.testLayer({
        transformRequest: (req) => ({ ...req, affinity: "masked-in-snapshot" }),
      }))),
    )

    expect(Message.text(out.r1.message)).toBe("first")
    expect(Message.text(out.r2.message)).toBe("second")
    expect(out.r2.usage?.inputTokens).toBe(42)
    // serve receives canonical untransformed request (affinity untouched by transformRequest)
    expect(Message.text(out.r3.message)).toBe("served:three")
    expect(out.recorded.length).toBe(3)
    expect(out.recorded[2]?.affinity).toBe("masked-in-snapshot")

    // Exhausted queue with no fallback defects immediately
    const exit = await Effect.runPromiseExit(
      ai.generate({ model, prompt: "empty" }).pipe(Effect.provide(TestLLM.testLayer())),
    )
    expect(Exit.isFailure(exit)).toBe(true)
    if (Exit.isFailure(exit)) {
      expect(Cause.hasDies(exit.cause)).toBe(true)
    }
  })

  test("TestLLM wait, scoped gate auto-release, response helpers, failAfter, hangAfter, and media rejection", async () => {
    const out = await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const testClient = yield* TestLLM.Test

          // Wait resolves on arrival
          yield* testClient.push(TestLLM.text("gated", "t1"))
          const waiterFiber = yield* Effect.forkChild(testClient.wait(1), { startImmediately: true })

          const gate = yield* testClient.gate()
          const callFiber = yield* Effect.forkChild(ai.generate({ model, prompt: "wait-for-gate" }), {
            startImmediately: true,
          })

          yield* Fiber.await(waiterFiber)
          expect(yield* gate.started).toBe(1)
          yield* gate.release

          const gatedResult = yield* Fiber.join(callFiber)

          // failAfter preserves preceding events and fails with exact AIError
          const expectedErr = new AIError({ details: { kind: "rate-limit", retryAfterMs: 500 }, message: "Slow down" })
          yield* testClient.push(TestLLM.failAfter(expectedErr, StreamEvent.textDelta({ id: "t1", text: "partial" })))

          const seenEvents: Array<string> = []
          const streamFailure = yield* ai
            .stream({ model, prompt: "fail-mid" })
            .pipe(
              Stream.tap((e) =>
                Effect.sync(() => {
                  seenEvents.push(e.type)
                }),
              ),
              Stream.runDrain,
              Effect.flip,
            )

          // hangAfter emits initial events then stays open until interrupted
          yield* testClient.push(TestLLM.hangAfter(StreamEvent.textDelta({ id: "t1", text: "before-hang" })))
          const gotFirst = yield* Deferred.make<void>()
          const hangFiber = yield* Effect.forkChild(
            ai.stream({ model, prompt: "hang" }).pipe(
              Stream.tap(() => Deferred.succeed(gotFirst, undefined)),
              Stream.runDrain,
            ),
          )
          yield* Deferred.await(gotFirst)
          yield* Fiber.interrupt(hangFiber)

          // Media calls fail on TestLLM
          const mediaExit = yield* Effect.exit(
            ai.image.generate({ model: {} as never, prompt: "img" }),
          )

          return { gatedResult, seenEvents, streamFailure, mediaExit }
        }).pipe(Effect.provide(TestLLM.testLayer())),
      ),
    )

    expect(Message.text(out.gatedResult.message)).toBe("gated")
    expect(out.seenEvents).toEqual(["text-delta"])
    expect(out.streamFailure.details.kind).toBe("rate-limit")
    expect(Exit.isFailure(out.mediaExit)).toBe(true)

    // Tool call / stop / complete helpers
    const tcEvents = TestLLM.toolCalls(TestLLM.toolCall("tc-1", "read_file", { path: "a.txt" }))
    expect(tcEvents.map((e) => e.type)).toEqual(["tool-call", "finish"])
    const customComplete = TestLLM.complete(
      { reason: "length", usage: { inputTokens: 1, outputTokens: 2, totalTokens: 3 } },
      ...TestLLM.stop(StreamEvent.textDelta({ id: "x", text: "hi" })),
    )
    expect(customComplete[customComplete.length - 1]?.type).toBe("finish")
    void Scope
    void Chunk
  })

  test("TestAI stubs partial operations and defects on unimplemented operations", async () => {
    const customService = TestAI.make({
      stream: () => Stream.fromIterable(TestLLM.text("Hello from TestAI", "text-1")),
    })
    expect(typeof customService.generate).toBe("function")

    const layer = TestAI.layer({
      stream: () => Stream.fromIterable(TestLLM.text("Hello from TestAI", "text-1")),
    })

    const res = await Effect.runPromise(
      ai.generate({ model, prompt: "hi" }).pipe(Effect.provide(layer)),
    )
    expect(Message.text(res.message)).toBe("Hello from TestAI")

    const unimplExit = await Effect.runPromiseExit(
      ai.video.generate({ model: {}, prompt: "clip" }).pipe(Effect.provide(layer)),
    )
    expect(Exit.isFailure(unimplExit)).toBe(true)
    if (Exit.isFailure(unimplExit)) {
      expect(Cause.pretty(unimplExit.cause)).toContain("AI.video.generate is not implemented in this test")
    }
  })

  test("compileRequest compiles payload without network I/O and redacts Secret headers", () => {
    const customApi = Api.make({
      name: "echo",
      kind: "language",
      baseURL: "https://compile.example.local/v1",
      async *stream() {
        yield StreamEvent.finish({ reason: "stop" })
      },
    })
    const m = Provider.make({
      id: "c",
      auth: Provider.apiKey("UNUSED", { header: "authorization", prefix: "Bearer " }),
      apis: { language: customApi },
    })({ apiKey: "live-secret-123" }).model("m1")

    const compiled = compileRequest(ai.request({ model: m, prompt: "hello", temperature: 0.3 }))
    expect(compiled.headers.authorization).toBe("Bearer <redacted>")
    expect(compiled.body.temperature).toBe(0.3)
    expect(compiled.options.cache).toBe("auto")
  })
})
