import { Effect, Layer, Stream } from "effect"
import type { AIError } from "../core/errors.ts"
import { AIServiceTag, type AIService } from "../runtime/ai-service.ts"
import { collectEventsToGenerationResponse } from "../runtime/stream-results.ts"

export interface PartialMediaGroupImpl {
  readonly request?: (input: unknown) => never
  readonly generate?: (input: unknown) => Effect.Effect<unknown, AIError>
  readonly stream?: (input: unknown) => Stream.Stream<unknown, AIError>
  readonly start?: (input: unknown) => Effect.Effect<unknown, AIError>
  readonly status?: (model: unknown, id: string) => Effect.Effect<unknown, AIError>
  readonly result?: (model: unknown, id: string) => Effect.Effect<unknown, AIError>
  readonly cancel?: (model: unknown, id: string) => Effect.Effect<unknown, AIError>
}

export interface PartialAIServiceImpl {
  readonly generate?: AIService["generate"]
  readonly stream?: AIService["stream"]
  readonly image?: PartialMediaGroupImpl
  readonly video?: PartialMediaGroupImpl
  readonly speech?: PartialMediaGroupImpl
  readonly transcription?: PartialMediaGroupImpl
  readonly decision?: PartialMediaGroupImpl
  readonly embedding?: PartialMediaGroupImpl
}

const unimplEffect = (op: string): Effect.Effect<never, AIError> =>
  Effect.dieMessage(`AI.${op} is not implemented in this test`)

const unimplStream = (op: string): Stream.Stream<never, AIError> =>
  Stream.dieMessage(`AI.${op} is not implemented in this test`)

const buildMediaGroup = (name: string, impl?: PartialMediaGroupImpl): AIService["image"] => ({
  request: impl?.request ?? ((_input: unknown): never => {
    throw new Error(`AI.${name}.request is not implemented in this test`)
  }),
  generate: (impl?.generate ?? ((_input: unknown) => unimplEffect(`${name}.generate`))) as AIService["image"]["generate"],
  stream: (impl?.stream ?? ((_input: unknown) => unimplStream(`${name}.stream`))) as AIService["image"]["stream"],
  start: (impl?.start ?? ((_input: unknown) => unimplEffect(`${name}.start`))) as AIService["image"]["start"],
  status: (impl?.status ?? ((_model: unknown, _id: string) => unimplEffect(`${name}.status`))) as AIService["image"]["status"],
  result: (impl?.result ?? ((_model: unknown, _id: string) => unimplEffect(`${name}.result`))) as AIService["image"]["result"],
  cancel: (impl?.cancel ?? ((_model: unknown, _id: string) => unimplEffect(`${name}.cancel`))) as AIService["image"]["cancel"],
})

export const TestAI = {
  make: (impl: PartialAIServiceImpl): AIService => {
    const streamFn: AIService["stream"] =
      impl.stream ?? ((_input) => unimplStream("stream"))

    const generateFn: AIService["generate"] =
      impl.generate ??
      (impl.stream
        ? (input) =>
            Stream.runCollect(streamFn(input)).pipe(
              Effect.map((chunk) => collectEventsToGenerationResponse([...chunk])),
            )
        : (_input) => unimplEffect("generate"))

    return {
      generate: generateFn,
      stream: streamFn,
      image: buildMediaGroup("image", impl.image),
      video: buildMediaGroup("video", impl.video),
      speech: buildMediaGroup("speech", impl.speech),
      transcription: buildMediaGroup("transcription", impl.transcription),
      decision: buildMediaGroup("decision", impl.decision),
      embedding: buildMediaGroup("embedding", impl.embedding),
    }
  },

  layer: (impl: PartialAIServiceImpl): Layer.Layer<AIServiceTag> =>
    Layer.succeed(AIServiceTag, TestAI.make(impl)),
} as const
