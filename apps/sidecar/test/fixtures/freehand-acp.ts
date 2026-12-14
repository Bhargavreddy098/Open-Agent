import { MAX_FRAME_BYTES } from "../../src/harness/freehand/index.ts"

export interface AcpWireVector {
  readonly name: string
  readonly chunks: ReadonlyArray<Uint8Array>
}

export function encodeNdjsonLine(message: Record<string, unknown>): Uint8Array {
  return Buffer.from(`${JSON.stringify(message)}\n`, "utf8")
}

/**
 * Generates byte-by-byte split UTF-8 chunks for a complete initialize/message fixture
 * containing multi-byte characters ("Done ✓ 🚀"), derived from third_party/freehand/tests/test_acp.py.
 */
export function buildEveryByteSplitVector(): {
  readonly lineBytes: Uint8Array
  readonly chunks: ReadonlyArray<Uint8Array>
  readonly expectedText: string
} {
  const expectedText = "Done ✓ 🚀"
  const lineBytes = encodeNdjsonLine({
    jsonrpc: "2.0",
    method: "session/update",
    params: {
      sessionId: "sess-utf8",
      update: {
        sessionUpdate: "agent_message_chunk",
        content: { type: "text", text: expectedText },
      },
    },
  })
  const chunks: Array<Uint8Array> = []
  for (let i = 0; i < lineBytes.byteLength; i++) {
    chunks.push(lineBytes.subarray(i, i + 1))
  }
  return { lineBytes, chunks, expectedText }
}

/**
 * Combines adjacent frames in a single chunk, separated by LF.
 */
export function buildAdjacentLinesChunk(messages: ReadonlyArray<Record<string, unknown>>): Uint8Array {
  return Buffer.from(messages.map((m) => `${JSON.stringify(m)}\n`).join(""), "utf8")
}

/**
 * Inserts invalid UTF-8, malformed JSON, and invalid JSON-RPC envelopes between valid frames.
 */
export function buildInvalidMiddleFramesChunk(validBefore: Record<string, unknown>, validAfter: Record<string, unknown>): Uint8Array {
  const part1 = encodeNdjsonLine(validBefore)
  const invalidUtf8 = Buffer.from([0xff, 0xfe, 0xfd, 0x0a])
  const malformedJson = Buffer.from("{bad json}\n", "utf8")
  const invalidEnvelope = Buffer.from("[]\n", "utf8")
  const part2 = encodeNdjsonLine(validAfter)
  return Buffer.concat([part1, invalidUtf8, malformedJson, invalidEnvelope, part2])
}

/**
 * Generates a truncated frame at EOF (no trailing LF).
 */
export function buildTruncatedEofChunk(prefixValid?: Record<string, unknown>): Uint8Array {
  const partial = Buffer.from('{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"', "utf8")
  if (!prefixValid) {
    return partial
  }
  return Buffer.concat([encodeNdjsonLine(prefixValid), partial])
}

/**
 * Generates a valid JSON-RPC session/update frame whose serialized payload (excluding LF)
 * is exactly `targetPayloadBytes` bytes.
 */
export function buildExactSizeUpdateFrame(sessionId: string, targetPayloadBytes: number): Uint8Array {
  const prefix = `{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"${sessionId}","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"`
  const suffix = `"}}}}`
  const overhead = Buffer.byteLength(prefix, "utf8") + Buffer.byteLength(suffix, "utf8")
  if (targetPayloadBytes < overhead) {
    throw new Error(`targetPayloadBytes (${targetPayloadBytes}) must be >= ${overhead}`)
  }
  const fillLen = targetPayloadBytes - overhead
  const buf = Buffer.allocUnsafe(targetPayloadBytes + 1)
  Buffer.from(prefix, "utf8").copy(buf, 0)
  buf.fill(0x61, Buffer.byteLength(prefix, "utf8"), Buffer.byteLength(prefix, "utf8") + fillLen)
  Buffer.from(suffix, "utf8").copy(buf, Buffer.byteLength(prefix, "utf8") + fillLen)
  buf[targetPayloadBytes] = 0x0a
  return buf
}

export function buildExactBoundaryFrame(sessionId: string): Uint8Array {
  return buildExactSizeUpdateFrame(sessionId, MAX_FRAME_BYTES)
}

export function buildExcessBoundaryFrame(sessionId: string): Uint8Array {
  return buildExactSizeUpdateFrame(sessionId, MAX_FRAME_BYTES + 1)
}

/**
 * Generates an unterminated chunk exceeding MAX_FRAME_BYTES (16 MiB + 1) with zero LF.
 */
export function buildUnterminatedExcessChunk(): Uint8Array {
  const buf = Buffer.alloc(MAX_FRAME_BYTES + 1, 0x20)
  return buf
}

/**
 * Generates N ordered replay updates (matching Freehand test_load_replays_a_history_longer_than_the_output_queue).
 */
export function buildOrderedReplayChunks(sessionId: string, count: number, textSize = 32): ReadonlyArray<Uint8Array> {
  const pad = "x".repeat(Math.max(1, textSize))
  const chunks: Array<Uint8Array> = []
  for (let i = 0; i < count; i++) {
    chunks.push(
      encodeNdjsonLine({
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId,
          update: {
            sessionUpdate: i % 2 === 0 ? "user_message_chunk" : "agent_message_chunk",
            content: { type: "text", text: `msg-${i}-${pad}` },
          },
        },
      }),
    )
  }
  return chunks
}
