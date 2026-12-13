import { Effect, Stream } from "effect"
import { AIError, UnsupportedOperation } from "../core/errors.ts"
import { buildLLMRequest, type LLMRequest, type ModelRecord, type RequestInput } from "../core/request.ts"
import type { InferSchemaType, SchemaInput } from "../core/schema-adapter.ts"
import type { GenerationResponse, StreamEvent } from "../core/stream-event.ts"
import { resolveStructuredOutputToolName, type ToolsInput } from "../core/tool.ts"
import { AIServiceTag } from "./ai-service.ts"
import { collectEventsToGenerationResponse, collectStreamEvents, type CollectedResult } from "./stream-results.ts"
import {
  applySingleTurnSchemaToStream,
  makeMissingStructuredOutputError,
  structuredOutputHandledRequests,
} from "./structured-output.ts"
import { makeLoopStream, type EffectLoopUntilFn } from "./tool-loop.ts"

type MediaGroupName = "image" | "video" | "speech" | "transcription" | "decision" | "embedding"

const makeDelegatingMediaGroup = (group: MediaGroupName) => ({
  request: (_input: unknown): never => {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: `ai.${group} is not implemented in this slice`,
        operation: group,
      }),
    })
  },
  generate: (input: unknown) =>
    Effect.flatMap(Effect.service(AIServiceTag), (service) => service[group].generate(input)),
  stream: (input: unknown) =>
    Stream.unwrap(Effect.map(Effect.service(AIServiceTag), (service) => service[group].stream(input))),
  start: (input: unknown) =>
    Effect.flatMap(Effect.service(AIServiceTag), (service) => service[group].start(input)),
  status: (model: unknown, id: string) =>
    Effect.flatMap(Effect.service(AIServiceTag), (service) => service[group].status(model, id)),
  result: (model: unknown, id: string) =>
    Effect.flatMap(Effect.service(AIServiceTag), (service) => service[group].result(model, id)),
  cancel: (model: unknown, id: string) =>
    Effect.flatMap(Effect.service(AIServiceTag), (service) => service[group].cancel(model, id)),
})

export type EffectRequestInput<
  M extends ModelRecord<"language", Record<string, unknown>> = ModelRecord<"language", Record<string, unknown>>,
  Tools extends ToolsInput = ToolsInput,
  S = unknown,
> = Omit<RequestInput<M, S>, "tools" | "toolChoice" | "until"> & {
  readonly tools?: Tools
  readonly toolChoice?:
    | "auto"
    | "none"
    | "required"
    | {
        readonly type: "tool"
        readonly name: Tools extends ReadonlyArray<infer Item>
          ? Item extends { readonly name: infer N extends string }
            ? string extends N
              ? string
              : N
            : string
          : Tools extends Readonly<Record<string, infer Item>>
            ? Item extends { readonly name: infer N extends string }
              ? string extends N
                ? string
                : N
              : string
            : string
      }
  readonly until?: EffectLoopUntilFn
}

const aiRequest = <
  M extends ModelRecord<"language", Record<string, unknown>>,
  Tools extends ToolsInput = ToolsInput,
  S extends SchemaInput<unknown> | undefined = undefined,
>(
  input: EffectRequestInput<M, Tools, InferSchemaType<S>> | LLMRequest<M, InferSchemaType<S>>,
): LLMRequest<M, InferSchemaType<S>> => buildLLMRequest(input as RequestInput<M>) as LLMRequest<M, InferSchemaType<S>>

export const ai = {
  request: aiRequest,
  generate: <
    M extends ModelRecord<"language", Record<string, unknown>>,
    Tools extends ToolsInput = ToolsInput,
    S extends SchemaInput<unknown> | undefined = undefined,
  >(
    input:
      | (EffectRequestInput<M, Tools, InferSchemaType<S>> & { readonly schema?: S })
      | LLMRequest<M, InferSchemaType<S>>,
  ): Effect.Effect<
    S extends undefined
      ? GenerationResponse
      : Omit<GenerationResponse, "object"> & { readonly object: InferSchemaType<S> },
    AIError,
    AIServiceTag
  > =>
    Effect.flatMap(Effect.service(AIServiceTag), (service) => {
      const req = buildLLMRequest(input as RequestInput<M>)
      // Ensure single-turn schema decoding runs even when AIService is a test double (TestLLM/TestAI)
      if (req.schema !== undefined) {
        const hiddenName = resolveStructuredOutputToolName(req.tools)
        structuredOutputHandledRequests.add(req)
        return Stream.runCollect(
          applySingleTurnSchemaToStream(service.stream(req), req.schema, hiddenName),
        ).pipe(Effect.map((chunk) => collectEventsToGenerationResponse([...chunk])))
      }
      return service.generate(req)
    }) as Effect.Effect<
      S extends undefined
        ? GenerationResponse
        : Omit<GenerationResponse, "object"> & { readonly object: InferSchemaType<S> },
      AIError,
      AIServiceTag
    >,
  stream: <
    M extends ModelRecord<"language", Record<string, unknown>>,
    Tools extends ToolsInput = ToolsInput,
    S extends SchemaInput<unknown> | undefined = undefined,
  >(
    input: EffectRequestInput<M, Tools, InferSchemaType<S>> | LLMRequest<M, InferSchemaType<S>>,
  ): Stream.Stream<StreamEvent, AIError, AIServiceTag> =>
    Stream.unwrap(
      Effect.map(Effect.service(AIServiceTag), (service) => {
        const req = buildLLMRequest(input as RequestInput<M>)
        if (req.schema !== undefined) {
          const hiddenName = resolveStructuredOutputToolName(req.tools)
          structuredOutputHandledRequests.add(req)
          return applySingleTurnSchemaToStream(service.stream(req), req.schema, hiddenName)
        }
        return service.stream(req)
      }),
    ),
  loop: <
    M extends ModelRecord<"language", Record<string, unknown>>,
    Tools extends ToolsInput = ToolsInput,
    S extends SchemaInput<unknown> | undefined = undefined,
  >(
    input: EffectRequestInput<M, Tools, InferSchemaType<S>> | LLMRequest<M, InferSchemaType<S>>,
  ): Stream.Stream<StreamEvent, AIError, AIServiceTag> =>
    Stream.unwrap(
      Effect.map(Effect.service(AIServiceTag), (service) =>
        makeLoopStream((stepReq) => service.stream(stepReq), input as RequestInput<M>),
      ),
    ),
  collect: <T = unknown>(
    stream: Stream.Stream<StreamEvent, AIError, AIServiceTag>,
  ): Effect.Effect<CollectedResult<T>, AIError, AIServiceTag> =>
    Stream.runCollect(stream).pipe(
      Effect.map((chunk) => collectStreamEvents<T>([...chunk])),
    ),
  object: <
    M extends ModelRecord<"language", Record<string, unknown>>,
    S extends SchemaInput<unknown>,
    Tools extends ToolsInput = ToolsInput,
  >(
    input: EffectRequestInput<M, Tools, InferSchemaType<S>> & { readonly schema: S },
  ): Effect.Effect<InferSchemaType<S>, AIError, AIServiceTag> =>
    Effect.flatMap(Effect.service(AIServiceTag), (service) => {
      const req = buildLLMRequest(input as RequestInput<M>)
      const hiddenName = resolveStructuredOutputToolName(req.tools)
      structuredOutputHandledRequests.add(req)
      return Stream.runCollect(
        applySingleTurnSchemaToStream(service.stream(req), req.schema, hiddenName),
      ).pipe(
        Effect.flatMap((chunk) => {
          const res = collectEventsToGenerationResponse([...chunk])
          if (res.object === undefined && res.finish.reason !== "stop") {
            return Effect.fail(makeMissingStructuredOutputError(res))
          }
          return Effect.succeed(res.object as InferSchemaType<S>)
        }),
      )
    }),
  image: makeDelegatingMediaGroup("image"),
  video: makeDelegatingMediaGroup("video"),
  speech: makeDelegatingMediaGroup("speech"),
  transcription: makeDelegatingMediaGroup("transcription"),
  decision: makeDelegatingMediaGroup("decision"),
  embedding: makeDelegatingMediaGroup("embedding"),
} as const
