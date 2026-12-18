import { describe, expect, test } from "bun:test"
import { AIError, Message, type AssistantMessage, type MediaAsset } from "@openagent/ai"
import {
  createSdkExecutionEngine,
  isImageRejectionError,
  stripImageParts,
  type AgentExecutionControls,
} from "../../src/agent/engine.ts"

const model = { id: "model", provider: "fixture" } as never

const controls = (events: Array<{ name: string; data: unknown }>, saved: Array<AssistantMessage>): AgentExecutionControls => ({
  emit: (name, data) => {
    events.push({ name, data })
  },
  onStatus: () => undefined,
  onTurnStart: () => undefined,
  onTurnResolved: () => undefined,
  recordAssistantMessage: (message) => {
    saved.push(message)
  },
  saveCheckpoint: () => undefined,
  recordToolResult: () => undefined,
})

const imageError = (message: string, status: number | undefined): AIError =>
  new AIError({
    ...(status !== undefined
      ? { details: { kind: "invalid-request", status } }
      : { details: { kind: "provider" } }),
    message,
  })

const userWithImage = (text: string, imageCount = 1): Message =>
  Message.user([
    { type: "text", text },
    ...Array.from({ length: imageCount }, () => ({
      type: "media" as const,
      media: new Uint8Array([1, 2, 3, 4]),
      mediaType: "image/png",
    })),
  ])

describe("5.20 provider image strip recovery", () => {
  test("strips media parts after an image rejection and retries the same turn once", async () => {
    const attempts: Array<ReadonlyArray<Message>> = []
    const client = {
      stream: (request: { readonly messages: ReadonlyArray<Message> }) => {
        attempts.push(request.messages)
        if (attempts.length === 1) {
          return (async function* () {
            throw imageError("Invalid image data: input_image image_url normalization error", 400)
          })()
        }
        return (async function* () {
          yield { type: "text-start", id: "t1" }
          yield { type: "text-delta", id: "t1", text: "recovered" }
          yield {
            type: "finish",
            finish: { reason: "stop" },
            usage: { inputTokens: 3, outputTokens: 2 },
            message: Message.assistant("recovered"),
          }
        })()
      },
    }
    const engine = createSdkExecutionEngine({ client: client as never, toolRegistry: {} as never })
    const events: Array<{ name: string; data: unknown }> = []
    const saved: Array<AssistantMessage> = []
    const outcome = await engine.run({
      runId: "run-1",
      model,
      messages: [userWithImage("inspect this"), Message.assistant("ok")],
      maxTurns: 2,
      toolDefinitions: [],
      allowedToolNames: new Set(),
      signal: new AbortController().signal,
    }, controls(events, saved))

    expect(outcome.terminalStatus).toBe("completed")
    expect(attempts).toHaveLength(2)
    const retried = attempts[1] ?? []
    expect(JSON.stringify(retried)).not.toContain('"type":"media"')
    expect(JSON.stringify(retried)).toContain("removed because the API rejected it as invalid image data")
    expect(JSON.stringify(retried)).toContain("inspect this")
    expect(JSON.stringify(retried)).toContain('"role":"assistant"')
    const edited = events.filter((event) => event.name === "context-edited")
    expect(edited).toHaveLength(1)
    expect(edited[0]?.data).toMatchObject({
      type: "context-edited",
      phase: "accepted",
      when: "image rejection",
      imagesBefore: 1,
      imagesAfter: 0,
      viewedImages: 0,
    })
    expect(saved[0] && Message.text(saved[0])).toBe("recovered")
  })

  test("rethrows when there is no image to strip and does not retry generic errors", async () => {
    let calls = 0
    const client = {
      stream: () => {
        calls += 1
        return (async function* () {
          throw imageError("Invalid image data: invalid image", 400)
        })()
      },
    }
    const engine = createSdkExecutionEngine({ client: client as never, toolRegistry: {} as never })
    const events: Array<{ name: string; data: unknown }> = []
    await expect(engine.run({
      runId: "run-2",
      model,
      messages: [Message.user("plain text")],
      maxTurns: 2,
      toolDefinitions: [],
      allowedToolNames: new Set(),
      signal: new AbortController().signal,
    }, controls(events, []))).rejects.toThrow("Invalid image data")
    expect(calls).toBe(1)
    expect(events.some((event) => event.name === "context-edited")).toBe(false)

    let genericCalls = 0
    const generic = {
      stream: () => {
        genericCalls += 1
        return (async function* () {
          throw new AIError({ details: { kind: "provider", status: 400 }, message: "Bad request" })
        })()
      },
    }
    const genericEngine = createSdkExecutionEngine({ client: generic as never, toolRegistry: {} as never })
    await expect(genericEngine.run({
      runId: "run-3",
      model,
      messages: [userWithImage("plain")],
      maxTurns: 2,
      toolDefinitions: [],
      allowedToolNames: new Set(),
      signal: new AbortController().signal,
    }, controls([], []))).rejects.toThrow("Bad request")
    expect(genericCalls).toBe(1)
  })

  test("classifies image rejections and replaces user and assistant media parts", () => {
    expect(isImageRejectionError(imageError("invalid_image: unsupported", 400))).toBe(true)
    expect(isImageRejectionError(imageError("input_image image_url normalization error", 200))).toBe(true)
    expect(isImageRejectionError(imageError("vision is not supported by this model", 422))).toBe(true)
    expect(isImageRejectionError(imageError("Bad request", 400))).toBe(false)
    expect(isImageRejectionError(new Error("network down"))).toBe(false)

    const assistant = Message.assistant([
      { type: "media", media: { mediaType: "image/png" } as MediaAsset },
      { type: "text", text: "kept" },
    ])
    const result = stripImageParts([userWithImage("hello", 2), assistant])
    expect(result.removed).toBe(3)
    expect(result.messages.some((message) =>
      JSON.stringify(message).includes('"type":"media"'))).toBe(false)
    expect(JSON.stringify(result.messages)).toContain("kept")
    expect(JSON.stringify(result.messages)).toContain("hello")
  })
})
