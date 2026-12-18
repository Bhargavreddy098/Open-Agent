import { afterEach, describe, expect, test } from "bun:test"
import { createHash } from "node:crypto"
import { execFileSync } from "node:child_process"
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { PassThrough } from "node:stream"
import {
  FreehandAcpClient,
  FreehandAcpError,
  MAX_FRAME_BYTES,
  startWorker,
  type InstallationManifestV1,
  type OrderedSessionUpdate,
  type WorkerConfigInput,
} from "../../src/harness/freehand/index.ts"
import { DeterministicClock, ResourceTracker } from "../fixtures/freehand.ts"
import {
  buildAdjacentLinesChunk,
  buildEveryByteSplitVector,
  buildExactBoundaryFrame,
  buildExcessBoundaryFrame,
  buildInvalidMiddleFramesChunk,
  buildOrderedReplayChunks,
  buildTruncatedEofChunk,
  buildUnterminatedExcessChunk,
  encodeNdjsonLine,
} from "../fixtures/freehand-acp.ts"

const REPO_ROOT = resolve(import.meta.dir, "../../../..")

function sha256Hex(data: string | Buffer): string {
  return createHash("sha256").update(data).digest("hex")
}

interface TestPeerPipe {
  readonly stdinToPeer: PassThrough
  readonly stdoutFromPeer: PassThrough
  readonly client: FreehandAcpClient
  readonly clock: DeterministicClock
  readonly received: Array<Record<string, unknown>>
  readonly outOfBandAborts: Array<string>
  sendToClient: (chunk: Uint8Array | string) => void
  endStdout: () => void
}

function createTestPeer(options?: {
  readonly handshakeOnly?: boolean
  readonly onSavedRouteVerify?: (sessionId: string, cwd: string) => Promise<void> | void
  readonly onTerminalFault?: (err: FreehandAcpError) => void
  readonly highWaterCapture?: Array<{ readonly count: number; readonly bytes: number }>
  readonly blockStdinDrain?: boolean
}): TestPeerPipe {
  const clock = new DeterministicClock()
  const stdinToPeer = new PassThrough({
    highWaterMark: options?.blockStdinDrain ? 16 : 64 * 1024,
  })
  const stdoutFromPeer = new PassThrough()
  const received: Array<Record<string, unknown>> = []
  const outOfBandAborts: Array<string> = []

  if (!options?.blockStdinDrain) {
    let lineBuf = ""
    stdinToPeer.on("data", (chunk: Buffer | string) => {
      lineBuf += typeof chunk === "string" ? chunk : chunk.toString("utf8")
      let nl = lineBuf.indexOf("\n")
      while (nl >= 0) {
        const line = lineBuf.slice(0, nl)
        lineBuf = lineBuf.slice(nl + 1)
        nl = lineBuf.indexOf("\n")
        if (line.trim().length > 0) {
          received.push(JSON.parse(line) as Record<string, unknown>)
        }
      }
    })
  }

  const client = new FreehandAcpClient({
    generation: "gen-acp-test-1",
    stdin: stdinToPeer,
    stdout: stdoutFromPeer,
    clock,
    handshakeOnly: options?.handshakeOnly ?? false,
    onOutOfBandAbort: (sid) => outOfBandAborts.push(sid),
    ...(options?.onSavedRouteVerify ? { onSavedRouteVerify: options.onSavedRouteVerify } : {}),
    ...(options?.onTerminalFault ? { onTerminalFault: options.onTerminalFault } : {}),
    ...(options?.highWaterCapture
      ? { notificationHighWater: (stats) => options.highWaterCapture?.push(stats) }
      : {}),
  })

  return {
    stdinToPeer,
    stdoutFromPeer,
    client,
    clock,
    received,
    outOfBandAborts,
    sendToClient: (chunk) => {
      stdoutFromPeer.write(chunk)
    },
    endStdout: () => {
      stdoutFromPeer.end()
    },
  }
}

async function initializePeer(peer: TestPeerPipe): Promise<void> {
  const p = peer.client.initialize(15_000)
  await Promise.resolve()
  const req = peer.received.find((r) => r.method === "initialize")!
  peer.sendToClient(
    encodeNdjsonLine({
      jsonrpc: "2.0",
      id: req.id,
      result: {
        protocolVersion: 1,
        agentInfo: { name: "freehand", version: "0.1.5" },
        agentCapabilities: { loadSession: true },
      },
    }),
  )
  await p
}

const trackers: Array<ResourceTracker> = []

afterEach(async () => {
  while (trackers.length > 0) {
    const t = trackers.pop()
    if (t) await t.disposeAll()
  }
})

describe("A · Freehand ACP v1 transport contract (014 US2)", () => {
  test("decodes byte-by-byte split UTF-8, adjacent frames, and recovers across invalid middle frames", async () => {
    const peer = createTestPeer()
    await initializePeer(peer)

    const newPromise = peer.client.sessionNew({ cwd: "/tmp/work" })
    await Promise.resolve()
    const newReq = peer.received.find((r) => r.method === "session/new")!
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: newReq.id, result: { sessionId: "sess-utf8" } }))
    await newPromise

    const seen: Array<OrderedSessionUpdate> = []
    const unsub = peer.client.subscribeUpdates("sess-utf8", (u) => {
      seen.push(u)
    })

    const split = buildEveryByteSplitVector()
    for (const byteChunk of split.chunks) {
      peer.sendToClient(byteChunk)
    }

    const adjacent = buildAdjacentLinesChunk([
      {
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "sess-utf8",
          update: { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "thinking" } },
        },
      },
      {
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "sess-utf8",
          update: {
            sessionUpdate: "user_message_chunk",
            content: { type: "image", mimeType: "image/png", data: "AA==" },
          },
        },
      },
    ])
    peer.sendToClient(adjacent)

    const withInvalid = buildInvalidMiddleFramesChunk(
      {
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "sess-utf8",
          update: {
            sessionUpdate: "tool_call",
            toolCallId: "tc-1",
            title: "Run check",
            kind: "execute",
            status: "in_progress",
            rawInput: { command: "rm -rf /should-never-run" },
          },
        },
      },
      {
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "sess-utf8",
          update: {
            sessionUpdate: "tool_call_update",
            toolCallId: "tc-1",
            status: "completed",
            content: [{ type: "content", content: { type: "text", text: "cumulative output" } }],
          },
        },
      },
    )
    peer.sendToClient(withInvalid)

    await new Promise((r) => setTimeout(r, 10))
    expect(seen.length).toBe(5)
    expect(seen[0]?.snapshot).toEqual({
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: split.expectedText },
    })
    expect(seen[1]?.sessionUpdate).toBe("agent_thought_chunk")
    expect(seen[2]?.sessionUpdate).toBe("user_message_chunk")
    expect(seen[3]?.sessionUpdate).toBe("tool_call")
    expect(seen[4]?.sessionUpdate).toBe("tool_call_update")
    expect(seen.map((u) => u.ordinal)).toEqual([1, 2, 3, 4, 5])
    expect(peer.client.decodeCounters.invalidUtf8).toBe(1)
    expect(peer.client.decodeCounters.malformedJson).toBe(1)
    expect(peer.client.decodeCounters.invalidEnvelope).toBe(1)
    expect(peer.client.getToolSnapshot("sess-utf8", "tc-1")).toEqual({
      toolCallId: "tc-1",
      status: "completed",
      text: "cumulative output",
    })

    unsub()
    peer.sendToClient(
      encodeNdjsonLine({
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "sess-utf8",
          update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "after unsub" } },
        },
      }),
    )
    await new Promise((r) => setTimeout(r, 10))
    expect(seen.length).toBe(5)
    peer.client.dispose()
  })

  test("handles pre-reply replay on session/load, cumulative tool snapshot replacement, and invalid saved routes", async () => {
    const routeCheckCalls: Array<string> = []
    const peer = createTestPeer({
      onSavedRouteVerify: async (sid, cwd) => {
        routeCheckCalls.push(`${sid}:${cwd}`)
        if (sid === "tampered-session") {
          throw new FreehandAcpError("MODE_VIOLATION", "Tampered saved route rejected")
        }
      },
    })
    await initializePeer(peer)

    await expect(peer.client.sessionLoad({ sessionId: "tampered-session", cwd: "/tmp/work" })).rejects.toMatchObject({
      category: "MODE_VIOLATION",
    })
    expect(peer.received.some((r) => r.method === "session/load")).toBe(false)

    const replayed: Array<OrderedSessionUpdate> = []
    peer.client.subscribeUpdates("sess-reload", (u) => {
      replayed.push(u)
    })

    const loadPromise = peer.client.sessionLoad({ sessionId: "sess-reload", cwd: "/tmp/work" })
    await Promise.resolve()
    const loadReq = peer.received.find((r) => r.method === "session/load")!
    expect(routeCheckCalls).toContain("sess-reload:/tmp/work")

    // Replay arrives BEFORE session/load reply
    peer.sendToClient(
      encodeNdjsonLine({
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "sess-reload",
          update: { sessionUpdate: "user_message_chunk", content: { type: "text", text: "replayed question" } },
        },
      }),
    )
    peer.sendToClient(
      encodeNdjsonLine({
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "sess-reload",
          update: {
            sessionUpdate: "tool_call",
            toolCallId: "tc-r",
            title: "bash",
            kind: "execute",
            status: "in_progress",
            rawInput: { command: "echo 1" },
          },
        },
      }),
    )
    peer.sendToClient(
      encodeNdjsonLine({
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "sess-reload",
          update: {
            sessionUpdate: "tool_call_update",
            toolCallId: "tc-r",
            status: "in_progress",
            content: [{ type: "content", content: { type: "text", text: "part1" } }],
          },
        },
      }),
    )
    peer.sendToClient(
      encodeNdjsonLine({
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: "sess-reload",
          update: {
            sessionUpdate: "tool_call_update",
            toolCallId: "tc-r",
            status: "completed",
            content: [{ type: "content", content: { type: "text", text: "part1\npart2" } }],
          },
        },
      }),
    )
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: loadReq.id, result: {} }))

    await loadPromise
    await new Promise((r) => setTimeout(r, 10))
    expect(replayed.length).toBe(4)
    expect(replayed.map((u) => u.ordinal)).toEqual([1, 2, 3, 4])
    expect(peer.client.getToolSnapshot("sess-reload", "tc-r")).toEqual({
      toolCallId: "tc-r",
      status: "completed",
      text: "part1\npart2",
    })
    peer.client.dispose()
  })

  test("delivers 1,000 interleaved updates across two sessions in exact order, settles reverse replies once, and drops duplicate/unknown IDs", async () => {
    const peer = createTestPeer()
    await initializePeer(peer)

    const pNew1 = peer.client.sessionNew({ cwd: "/tmp/s1" })
    const pNew2 = peer.client.sessionNew({ cwd: "/tmp/s2" })
    await Promise.resolve()
    const newReqs = peer.received.filter((r) => r.method === "session/new")
    // Reply in reverse order
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: newReqs[1]!.id, result: { sessionId: "sess-two" } }))
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: newReqs[0]!.id, result: { sessionId: "sess-one" } }))
    expect((await pNew1).sessionId).toBe("sess-one")
    expect((await pNew2).sessionId).toBe("sess-two")

    const updatesOne: Array<OrderedSessionUpdate> = []
    const updatesTwo: Array<OrderedSessionUpdate> = []
    peer.client.subscribeUpdates("sess-one", (u) => {
      updatesOne.push(u)
    })
    peer.client.subscribeUpdates("sess-two", (u) => {
      updatesTwo.push(u)
    })

    const p1 = peer.client.sessionPrompt({ sessionId: "sess-one", prompt: [{ type: "text", text: "one" }] })
    const p2 = peer.client.sessionPrompt({ sessionId: "sess-two", prompt: [{ type: "text", text: "two" }] })
    await Promise.resolve()
    const promptReqs = peer.received.filter((r) => r.method === "session/prompt")

    for (let i = 0; i < 500; i++) {
      peer.sendToClient(
        encodeNdjsonLine({
          jsonrpc: "2.0",
          method: "session/update",
          params: {
            sessionId: "sess-one",
            update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `1:${i}` } },
          },
        }),
      )
      peer.sendToClient(
        encodeNdjsonLine({
          jsonrpc: "2.0",
          method: "session/update",
          params: {
            sessionId: "sess-two",
            update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `2:${i}` } },
          },
        }),
      )
    }

    // Reverse prompt replies + duplicate + unknown IDs
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: 999999, result: { stopReason: "end_turn" } }))
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: promptReqs[1]!.id, result: { stopReason: "end_turn" } }))
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: promptReqs[1]!.id, result: { stopReason: "refusal" } }))
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: promptReqs[0]!.id, result: { stopReason: "end_turn" } }))

    expect(await p1).toEqual({ stopReason: "end_turn" })
    expect(await p2).toEqual({ stopReason: "end_turn" })
    await new Promise((r) => setTimeout(r, 20))

    expect(updatesOne.length).toBe(500)
    expect(updatesTwo.length).toBe(500)
    expect(updatesOne.every((u, idx) => u.ordinal === idx + 1 && u.snapshot.sessionUpdate === "agent_message_chunk" && u.snapshot.content.type === "text" && u.snapshot.content.text === `1:${idx}`)).toBe(true)
    expect(updatesTwo.every((u, idx) => u.ordinal === idx + 1 && u.snapshot.sessionUpdate === "agent_message_chunk" && u.snapshot.content.type === "text" && u.snapshot.content.text === `2:${idx}`)).toBe(true)
    expect(peer.client.decodeCounters.unknownReplies).toBe(1)
    expect(peer.client.decodeCounters.duplicateReplies).toBe(1)
    peer.client.dispose()
  })

  test("enforces exact 16 MiB frame limit, rejects 16 MiB + 1, unterminated excess, and truncated EOF", async () => {
    const peerExact = createTestPeer()
    await initializePeer(peerExact)
    const pNew = peerExact.client.sessionNew({ cwd: "/tmp/b" })
    await Promise.resolve()
    peerExact.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: peerExact.received[1]!.id, result: { sessionId: "sess-bound" } }))
    await pNew

    const exactUpdates: Array<OrderedSessionUpdate> = []
    peerExact.client.subscribeUpdates("sess-bound", (u) => {
      exactUpdates.push(u)
    })
    peerExact.sendToClient(buildExactBoundaryFrame("sess-bound"))
    await new Promise((r) => setTimeout(r, 20))
    expect(exactUpdates.length).toBe(1)
    expect(peerExact.client.isClosed).toBe(false)

    // Exact + 1 byte fails with FRAME_TOO_LARGE
    const excessFaults: Array<FreehandAcpError> = []
    const peerExcess = createTestPeer({ onTerminalFault: (e) => excessFaults.push(e) })
    await initializePeer(peerExcess)
    peerExcess.sendToClient(buildExcessBoundaryFrame("sess-bound"))
    expect(excessFaults[0]?.category).toBe("FRAME_TOO_LARGE")
    expect(peerExcess.client.isClosed).toBe(true)

    // Unterminated > 16 MiB fails immediately without LF
    const unterminatedFaults: Array<FreehandAcpError> = []
    const peerUnterminated = createTestPeer({ onTerminalFault: (e) => unterminatedFaults.push(e) })
    await initializePeer(peerUnterminated)
    peerUnterminated.sendToClient(buildUnterminatedExcessChunk())
    expect(unterminatedFaults[0]?.category).toBe("FRAME_TOO_LARGE")
    expect(Buffer.alloc(0).byteLength).toBeLessThan(MAX_FRAME_BYTES)

    // Truncated EOF rejects pending requests with DISCONNECTED
    const eofPeer = createTestPeer()
    await initializePeer(eofPeer)
    const pendingNew = eofPeer.client.sessionNew({ cwd: "/tmp/eof" })
    await Promise.resolve()
    eofPeer.sendToClient(buildTruncatedEofChunk())
    eofPeer.endStdout()
    await expect(pendingNew).rejects.toMatchObject({ category: "DISCONNECTED" })
  })

  test("handles pre-abort, quarantine drain, priority cancel under blocked notification queue, overload stall, and handshakeOnly prompt denial", async () => {
    const highWaters: Array<{ readonly count: number; readonly bytes: number }> = []
    const peer = createTestPeer({ highWaterCapture: highWaters })
    await initializePeer(peer)

    const pNew = peer.client.sessionNew({ cwd: "/tmp/cancel" })
    await Promise.resolve()
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: peer.received[1]!.id, result: { sessionId: "sess-c" } }))
    await pNew

    const preAborted = new AbortController()
    preAborted.abort()
    await expect(
      peer.client.sessionPrompt({ sessionId: "sess-c", prompt: [{ type: "text", text: "never sent" }] }, preAborted.signal),
    ).rejects.toMatchObject({ category: "CANCELLED" })
    expect(peer.received.some((r) => r.method === "session/prompt")).toBe(false)

    // Block notification consumer so notification queue reaches >= 128 entries
    let releaseConsumer!: () => void
    const consumerGate = new Promise<void>((res) => {
      releaseConsumer = res
    })
    const receivedWithSlowReader: Array<OrderedSessionUpdate> = []
    peer.client.subscribeUpdates("sess-c", async (u) => {
      receivedWithSlowReader.push(u)
      await consumerGate
    })

    const ac = new AbortController()
    const promptPromise = peer.client.sessionPrompt(
      { sessionId: "sess-c", prompt: [{ type: "text", text: "pressure test" }] },
      ac.signal,
    )
    await Promise.resolve()
    const promptReq = peer.received.find((r) => r.method === "session/prompt")!

    for (const chunk of buildOrderedReplayChunks("sess-c", 160, 64)) {
      peer.sendToClient(chunk)
    }
    await new Promise((r) => setTimeout(r, 15))
    expect(highWaters.some((h) => h.count >= 128)).toBe(true)

    // Priority cancellation fires synchronously via out-of-band abort even while notification consumer is blocked
    ac.abort()
    await expect(promptPromise).rejects.toMatchObject({ category: "CANCELLED" })
    expect(peer.outOfBandAborts).toEqual(["sess-c"])
    await Promise.resolve()
    expect(peer.received.some((r) => r.method === "session/cancel" && (r.params as { sessionId?: string }).sessionId === "sess-c")).toBe(true)

    // Session is quarantined while draining; late reply clears drain without resurrecting prompt
    await expect(
      peer.client.sessionPrompt({ sessionId: "sess-c", prompt: [{ type: "text", text: "while draining" }] }),
    ).rejects.toMatchObject({ category: "STATE_CONFLICT" })

    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: promptReq.id, result: { stopReason: "cancelled" } }))
    releaseConsumer()
    await new Promise((r) => setTimeout(r, 20))
    expect(peer.client.sessionStates.get("sess-c")?.phase).toBe("idle")

    // Now test 4s stall termination when consumer stays blocked at >= 128 entries
    const stalledFaults: Array<FreehandAcpError> = []
    const stallPeer = createTestPeer({ onTerminalFault: (e) => stalledFaults.push(e) })
    await initializePeer(stallPeer)
    const pNewStall = stallPeer.client.sessionNew({ cwd: "/tmp/stall" })
    await Promise.resolve()
    stallPeer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: stallPeer.received[1]!.id, result: { sessionId: "sess-stall" } }))
    await pNewStall
    stallPeer.client.subscribeUpdates("sess-stall", () => new Promise<void>(() => undefined))
    for (const chunk of buildOrderedReplayChunks("sess-stall", 140, 64)) {
      stallPeer.sendToClient(chunk)
    }
    await new Promise((r) => setTimeout(r, 10))
    stallPeer.clock.advance(4_001)
    expect(stalledFaults[0]?.category).toBe("OVERLOAD")

    // handshakeOnly rejects prompt locally
    const hsPeer = createTestPeer({ handshakeOnly: true })
    await initializePeer(hsPeer)
    const hsNew = hsPeer.client.sessionNew({ cwd: "/tmp/hs" })
    await Promise.resolve()
    hsPeer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: hsPeer.received[1]!.id, result: { sessionId: "sess-hs" } }))
    await hsNew
    await expect(
      hsPeer.client.sessionPrompt({ sessionId: "sess-hs", prompt: [{ type: "text", text: "blocked" }] }),
    ).rejects.toMatchObject({ category: "MODE_VIOLATION" })
    hsPeer.client.dispose()
  })
})

const wslOptInTest = process.env.OPENAGENT_TEST_FREEHAND_WSL === "1" ? test : test.skip
wslOptInTest(
  "A WSL2 local session",
  async () => {
    const testRoot = mkdtempSync(join(tmpdir(), "openagent-014-a-wsl-"))
    const tracker = new ResourceTracker()
    tracker.trackTempDir(testRoot)
    trackers.push(tracker)

    const uidOut = execFileSync("C:\\Windows\\System32\\wsl.exe", ["-d", "Ubuntu", "--exec", "/usr/bin/id", "-u"], {
      encoding: "utf8",
      windowsHide: true,
    }).trim()
    if (uidOut === "0") {
      throw new Error("Opt-in A WSL2 local session requires a non-root WSL2 Ubuntu user (got uid=0)")
    }
    const whoamiOut = execFileSync("C:\\Windows\\System32\\wsl.exe", ["-d", "Ubuntu", "--exec", "/usr/bin/id", "-un"], {
      encoding: "utf8",
      windowsHide: true,
    }).trim()

    const linuxBase = execFileSync(
      "C:\\Windows\\System32\\wsl.exe",
      ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", "mktemp -d /tmp/openagent-014-a-XXXXXX"],
      { encoding: "utf8", windowsHide: true },
    ).trim()
    const linuxCwd = `${linuxBase}/cwd`
    const linuxData = `${linuxBase}/data`
    execFileSync(
      "C:\\Windows\\System32\\wsl.exe",
      ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", `mkdir -p '${linuxCwd}' '${linuxData}' && chmod 700 '${linuxData}'`],
      { windowsHide: true },
    )
    tracker.register({
      kind: "tempDir",
      label: linuxBase,
      release: () => {
        execFileSync(
          "C:\\Windows\\System32\\wsl.exe",
          ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", `rm -rf '${linuxBase}'`],
          { windowsHide: true, stdio: "ignore" },
        )
      },
    })

    const workerPyPath = join(REPO_ROOT, "integrations", "freehand", "worker.py")
    const lockTxtPath = join(REPO_ROOT, "integrations", "freehand", "requirements.lock.txt")
    const leasePs1Path = join(REPO_ROOT, "integrations", "freehand", "worker_lease.ps1")
    const manifestPath = join(testRoot, "manifest.v1.json")
    const wslWorkerPy = `/mnt/c/${workerPyPath.slice(3).replaceAll("\\", "/")}`
    const wslLockTxt = `/mnt/c/${lockTxtPath.slice(3).replaceAll("\\", "/")}`
    const pyBin = execFileSync(
      "C:\\Windows\\System32\\wsl.exe",
      ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", "readlink -f ~/freehand-venv/bin/python"],
      { encoding: "utf8", windowsHide: true },
    ).trim()
    const fhBin = execFileSync(
      "C:\\Windows\\System32\\wsl.exe",
      ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", "readlink -f ~/freehand-venv/bin/freehand"],
      { encoding: "utf8", windowsHide: true },
    ).trim()
    const wslSha = (p: string): string =>
      execFileSync("C:\\Windows\\System32\\wsl.exe", ["-d", "Ubuntu", "--exec", "/usr/bin/sha256sum", p], {
        encoding: "utf8",
        windowsHide: true,
      }).trim().split(/\s+/)[0] ?? ""

    const manifest: InstallationManifestV1 = {
      schemaVersion: 1,
      upstreamCommit: "67a968330f376e5b3791e2778caf27cd908c5781",
      freehandVersion: "0.1.5",
      workerSha256: sha256Hex(readFileSync(workerPyPath)),
      requirementsSha256: sha256Hex(readFileSync(lockTxtPath)),
      executables: {
        wsl: { path: "C:\\Windows\\System32\\wsl.exe", sha256: sha256Hex(readFileSync("C:\\Windows\\System32\\wsl.exe")) },
        taskkill: { path: "C:\\Windows\\System32\\taskkill.exe", sha256: sha256Hex(readFileSync("C:\\Windows\\System32\\taskkill.exe")) },
        leaseInterpreter: {
          path: "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
          sha256: sha256Hex(readFileSync("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe")),
        },
        linuxInterpreter: { path: pyBin, sha256: wslSha(pyBin) },
        freehandEntry: { path: fhBin, sha256: wslSha(fhBin) },
      },
      files: {
        [leasePs1Path]: sha256Hex(readFileSync(leasePs1Path)),
        [wslWorkerPy]: sha256Hex(readFileSync(workerPyPath)),
        [wslLockTxt]: sha256Hex(readFileSync(lockTxtPath)),
      },
    }
    const manifestRaw = JSON.stringify(manifest, null, 2)
    writeFileSync(manifestPath, manifestRaw, "utf8")

    const config: WorkerConfigInput = {
      manifestPath,
      trustedManifestPinSha256: sha256Hex(manifestRaw),
      distro: "Ubuntu",
      user: whoamiOut,
      dataRoot: { windows: join(testRoot, "win-data"), linux: linuxData },
      homeId: "wsl-a-home",
      cwd: linuxCwd,
      connectionId: null,
      pinnedModel: null,
      handshakeOnly: true,
    }

    const w = await startWorker(config)
    const { sessionId } = await w.sessionNew({ cwd: linuxCwd })
    expect(await w.sessionLoad({ sessionId, cwd: linuxCwd })).toEqual({})
    await expect(
      w.sessionPrompt({ sessionId, prompt: [{ type: "text", text: "denied in handshakeOnly" }] }),
    ).rejects.toMatchObject({ category: "MODE_VIOLATION" })
    const out = await w.stop()
    expect(out.status).toBe("stopped")
  },
  120_000,
)

describe("B · OpenAgent session extension RPCs (019)", () => {
  test("sends configure, steer, queue edit and withdraw over the existing ACP transport", async () => {
    const peer = createTestPeer()
    await initializePeer(peer)
    const newPromise = peer.client.sessionNew({ cwd: "/tmp/ext" })
    await Promise.resolve()
    const newReq = peer.received.find((r) => r.method === "session/new")!
    peer.sendToClient(encodeNdjsonLine({ jsonrpc: "2.0", id: newReq.id, result: { sessionId: "sess-ext" } }))
    await newPromise

    const configurePromise = peer.client.sessionConfigure({
      sessionId: "sess-ext",
      reasoningEffort: "high",
      maxOutputTokens: 2048,
      serviceTier: "priority",
      modelOptions: { temperature: 0.2 },
    })
    await Promise.resolve()
    const configureReq = peer.received.find((r) => r.method === "openagent/session/configure")!
    expect(configureReq.params).toEqual({
      sessionId: "sess-ext",
      reasoningEffort: "high",
      maxOutputTokens: 2048,
      serviceTier: "priority",
      modelOptions: { temperature: 0.2 },
    })
    peer.sendToClient(encodeNdjsonLine({
      jsonrpc: "2.0",
      id: configureReq.id,
      result: { model: "pinned-model", applied: { reasoningEffort: "high" } },
    }))
    expect(await configurePromise).toEqual({
      model: "pinned-model",
      applied: { reasoningEffort: "high" },
    })

    await expect(
      peer.client.sessionSteer({ sessionId: "sess-ext", text: "idle steer" }),
    ).rejects.toMatchObject({ category: "STATE_CONFLICT" })

    const promptPromise = peer.client.sessionPrompt({
      sessionId: "sess-ext",
      prompt: [{ type: "text", text: "start turn" }],
    })
    await Promise.resolve()
    const promptReq = peer.received.find((r) => r.method === "session/prompt")!

    const steerPromise = peer.client.sessionSteer({ sessionId: "sess-ext", text: "focus on tests" })
    await Promise.resolve()
    const steerReq = peer.received.find((r) => r.method === "openagent/session/steer")!
    expect(steerReq.params).toEqual({ sessionId: "sess-ext", text: "focus on tests", mode: "steer" })
    peer.sendToClient(encodeNdjsonLine({
      jsonrpc: "2.0",
      id: steerReq.id,
      result: { status: "queued", mode: "steer" },
    }))
    expect(await steerPromise).toEqual({ status: "queued", mode: "steer" })

    const editPromise = peer.client.sessionQueueEdit({
      sessionId: "sess-ext",
      queueId: "q-1",
      text: "edited follow-up",
    })
    await Promise.resolve()
    const editReq = peer.received.find((r) => r.method === "openagent/session/queue_edit")!
    expect(editReq.params).toEqual({ sessionId: "sess-ext", queueId: "q-1", text: "edited follow-up" })
    peer.sendToClient(encodeNdjsonLine({
      jsonrpc: "2.0",
      id: editReq.id,
      result: { status: "queued", queueId: "q-2" },
    }))
    expect(await editPromise).toEqual({ status: "queued", queueId: "q-2" })

    const withdrawPromise = peer.client.sessionQueueWithdraw({ sessionId: "sess-ext", queueId: "q-2" })
    await Promise.resolve()
    const withdrawReq = peer.received.find((r) => r.method === "openagent/session/queue_withdraw")!
    expect(withdrawReq.params).toEqual({ sessionId: "sess-ext", queueId: "q-2" })
    peer.sendToClient(encodeNdjsonLine({
      jsonrpc: "2.0",
      id: withdrawReq.id,
      result: { withdrawn: true },
    }))
    expect(await withdrawPromise).toEqual({ withdrawn: true })

    peer.sendToClient(encodeNdjsonLine({
      jsonrpc: "2.0",
      id: promptReq.id,
      result: { stopReason: "end_turn" },
    }))
    expect(await promptPromise).toEqual({ stopReason: "end_turn" })

    const imagePrompt = peer.client.sessionPrompt({
      sessionId: "sess-ext",
      prompt: [
        { type: "image", mimeType: "image/png", data: "iVBORw0KGgo=" },
        { type: "text", text: "describe" },
      ],
    })
    await Promise.resolve()
    const imageReq = peer.received.filter((r) => r.method === "session/prompt")[1]!
    expect(imageReq.params).toMatchObject({
      sessionId: "sess-ext",
      prompt: [
        { type: "image", mimeType: "image/png", data: "iVBORw0KGgo=" },
        { type: "text", text: "describe" },
      ],
    })
    peer.sendToClient(encodeNdjsonLine({
      jsonrpc: "2.0",
      id: imageReq.id,
      result: { stopReason: "end_turn" },
    }))
    expect(await imagePrompt).toEqual({ stopReason: "end_turn" })

    await expect(
      peer.client.sessionPrompt({ sessionId: "sess-ext", prompt: [{ type: "text", text: "   " }] }),
    ).rejects.toMatchObject({ category: "RPC_ERROR" })
    peer.client.dispose()
  })
})
