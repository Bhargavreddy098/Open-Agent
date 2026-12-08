import { Context, Deferred, Effect, Layer, Scope, Stream } from "effect"
import { AIError, UnsupportedOperation, toAIError } from "../core/errors.ts"
import { buildLLMRequest, type LLMRequest } from "../core/request.ts"
import { StreamEvent, type Finish, type FinishReason, type Usage } from "../core/stream-event.ts"
import { AIServiceTag, collectEventsToGenerationResponse, type AIService } from "../runtime/ai-service.ts"

export type ScriptedResponse =
  | ReadonlyArray<StreamEvent>
  | Stream.Stream<StreamEvent, AIError>

export interface TestLLMGate {
  readonly started: Effect.Effect<number>
  readonly waitStarted: (count: number) => Effect.Effect<void>
  readonly release: Effect.Effect<void>
}

export interface TestLLMControl {
  readonly push: (...responses: ReadonlyArray<ScriptedResponse>) => Effect.Effect<void>
  readonly always: (response: ScriptedResponse) => Effect.Effect<void>
  readonly serve: (handler: (request: LLMRequest) => ScriptedResponse) => Effect.Effect<void>
  readonly requests: () => Effect.Effect<ReadonlyArray<LLMRequest>>
  readonly wait: (count: number) => Effect.Effect<void>
  readonly gate: () => Effect.Effect<TestLLMGate, never, Scope.Scope>
}

export class TestLLMTag extends Context.Tag("@openagent/ai/TestLLM")<
  TestLLMTag,
  TestLLMControl
>() {}

interface GateRecord {
  startedCount: number
  readonly releaseDeferred: Deferred.Deferred<void>
  readonly startedWaiters: Array<{ readonly target: number; readonly deferred: Deferred.Deferred<void> }>
}

interface TestLLMState {
  readonly queue: Array<ScriptedResponse>
  fallback: ScriptedResponse | ((request: LLMRequest) => ScriptedResponse) | undefined
  readonly recorded: Array<LLMRequest>
  readonly waiters: Array<{ readonly target: number; readonly deferred: Deferred.Deferred<void> }>
  readonly gates: Set<GateRecord>
}

const toStream = (response: ScriptedResponse): Stream.Stream<StreamEvent, AIError> => {
  if (typeof response === "object" && response !== null && Stream.StreamTypeId in response) {
    return response as Stream.Stream<StreamEvent, AIError>
  }
  return Stream.fromIterable(response as ReadonlyArray<StreamEvent>)
}

const makeTestLLMImpl = (options?: {
  readonly fallback?: ScriptedResponse | ((request: LLMRequest) => ScriptedResponse)
  readonly transformRequest?: (request: LLMRequest) => LLMRequest
}): { readonly control: TestLLMControl; readonly aiService: AIService } => {
  const state: TestLLMState = {
    queue: [],
    fallback: options?.fallback,
    recorded: [],
    waiters: [],
    gates: new Set(),
  }

  const notifyArrivalWaiters = (): Effect.Effect<void> =>
    Effect.forEach(
      state.waiters.filter((w) => state.recorded.length >= w.target),
      (w) =>
        Effect.sync(() => {
          const idx = state.waiters.indexOf(w)
          if (idx >= 0) {
            state.waiters.splice(idx, 1)
          }
        }).pipe(Effect.andThen(Deferred.succeed(w.deferred, undefined))),
      { discard: true },
    )

  const notifyGateArrival = (): Effect.Effect<ReadonlyArray<GateRecord>> =>
    Effect.gen(function* () {
      const captured = [...state.gates]
      for (const g of captured) {
        g.startedCount += 1
        const ready = g.startedWaiters.filter((w) => g.startedCount >= w.target)
        for (const w of ready) {
          const idx = g.startedWaiters.indexOf(w)
          if (idx >= 0) {
            g.startedWaiters.splice(idx, 1)
          }
          yield* Deferred.succeed(w.deferred, undefined)
        }
      }
      return captured
    })

  const resolveResponseStream = (request: LLMRequest): Stream.Stream<StreamEvent, AIError> =>
    Stream.unwrap(
      Effect.gen(function* () {
        const snapshot = options?.transformRequest ? options.transformRequest(request) : request
        state.recorded.push(snapshot)
        yield* notifyArrivalWaiters()

        const capturedGates = yield* notifyGateArrival()
        for (const g of capturedGates) {
          yield* Deferred.await(g.releaseDeferred)
        }

        let scripted: ScriptedResponse | undefined
        if (state.queue.length > 0) {
          scripted = state.queue.shift()
        } else if (state.fallback !== undefined) {
          scripted = typeof state.fallback === "function" ? state.fallback(request) : state.fallback
        }

        if (scripted === undefined) {
          return yield* Effect.dieMessage("TestLLM queue exhausted with no fallback configured")
        }

        return toStream(scripted)
      }),
    )

  const unimplementedMedia = (group: string) => ({
    request: (): never => {
      throw new AIError({
        reason: new UnsupportedOperation({
          message: `TestLLM does not implement media group "${group}"`,
          operation: `${group}.request`,
        }),
      })
    },
    generate: () =>
      Effect.fail(
        new AIError({
          reason: new UnsupportedOperation({
            message: `TestLLM does not implement media group "${group}"`,
            operation: `${group}.generate`,
          }),
        }),
      ),
    stream: () =>
      Stream.fail(
        new AIError({
          reason: new UnsupportedOperation({
            message: `TestLLM does not implement media group "${group}"`,
            operation: `${group}.stream`,
          }),
        }),
      ),
    start: () =>
      Effect.fail(
        new AIError({
          reason: new UnsupportedOperation({
            message: `TestLLM does not implement media group "${group}"`,
            operation: `${group}.start`,
          }),
        }),
      ),
    status: () =>
      Effect.fail(
        new AIError({
          reason: new UnsupportedOperation({
            message: `TestLLM does not implement media group "${group}"`,
            operation: `${group}.status`,
          }),
        }),
      ),
    result: () =>
      Effect.fail(
        new AIError({
          reason: new UnsupportedOperation({
            message: `TestLLM does not implement media group "${group}"`,
            operation: `${group}.result`,
          }),
        }),
      ),
    cancel: () =>
      Effect.fail(
        new AIError({
          reason: new UnsupportedOperation({
            message: `TestLLM does not implement media group "${group}"`,
            operation: `${group}.cancel`,
          }),
        }),
      ),
  })

  const stream: AIService["stream"] = (input) =>
    Stream.unwrap(
      Effect.try({
        try: () => buildLLMRequest(input),
        catch: (error) => toAIError(error),
      }).pipe(Effect.map((req) => resolveResponseStream(req))),
    )

  const generate: AIService["generate"] = (input) =>
    Stream.runCollect(stream(input)).pipe(
      Effect.map((chunk) => collectEventsToGenerationResponse([...chunk])),
    )

  const control: TestLLMControl = {
    push: (...responses) =>
      Effect.sync(() => {
        state.queue.push(...responses)
      }),
    always: (response) =>
      Effect.sync(() => {
        state.fallback = response
      }),
    serve: (handler) =>
      Effect.sync(() => {
        state.fallback = handler
      }),
    requests: () => Effect.sync(() => [...state.recorded]),
    wait: (count) =>
      Effect.gen(function* () {
        if (state.recorded.length >= count) {
          return
        }
        const deferred = yield* Deferred.make<void>()
        state.waiters.push({ target: count, deferred })
        yield* Deferred.await(deferred)
      }),
    gate: () =>
      Effect.acquireRelease(
        Effect.gen(function* () {
          const releaseDeferred = yield* Deferred.make<void>()
          const record: GateRecord = {
            startedCount: 0,
            releaseDeferred,
            startedWaiters: [],
          }
          state.gates.add(record)

          const release = Effect.sync(() => {
            state.gates.delete(record)
          }).pipe(Effect.andThen(Deferred.succeed(releaseDeferred, undefined)), Effect.asVoid)

          const gateApi: TestLLMGate = {
            started: Effect.sync(() => record.startedCount),
            waitStarted: (count) =>
              Effect.gen(function* () {
                if (record.startedCount >= count) {
                  return
                }
                const deferred = yield* Deferred.make<void>()
                record.startedWaiters.push({ target: count, deferred })
                yield* Deferred.await(deferred)
              }),
            release,
          }
          return { record, gateApi, release }
        }),
        ({ release }) => release,
      ).pipe(Effect.map(({ gateApi }) => gateApi)),
  }

  const aiService: AIService = {
    generate,
    stream,
    image: unimplementedMedia("image"),
    video: unimplementedMedia("video"),
    speech: unimplementedMedia("speech"),
    transcription: unimplementedMedia("transcription"),
    decision: unimplementedMedia("decision"),
    embedding: unimplementedMedia("embedding"),
  }

  return { control, aiService }
}

export const TestLLM = {
  Test: TestLLMTag,
  testLayer: (options?: {
    readonly fallback?: ScriptedResponse | ((request: LLMRequest) => ScriptedResponse)
    readonly transformRequest?: (request: LLMRequest) => LLMRequest
  }): Layer.Layer<AIServiceTag | TestLLMTag> =>
    Layer.mergeAll(
      Layer.effectContext(
        Effect.sync(() => {
          const { control, aiService } = makeTestLLMImpl(options)
          return Context.empty().pipe(
            Context.add(TestLLMTag, control),
            Context.add(AIServiceTag, aiService),
          )
        }),
      ),
    ) as unknown as Layer.Layer<AIServiceTag | TestLLMTag>,

  text: (value: string, id = "text-0"): ReadonlyArray<StreamEvent> => [
    StreamEvent.textStart({ id }),
    StreamEvent.textDelta({ id, text: value }),
    StreamEvent.textEnd({ id }),
    StreamEvent.finish({ reason: "stop" }),
  ],

  textWithUsage: (
    value: string,
    id: string,
    inputTokens: number,
    outputTokens = 1,
  ): ReadonlyArray<StreamEvent> => [
    StreamEvent.textStart({ id }),
    StreamEvent.textDelta({ id, text: value }),
    StreamEvent.textEnd({ id }),
    StreamEvent.finish({
      reason: "stop",
      usage: {
        inputTokens,
        outputTokens,
        totalTokens: inputTokens + outputTokens,
      },
    }),
  ],

  toolCall: (id: string, name: string, input: unknown): StreamEvent =>
    StreamEvent.toolCall({ id, name, input }),

  stop: (...events: ReadonlyArray<StreamEvent>): ReadonlyArray<StreamEvent> => [
    ...events,
    StreamEvent.finish({ reason: "stop" }),
  ],

  toolCalls: (...events: ReadonlyArray<StreamEvent>): ReadonlyArray<StreamEvent> => [
    ...events,
    StreamEvent.finish({ reason: "tool-calls" }),
  ],

  complete: (
    meta: { readonly reason: FinishReason; readonly usage?: Usage; readonly native?: Record<string, unknown> },
    ...events: ReadonlyArray<StreamEvent>
  ): ReadonlyArray<StreamEvent> => {
    const base = events.filter((e) => e.type !== "finish")
    const finish: Finish = {
      reason: meta.reason,
      ...(meta.native !== undefined ? { native: meta.native } : {}),
    }
    return [
      ...base,
      StreamEvent.finish({
        finish,
        ...(meta.usage !== undefined ? { usage: meta.usage } : {}),
      }),
    ]
  },

  failAfter: (
    error: AIError,
    ...events: ReadonlyArray<StreamEvent>
  ): Stream.Stream<StreamEvent, AIError> =>
    Stream.fromIterable(events).pipe(Stream.concat(Stream.fail(error))),

  hangAfter: (...events: ReadonlyArray<StreamEvent>): Stream.Stream<StreamEvent, AIError> =>
    Stream.fromIterable(events).pipe(Stream.concat(Stream.never)),
} as const
