import { Cause, Effect, Exit, Queue, Stream } from "effect"
import { getInvalidToolJsonMeta } from "../apis/shared/compile-helpers.ts"
import { toAIError, type AIError } from "../core/errors.ts"
import { Message, type Message as MessageType, type ToolCallPart, type ToolResultPart } from "../core/message.ts"
import { buildLLMRequest, type LLMRequest, type RequestInput } from "../core/request.ts"
import { StreamEvent, type Usage } from "../core/stream-event.ts"
import {
  resolveStructuredOutputToolName,
  validateToolInput,
  validateToolOutput,
  type ToolChoice,
  type ToolDefinition,
} from "../core/tool.ts"
import { collectEventsToGenerationResponse, type LoopStep } from "./stream-results.ts"
import {
  convertHiddenToolCallToTextMessage,
  decodeStructuredCall,
  makeMissingStructuredOutputError,
  structuredOutputHandledRequests,
} from "./structured-output.ts"

export type EffectLoopUntilFn = (context: {
  readonly steps: ReadonlyArray<LoopStep>
}) => boolean | Promise<boolean> | Effect.Effect<boolean, unknown, never>

const addNum = (a: number | undefined, b: number | undefined): number | undefined => {
  if (a === undefined && b === undefined) {
    return undefined
  }
  return (a ?? 0) + (b ?? 0)
}

const sumUsage = (acc: Usage | undefined, next: Usage | undefined): Usage | undefined => {
  if (acc === undefined) {
    return next
  }
  if (next === undefined) {
    return acc
  }
  const inputTokens = addNum(acc.inputTokens, next.inputTokens)
  const outputTokens = addNum(acc.outputTokens, next.outputTokens)
  const totalTokens = addNum(acc.totalTokens, next.totalTokens)
  const reasoningTokens = addNum(acc.reasoningTokens, next.reasoningTokens)
  const cacheReadInputTokens = addNum(acc.cacheReadInputTokens, next.cacheReadInputTokens)
  const cacheWriteInputTokens = addNum(acc.cacheWriteInputTokens, next.cacheWriteInputTokens)
  const cost = addNum(acc.cost, next.cost)

  return {
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(totalTokens !== undefined ? { totalTokens } : {}),
    ...(reasoningTokens !== undefined ? { reasoningTokens } : {}),
    ...(cacheReadInputTokens !== undefined ? { cacheReadInputTokens } : {}),
    ...(cacheWriteInputTokens !== undefined ? { cacheWriteInputTokens } : {}),
    ...(cost !== undefined ? { cost } : {}),
  }
}

const executeToolCallEffect = (
  call: ToolCallPart,
  toolsByName: ReadonlyMap<string, ToolDefinition>,
  signal: AbortSignal,
): Effect.Effect<ToolResultPart> =>
  Effect.gen(function* () {
    const invalidJson = getInvalidToolJsonMeta(call.input)
    if (invalidJson !== undefined) {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: {
          error: `Invalid JSON arguments for tool "${call.name}": ${invalidJson.error}`,
          raw: invalidJson.raw,
        },
        isError: true,
      }
    }

    const toolDef = toolsByName.get(call.name)
    if (!toolDef) {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: `Unknown tool "${call.name}"` },
        isError: true,
      }
    }

    const validatedInput = yield* Effect.tryPromise({
      try: () => validateToolInput(toolDef, call.input),
      catch: (err) => toAIError(err),
    }).pipe(
      Effect.result,
    )

    if (validatedInput._tag === "Failure") {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: validatedInput.failure.message },
        isError: true,
      }
    }

    const execFn =
      "execute" in toolDef && typeof toolDef.execute === "function"
        ? (toolDef.execute as (
            input: unknown,
            context: { readonly signal: AbortSignal },
          ) => unknown)
        : undefined

    if (!execFn) {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: `Tool "${call.name}" has no execute handler` },
        isError: true,
      }
    }

    const rawResult = yield* Effect.tryPromise({
      try: async () => {
        const out = execFn(validatedInput.success, { signal })
        if (Effect.isEffect(out)) {
          return await Effect.runPromise(out as Effect.Effect<unknown, unknown, never>)
        }
        return await out
      },
      catch: (err) => err,
    }).pipe(Effect.result)

    if (rawResult._tag === "Failure") {
      const err = rawResult.failure
      const msg = err instanceof Error ? err.message : String(err)
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: msg },
        isError: true,
      }
    }

    const validatedOutput = yield* Effect.tryPromise({
      try: () => validateToolOutput(toolDef, rawResult.success),
      catch: (err) => toAIError(err),
    }).pipe(Effect.result)

    if (validatedOutput._tag === "Failure") {
      return {
        type: "tool-result" as const,
        id: call.id,
        name: call.name,
        output: { error: validatedOutput.failure.message },
        isError: true,
      }
    }

    return {
      type: "tool-result" as const,
      id: call.id,
      name: call.name,
      output: validatedOutput.success,
    }
  })

const evaluateUntilPredicate = (
  untilFn: unknown,
  steps: ReadonlyArray<LoopStep>,
): Effect.Effect<boolean, AIError> => {
  if (typeof untilFn !== "function") {
    return Effect.succeed(false)
  }
  return Effect.tryPromise({
    try: async () => {
      const res = (untilFn as (ctx: { readonly steps: ReadonlyArray<LoopStep> }) => unknown)({
        steps: [...steps],
      })
      if (Effect.isEffect(res)) {
        return Boolean(await Effect.runPromise(res as Effect.Effect<unknown, unknown, never>))
      }
      return Boolean(await res)
    },
    catch: (err) => toAIError(err),
  })
}

const isForcedToolChoice = (choice: ToolChoice | undefined): boolean =>
  choice === "required" || (typeof choice === "object" && choice !== null && choice.type === "tool")

const emitTerminalStep = (
  queue: Queue.Queue<StreamEvent, AIError | Cause.Done>,
  stepResponse: { readonly finish: ReturnType<typeof collectEventsToGenerationResponse>["finish"]; readonly usage?: Usage; readonly message: ReturnType<typeof collectEventsToGenerationResponse>["message"] },
  totalUsage: Usage | undefined,
  options?: { readonly message?: ReturnType<typeof collectEventsToGenerationResponse>["message"]; readonly object?: unknown },
): void => {
  const finalMessage = options?.message ?? stepResponse.message
  Queue.offerUnsafe(queue,
    StreamEvent.stepFinish({
      finish: stepResponse.finish,
      ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
      message: finalMessage,
    }),
  )
  Queue.offerUnsafe(queue,
    StreamEvent.finish({
      finish: stepResponse.finish,
      ...(totalUsage !== undefined ? { usage: totalUsage } : {}),
      message: finalMessage,
      ...(options?.object !== undefined ? { object: options.object } : {}),
    }),
  )
}

export const makeLoopStream = (
  runStepStream: (request: LLMRequest) => Stream.Stream<StreamEvent, AIError>,
  input: RequestInput | LLMRequest,
): Stream.Stream<StreamEvent, AIError> =>
  Stream.unwrap(
    Effect.gen(function* () {
      const initialRequest = yield* Effect.try({
        try: () => buildLLMRequest(input),
        catch: (error) => toAIError(error),
      })

      const loopAbort = new AbortController()
      yield* Effect.addFinalizer(() => Effect.sync(() => loopAbort.abort()))

      const toolsByName = new Map<string, ToolDefinition>()
      for (const toolDef of initialRequest.tools ?? []) {
        toolsByName.set(toolDef.name, toolDef)
      }

      const hiddenName =
        initialRequest.schema !== undefined
          ? resolveStructuredOutputToolName(initialRequest.tools)
          : undefined

      return Stream.callback<StreamEvent, AIError>((queue) =>
        Effect.gen(function* () {
          let currentMessages: Array<MessageType> = [...initialRequest.messages]
          let currentToolChoice: ToolChoice | undefined = initialRequest.toolChoice
          const steps: Array<LoopStep> = []
          let totalUsage: Usage | undefined
          let stepIndex = 0
          let cancelled = false

          yield* Effect.addFinalizer(() =>
            Effect.sync(() => {
              cancelled = true
              loopAbort.abort()
            }),
          )

          const loop = Effect.gen(function* () {
            while (!cancelled) {
            const stepRequest: LLMRequest = {
              ...initialRequest,
              messages: currentMessages,
              ...(currentToolChoice !== undefined ? { toolChoice: currentToolChoice } : {}),
            }
            structuredOutputHandledRequests.add(stepRequest)

            yield* Effect.sync(() => {
              Queue.offerUnsafe(queue, StreamEvent.stepStart({ step: stepIndex }))
            })

            const stepEvents: Array<StreamEvent> = []
            yield* runStepStream(stepRequest).pipe(
              Stream.runForEach((ev) =>
                Effect.sync(() => {
                  stepEvents.push(ev)
                  if (ev.type !== "finish") {
                    Queue.offerUnsafe(queue, ev)
                  }
                }),
              ),
            )

            const stepResponse = collectEventsToGenerationResponse(stepEvents)
            const stepRecord: LoopStep = {
              message: stepResponse.message,
              ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
              finish: stepResponse.finish,
            }
            steps.push(stepRecord)
            totalUsage = sumUsage(totalUsage, stepResponse.usage)

            const stepCalls = Message.toolCalls(stepResponse.message).filter(
              (tc) => !tc.providerExecuted,
            )

            if (hiddenName !== undefined && initialRequest.schema !== undefined) {
              const hiddenCall = stepCalls.find((tc) => tc.name === hiddenName)
              const normalCalls = stepCalls.filter((tc) => tc.name !== hiddenName)

              if (hiddenCall !== undefined) {
                const decoded = yield* Effect.tryPromise({
                  try: () => decodeStructuredCall(initialRequest.schema, hiddenCall, stepResponse),
                  catch: (err) => toAIError(err),
                })

                if (normalCalls.length === 0) {
                  const transformedMsg = convertHiddenToolCallToTextMessage(
                    stepResponse.message,
                    hiddenCall.id,
                    decoded,
                  )
                  yield* Effect.sync(() => {
                    emitTerminalStep(queue, stepResponse, totalUsage, {
                      message: transformedMsg,
                      object: decoded,
                    })
                  })
                  return
                }

                // Mixed hidden tool + normal tools: execute normal tools, keep hidden call with plain success result
                const results = yield* Effect.forEach(
                  stepCalls,
                  (tc) =>
                    tc.id === hiddenCall.id
                      ? Effect.succeed<ToolResultPart>({
                          type: "tool-result",
                          id: tc.id,
                          name: tc.name,
                          output: { ok: true },
                        })
                      : executeToolCallEffect(tc, toolsByName, loopAbort.signal),
                  { concurrency: "unbounded" },
                )

                yield* Effect.sync(() => {
                  for (const res of results) {
                    Queue.offerUnsafe(queue, StreamEvent.toolResult(res))
                  }
                  emitTerminalStep(queue, stepResponse, totalUsage, { object: decoded })
                })
                return
              }
            }

            if (stepCalls.length === 0 || stepResponse.finish.reason === "length") {
              if (hiddenName !== undefined && initialRequest.schema !== undefined) {
                return yield* Effect.fail(makeMissingStructuredOutputError(stepResponse))
              }
              yield* Effect.sync(() => {
                emitTerminalStep(queue, stepResponse, totalUsage)
              })
              return
            }

            if (initialRequest.until !== undefined) {
              const shouldStop = yield* evaluateUntilPredicate(initialRequest.until, steps)
              if (shouldStop) {
                if (hiddenName !== undefined && initialRequest.schema !== undefined) {
                  return yield* Effect.fail(makeMissingStructuredOutputError(stepResponse))
                }
                yield* Effect.sync(() => {
                  emitTerminalStep(queue, stepResponse, totalUsage)
                })
                return
              }
            }

            const results = yield* Effect.forEach(
              stepCalls,
              (tc) => executeToolCallEffect(tc, toolsByName, loopAbort.signal),
              { concurrency: "unbounded" },
            )

            yield* Effect.sync(() => {
              for (const res of results) {
                Queue.offerUnsafe(queue, StreamEvent.toolResult(res))
              }
              Queue.offerUnsafe(queue,
                StreamEvent.stepFinish({
                  finish: stepResponse.finish,
                  ...(stepResponse.usage !== undefined ? { usage: stepResponse.usage } : {}),
                  message: stepResponse.message,
                }),
              )
            })

            currentMessages = [...currentMessages, stepResponse.message, Message.tool(results)]
            if (isForcedToolChoice(currentToolChoice)) {
              currentToolChoice = "auto"
            }
            stepIndex += 1
            }
          })

          return yield* loop.pipe(
            Effect.onExit((exit) =>
              Effect.sync(() => {
                if (cancelled || Exit.hasInterrupts(exit)) {
                  return
                }
                if (Exit.isSuccess(exit)) {
                  Queue.endUnsafe(queue)
                } else {
                  Queue.failCauseUnsafe(queue, Cause.fail(toAIError(exit.cause)))
                }
              }),
            ),
          )
        }),
      )
    }),
  )
