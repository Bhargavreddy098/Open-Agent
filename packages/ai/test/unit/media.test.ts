import { describe, expect, test } from "bun:test"
import { NodeFileSystem } from "@effect/platform-node"
import { Effect, Layer, Schema } from "effect"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { ai as promiseAi, AI, AIError, Media as PromiseMedia, Message as PromiseMessage, ToolCallPart, ToolResultPart } from "../../src/index.ts"
import { AI as EffectAI, Media as EffectMedia, Message, MessageSchema } from "../../src/effect.ts"
import { RequestExecutor } from "../../src/internal.ts"

const PNG_HEADER = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x01, 0x02])

describe("Media.Asset, lazy caching, FS bridges & Message schemas", () => {
  test("validates Message round-trip schemas and helper inspection", () => {
    const userMsg = Message.user([{ type: "text", text: "Check" }, { type: "media", media: PNG_HEADER }])
    const assistantMsg = Message.assistant([
      { type: "reasoning", text: "Thinking..." },
      { type: "text", text: "Answer" },
      ToolCallPart.make({ id: "tc-1", name: "lookup", input: { q: "x" } }),
    ])
    const toolMsg = Message.tool([ToolResultPart.make({ id: "tc-1", name: "lookup", output: { ok: true } })])

    Schema.asserts(MessageSchema, userMsg)
    expect(userMsg.role).toBe("user")
    expect(Message.text(assistantMsg)).toBe("Answer")
    expect(Message.reasoning(assistantMsg)).toBe("Thinking...")
    expect(Message.toolCalls(assistantMsg).length).toBe(1)
    Schema.asserts(MessageSchema, toolMsg)
    expect(toolMsg.role).toBe("tool")

    const pMsg = PromiseMessage.user("Hello")
    expect(PromiseMessage.text(pMsg)).toBe("Hello")
  })

  test("sniffs magic bytes, caches base64 & single-flight url fetches, streams chunks, and rejects Media.ref", async () => {
    const imgAsset = PromiseMedia.bytes(PNG_HEADER)
    expect(imgAsset.mediaType).toBe("image/png")

    const b64 = await promiseAi.base64(imgAsset)
    const fromB64 = PromiseMedia.base64(b64)
    expect(fromB64.mediaType).toBe("image/png")
    expect(await promiseAi.dataUrl(fromB64)).toBe(`data:image/png;base64,${b64}`)

    const chunkList: Array<Uint8Array> = []
    for await (const chunk of promiseAi.chunks(fromB64)) {
      chunkList.push(chunk)
    }
    expect(chunkList.length).toBe(1)
    expect([...chunkList[0]!]).toEqual([...PNG_HEADER])

    // Corrupt base64 fails with AIError
    const badB64 = PromiseMedia.base64("not-valid-base64!!!", "image/png")
    let b64Err: unknown
    try {
      await promiseAi.bytes(badB64)
    } catch (err: unknown) {
      b64Err = err
    }
    expect(b64Err).toBeInstanceOf(AIError)
    expect((b64Err as AIError).details.kind).toBe("invalid-request")

    // Single-flight URL caching
    let fetchCount = 0
    const mockFetch = (() => {
      fetchCount += 1
      return Promise.resolve(new Response(PNG_HEADER, { status: 200 }))
    }) as unknown as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    try {
      const urlAsset = PromiseMedia.url("https://cdn.example.local/img.png", { mediaType: "image/png" })
      const [b1, b2] = await Promise.all([client.bytes(urlAsset), client.bytes(urlAsset)])
      expect(fetchCount).toBe(1)
      expect([...b1]).toEqual([...PNG_HEADER])
      expect([...b2]).toEqual([...PNG_HEADER])

      const materialized = await client.materialize(urlAsset)
      expect(materialized.source.type).toBe("bytes")
      expect(fetchCount).toBe(1)
    } finally {
      await client.dispose()
    }

    // Media.ref fails bytes() and materialize() by design
    const refAsset = PromiseMedia.ref("openai", "file_123")
    let refErr: unknown
    try {
      await promiseAi.materialize(refAsset)
    } catch (err: unknown) {
      refErr = err
    }
    expect(refErr).toBeInstanceOf(AIError)
    expect((refErr as AIError).details.kind).toBe("unsupported")
  })

  test("ai.file/ai.write use node:fs/promises lazily and Media.file/Media.write use Effect FileSystem", async () => {
    const dir = mkdtempSync(join(tmpdir(), "openagent-media-"))
    const fileA = join(dir, "a.png")
    const fileB = join(dir, "b.png")

    try {
      const asset = PromiseMedia.bytes(PNG_HEADER)
      await promiseAi.write(asset, fileA)
      const loadedPromise = await promiseAi.file(fileA)
      expect(loadedPromise.mediaType).toBe("image/png")
      expect([...(await promiseAi.bytes(loadedPromise))]).toEqual([...PNG_HEADER])

      const appLayer = EffectAI.layer.pipe(
        Layer.provideMerge(RequestExecutor.fetchLayer),
        Layer.provideMerge(NodeFileSystem.layer),
      )

      const loadedEffectBytes = await Effect.runPromise(
        Effect.gen(function* () {
          const effAsset = yield* EffectMedia.file(fileA)
          yield* EffectMedia.write(effAsset, fileB)
          const roundTrip = yield* EffectMedia.file(fileB)
          return yield* roundTrip.bytes()
        }).pipe(Effect.provide(appLayer)),
      )
      expect([...loadedEffectBytes]).toEqual([...PNG_HEADER])
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})
