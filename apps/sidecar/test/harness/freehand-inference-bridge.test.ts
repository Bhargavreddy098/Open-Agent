import { afterEach, describe, expect, test } from "bun:test"
import { createHash } from "node:crypto"
import { execFileSync } from "node:child_process"
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { PassThrough } from "node:stream"
import { Secret } from "@openagent/ai"
import { validateTrustedInferenceUrl } from "../../src/agent/model.ts"
import { createSidecarApp } from "../../src/server.ts"
import {
  FreehandAcpClient,
  GRANT_TTL_MS,
  MAX_RELAY_RECORD_BYTES,
  RELAY_PROTOCOL_VERSION,
  TURN_RETRY_WATCHDOG_MS,
  computeMicroUsdCost,
  createInferenceBridge,
  createRunLedger,
  encodeRelayRecord,
  freezePricingAndLimitsSnapshot,
  markAttemptDispatched,
  markAttemptUncertain,
  reconcileAttemptUsage,
  reserveRunAttempt,
  startHostRelayAdapter,
  startWorker,
  validateChatUsage,
  type InstallationManifestV1,
  type ModelPricingAndLimitsSnapshot,
  type OrderedSessionUpdate,
  type RelayProcessHandle,
  type WorkerConfigInput,
} from "../../src/harness/freehand/index.ts"
import {
  DeterministicClock,
  ResourceTracker,
  SYNTHETIC_ALT_SESSION_SECRET,
  SYNTHETIC_HOST_SESSION_SECRET,
  SYNTHETIC_MANAGEMENT_TOKEN,
  SYNTHETIC_PROVIDER_SECRETS,
  assertSyntheticCredential,
  findLeakedSentinels,
} from "../fixtures/freehand.ts"
import { encodeNdjsonLine } from "../fixtures/freehand-acp.ts"
import { runPinnedWorkerGuardProbe, startMockBifrostServer } from "../fixtures/freehand-bifrost.ts"
import relayGolden from "../fixtures/freehand-relay.json" with { type: "json" }

const REPO_ROOT = resolve(import.meta.dir, "../../../..")

function sha256Hex(data: string | Buffer): string {
  return createHash("sha256").update(data).digest("hex")
}

function makeSnapshot(overrides?: Partial<ModelPricingAndLimitsSnapshot>): ModelPricingAndLimitsSnapshot {
  return {
    pricingVersion: "2026-12-14-v1",
    providerId: "openai",
    pinnedModel: "gpt-6.1-sol",
    contextWindow: 4_000,
    maxOutputTokens: 1_000,
    inputRate: 2_000_000,
    outputRate: 10_000_000,
    ...overrides,
  }
}

function makeValidChatBody(model = "gpt-6.1-sol", extra?: Record<string, unknown>): string {
  return JSON.stringify({
    model,
    stream: true,
    messages: [{ role: "user", content: "Hello" }],
    ...extra,
  })
}

const trackers: Array<ResourceTracker> = []

afterEach(async () => {
  while (trackers.length > 0) {
    const t = trackers.pop()
    if (t) await t.disposeAll()
  }
})

describe("B · Inference bridge, dual auth, relay v1, and RunLedger (014 US3)", () => {
  test("repins a model mid-run, rotates the grant, updates the snapshot and rejects the old model", async () => {
    const tracker = new ResourceTracker()
    trackers.push(tracker)
    const mock = startMockBifrostServer()
    tracker.register({ kind: "server", label: "mock-bifrost-repin", release: () => mock.close() })
    const credentialModels: Array<string> = []
    const bridge = createInferenceBridge({
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      trustedBifrostBaseUrl: mock.baseUrl,
      resolveCredential: async (_connectionId, model) => {
        credentialModels.push(model)
        return { providerId: "openai", apiKey: Secret.make("openai") }
      },
      snapshot: makeSnapshot(),
      ceilings: { requests: 10, tokens: 100_000, cost: 1_000_000 },
      connectionId: "conn-repin",
      pinnedModel: "gpt-6.1-sol",
      generation: "gen-repin",
      runId: "run-repin",
    })
    tracker.register({ kind: "server", label: "bridge-repin", release: () => bridge.close() })
    bridge.activateRun("run-repin")
    const oldToken = bridge.grant.bearerToken
    const post = (token: string, model: string) => fetch(`${bridge.url}/chat/completions`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
        Authorization: `Bearer ${token}`,
      },
      body: makeValidChatBody(model),
    })
    expect((await post(oldToken, "gpt-6.1-sol")).status).toBe(200)

    const newToken = bridge.repinModel({
      pinnedModel: "gpt-6.2-sol",
      snapshot: makeSnapshot({ pinnedModel: "gpt-6.2-sol", inputRate: 3_000_000, outputRate: 12_000_000 }),
    })
    expect(newToken).not.toBe(oldToken)
    expect(bridge.grant.pinnedModel).toBe("gpt-6.2-sol")
    expect(bridge.grant.bearerToken).toBe(newToken)
    expect(bridge.ledger.snapshot.pinnedModel).toBe("gpt-6.2-sol")
    expect(bridge.ledger.snapshot.inputRate).toBe(3_000_000)

    const oldTokenResponse = await post(oldToken, "gpt-6.2-sol")
    expect(oldTokenResponse.status).toBe(401)
    expect(await oldTokenResponse.json()).toMatchObject({ error: { code: "AUTH_INVALID" } })
    const oldModelResponse = await post(newToken, "gpt-6.1-sol")
    expect(oldModelResponse.status).toBe(403)
    expect(await oldModelResponse.json()).toMatchObject({ error: { code: "ROUTE_FORBIDDEN" } })
    const repinned = await post(newToken, "gpt-6.2-sol")
    expect(repinned.status).toBe(200)
    await repinned.text()
    expect(mock.requests.at(-1)?.bodyJson?.model).toBe("openai/gpt-6.2-sol")
    expect(credentialModels).toEqual(["gpt-6.1-sol", "gpt-6.2-sol"])

    expect(() => bridge.repinModel({
      pinnedModel: "gpt-6.2-sol",
      snapshot: makeSnapshot({ providerId: "other-provider", pinnedModel: "gpt-6.2-sol" }),
    })).toThrow()
  })


  test("validates trusted inference URLs and rejects disallowed origins and poisoned global BIFROST_VIRTUAL_KEY", async () => {
    expect(validateTrustedInferenceUrl("http://127.0.0.1:4010/")).toBe("http://127.0.0.1:4010")
    expect(validateTrustedInferenceUrl("https://gateway.example.internal/v1")).toBe("https://gateway.example.internal/v1")
    expect(() => validateTrustedInferenceUrl("http://example.com/v1")).toThrow()
    expect(() => validateTrustedInferenceUrl("https://user:pass@127.0.0.1:4010/v1")).toThrow()
    expect(() => validateTrustedInferenceUrl("https://127.0.0.1:4010/v1?x=1")).toThrow()

    const prevGlobal = process.env.BIFROST_VIRTUAL_KEY
    process.env.BIFROST_VIRTUAL_KEY = SYNTHETIC_PROVIDER_SECRETS.poisonedGlobalKey
    const tracker = new ResourceTracker()
    trackers.push(tracker)

    try {
      const mock = startMockBifrostServer()
      tracker.register({ kind: "server", label: "mock-bifrost", release: () => mock.close() })

      const bridge = createInferenceBridge({
        hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
        trustedBifrostBaseUrl: mock.baseUrl,
        resolveCredential: async () => ({
          providerId: "openai",
          apiKey: Secret.make(assertSyntheticCredential(SYNTHETIC_PROVIDER_SECRETS.openai, "openai")),
        }),
        snapshot: makeSnapshot(),
        ceilings: { requests: 5, tokens: 100_000, cost: 1_000_000 },
        connectionId: "conn-openai-1",
        pinnedModel: "gpt-6.1-sol",
        generation: "gen-b-1",
        runId: "run-b-1",
      })
      tracker.register({ kind: "server", label: "bridge", release: () => bridge.close() })
      bridge.activateRun("run-b-1")

      const resp = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
        },
        body: makeValidChatBody(),
      })
      expect(resp.status).toBe(200)
      const bodyText = await resp.text()
      expect(bodyText).toContain("[DONE]")
      expect(mock.requests[0]?.headers["x-bf-vk"]).toBe(SYNTHETIC_PROVIDER_SECRETS.openai)
      expect(mock.requests[0]?.headers["x-bf-vk"]).not.toBe(SYNTHETIC_PROVIDER_SECRETS.poisonedGlobalKey)
    } finally {
      if (prevGlobal === undefined) {
        delete process.env.BIFROST_VIRTUAL_KEY
      } else {
        process.env.BIFROST_VIRTUAL_KEY = prevGlobal
      }
    }
  })

  test("enforces four connection families, dual auth, management isolation, rotation, revocation, and zero secret leaks", async () => {
    const tracker = new ResourceTracker()
    trackers.push(tracker)
    const clock = new DeterministicClock()
    const mock = startMockBifrostServer()
    tracker.register({ kind: "server", label: "mock-bifrost", release: () => mock.close() })

    const families = [
      { connectionId: "conn-openai", providerId: "openai", model: "gpt-6.1-sol", secret: SYNTHETIC_PROVIDER_SECRETS.openai },
      { connectionId: "conn-anthropic", providerId: "anthropic", model: "claude-opus-5-5", secret: SYNTHETIC_PROVIDER_SECRETS.anthropic },
      { connectionId: "conn-gemini", providerId: "gemini", model: "gemini-4-hydrogen", secret: SYNTHETIC_PROVIDER_SECRETS.gemini },
      { connectionId: "conn-custom", providerId: "custom-gw", model: "my-custom-model", secret: SYNTHETIC_PROVIDER_SECRETS.custom },
    ] as const

    const sidecarApp = createSidecarApp({ token: SYNTHETIC_MANAGEMENT_TOKEN })

    for (const fam of families) {
      let currentSecret: string | null = assertSyntheticCredential(fam.secret, fam.providerId)
      let lookupCount = 0
      const bridge = createInferenceBridge({
        hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
        trustedBifrostBaseUrl: mock.baseUrl,
        resolveCredential: async () => {
          lookupCount++
          if (currentSecret === null) {
            throw new Error("Connection revoked")
          }
          return { providerId: fam.providerId, apiKey: Secret.make(currentSecret) }
        },
        snapshot: makeSnapshot({ providerId: fam.providerId, pinnedModel: fam.model }),
        ceilings: { requests: 10, tokens: 100_000, cost: 1_000_000 },
        connectionId: fam.connectionId,
        pinnedModel: fam.model,
        generation: `gen-${fam.providerId}`,
        runId: `run-${fam.providerId}`,
        clock,
      })
      const closeBridge = tracker.register({ kind: "server", label: `bridge-${fam.providerId}`, release: () => bridge.close() })
      bridge.activateRun(`run-${fam.providerId}`)

      const reqBefore = mock.requests.length

      // Management token rejected on bridge; Grant rejected on management app
      const mgmtOnBridge = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${SYNTHETIC_MANAGEMENT_TOKEN}`,
        },
        body: makeValidChatBody(fam.model),
      })
      expect(mgmtOnBridge.status).toBe(401)

      const grantOnMgmt = await sidecarApp(
        new Request("http://127.0.0.1/health", {
          headers: { Authorization: `Bearer ${bridge.grant.bearerToken}` },
        }),
      )
      expect(grantOnMgmt.status).toBe(401)

      // Either credential alone, swapped, forged, or malformed fails with zero lookup/upstream dispatch
      const sessionOnly = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: { "Content-Type": "application/json", "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET },
        body: makeValidChatBody(fam.model),
      })
      expect(sessionOnly.status).toBe(401)

      const grantOnly = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: { "Content-Type": "application/json", Authorization: `Bearer ${bridge.grant.bearerToken}` },
        body: makeValidChatBody(fam.model),
      })
      expect(grantOnly.status).toBe(401)

      const swapped = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": bridge.grant.bearerToken,
          Authorization: `Bearer ${SYNTHETIC_HOST_SESSION_SECRET}`,
        },
        body: makeValidChatBody(fam.model),
      })
      expect(swapped.status).toBe(401)

      const mgmtPath = await fetch(`${bridge.url}/v1/provider-connections`, {
        method: "GET",
        headers: {
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
        },
      })
      expect(mgmtPath.status).toBe(404)

      const routeOverride = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
        },
        body: makeValidChatBody(fam.model, { baseURL: "https://evil.invalid/v1" }),
      })
      expect(routeOverride.status).toBe(403)

      const wrongModel = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
        },
        body: makeValidChatBody("other-model"),
      })
      expect(wrongModel.status).toBe(403)

      expect(mock.requests.length).toBe(reqBefore)
      expect(lookupCount).toBe(0)

      // Valid request strips caller Authorization / x-bf-vk, rewrites model to providerId/pinnedModel
      const okResp = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
          "x-bf-vk": "caller-forged-vk",
          Cookie: "session=forged",
        },
        body: makeValidChatBody(fam.model),
      })
      expect(okResp.status).toBe(200)
      const okBody = await okResp.text()
      expect(okBody).toContain("[DONE]")

      const captured = mock.requests[mock.requests.length - 1]!
      expect(captured.bodyJson?.model).toBe(`${fam.providerId}/${fam.model}`)
      expect((captured.bodyJson?.stream_options as { include_usage?: boolean })?.include_usage).toBe(true)
      expect(captured.headers["x-bf-vk"]).toBe(fam.secret)
      expect(captured.headers.authorization).toBeUndefined()
      expect(captured.headers.cookie).toBeUndefined()
      expect(captured.headers["x-openagent-session"]).toBeUndefined()
      expect(findLeakedSentinels(okBody, [SYNTHETIC_HOST_SESSION_SECRET, fam.secret, SYNTHETIC_MANAGEMENT_TOKEN])).toEqual([])

      // Rotation applies on next turn
      currentSecret = assertSyntheticCredential(SYNTHETIC_PROVIDER_SECRETS.rotated, "rotated")
      const rotResp = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
        },
        body: makeValidChatBody(fam.model),
      })
      expect(rotResp.status).toBe(200)
      await rotResp.text()
      expect(mock.requests[mock.requests.length - 1]?.headers["x-bf-vk"]).toBe(SYNTHETIC_PROVIDER_SECRETS.rotated)

      // Revocation during lookup denies with 403 and zero upstream dispatch
      const beforeRevoke = mock.requests.length
      currentSecret = null
      const revResp = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
        },
        body: makeValidChatBody(fam.model),
      })
      expect(revResp.status).toBe(403)
      expect(mock.requests.length).toBe(beforeRevoke)

      // Expired grant fails
      clock.advance(GRANT_TTL_MS + 1)
      const expResp = await fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
        },
        body: makeValidChatBody(fam.model),
      })
      expect(expResp.status).toBe(403)
      await closeBridge()
    }
  })

  test("streams first fragment before release, preserves reasoning/tool/usage details, and aborts upstream on cancel", async () => {
    const tracker = new ResourceTracker()
    trackers.push(tracker)
    let releaseSecondHalf!: () => void
    const streamGate = new Promise<void>((res) => {
      releaseSecondHalf = res
    })

    const mock = startMockBifrostServer({
      initialBehavior: {
        kind: "gated-stream",
        firstDelta: "first-fragment-",
        gate: streamGate,
        remainingChunks: [
          {
            id: "chunk-2",
            choices: [
              {
                index: 0,
                delta: {
                  reasoning_content: "step ",
                  reasoning_details: [{ type: "thinking", text: "step" }],
                  tool_calls: [{ index: 0, id: "call_1", type: "function", function: { name: "bash", arguments: "{}" } }],
                },
                finish_reason: "tool_calls",
              },
            ],
          },
          {
            id: "chunk-usage",
            choices: [],
            usage: {
              prompt_tokens: 100,
              completion_tokens: 40,
              prompt_tokens_details: { cached_tokens: 20, cache_write_tokens: 10 },
              completion_tokens_details: { reasoning_tokens: 15 },
            },
          },
        ],
        includeDone: true,
      },
    })
    tracker.register({ kind: "server", label: "mock-bifrost", release: () => mock.close() })

    const bridge = createInferenceBridge({
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      trustedBifrostBaseUrl: mock.baseUrl,
      resolveCredential: async () => ({
        providerId: "openai",
        apiKey: Secret.make(SYNTHETIC_PROVIDER_SECRETS.openai),
      }),
      snapshot: makeSnapshot(),
      ceilings: { requests: 5, tokens: 100_000, cost: 1_000_000 },
      connectionId: "conn-1",
      pinnedModel: "gpt-6.1-sol",
      generation: "gen-stream",
      runId: "run-stream",
      realWorkerTextOnly: false,
    })
    tracker.register({ kind: "server", label: "bridge", release: () => bridge.close() })
    bridge.activateRun("run-stream")

    const resp = await fetch(`${bridge.url}/chat/completions`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
        Authorization: `Bearer ${bridge.grant.bearerToken}`,
      },
      body: makeValidChatBody(),
    })
    expect(resp.status).toBe(200)
    const reader = resp.body!.getReader()
    const firstRead = await reader.read()
    const firstText = new TextDecoder().decode(firstRead.value)
    expect(firstText).toContain("first-fragment-")
    expect(firstText).not.toContain("[DONE]")

    releaseSecondHalf()
    const chunks: Array<string> = [firstText]
    while (true) {
      const next = await reader.read()
      if (next.done) break
      chunks.push(new TextDecoder().decode(next.value))
    }
    const fullSse = chunks.join("")
    expect(fullSse).toContain("reasoning_details")
    expect(fullSse).toContain("tool_calls")
    expect(fullSse).toContain("cached_tokens")
    expect(fullSse).toContain("cache_write_tokens")
    expect(fullSse).toContain("reasoning_tokens")
    expect(fullSse).toContain("[DONE]")
    expect(bridge.ledger.spent.requests).toBe(1)
    expect(bridge.ledger.spent.tokens).toBe(140)

    // Test post-header SSE error produces sanitized error without [DONE] and uncertain spend
    mock.setBehavior({
      kind: "post-header-sse-error",
      firstDelta: "partial-",
      sseError: { error: { code: "upstream_boom", message: SYNTHETIC_PROVIDER_SECRETS.openai } },
    })
    const errResp = await fetch(`${bridge.url}/chat/completions`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
        Authorization: `Bearer ${bridge.grant.bearerToken}`,
      },
      body: makeValidChatBody(),
    })
    const errSse = await errResp.text()
    expect(errSse).toContain("GATEWAY_ERROR")
    expect(errSse).not.toContain("[DONE]")
    expect(findLeakedSentinels(errSse, [SYNTHETIC_PROVIDER_SECRETS.openai])).toEqual([])
    expect(bridge.ledger.status).toBe("uncertain")
  })

  test("enforces RunLedger pricing/limits, exact integer ceiling math, direct ledger races, and direct HTTP ceiling races (SC-006)", async () => {
    // Missing pricing & invalid limits
    expect(() =>
      freezePricingAndLimitsSnapshot({
        pricingVersion: "",
        providerId: "openai",
        pinnedModel: "gpt-6.1-sol",
        contextWindow: 1000,
        maxOutputTokens: 500,
        inputRate: 100,
        outputRate: 100,
      }),
    ).toThrow(/pricingVersion/)

    expect(() =>
      freezePricingAndLimitsSnapshot({
        pricingVersion: "v1",
        providerId: "openai",
        pinnedModel: "gpt-6.1-sol",
        contextWindow: 1000,
        maxOutputTokens: 1001,
        inputRate: 100,
        outputRate: 100,
      }),
    ).toThrow(/exceeds contextWindow/)

    // Verified zero pricing is permitted
    const zeroSnap = freezePricingAndLimitsSnapshot(makeSnapshot({ inputRate: 0, outputRate: 0 }))
    expect(computeMicroUsdCost(1000, zeroSnap.inputRate)).toBe(0)

    // Exact ceiling division
    expect(computeMicroUsdCost(1, 1)).toBe(1)
    expect(computeMicroUsdCost(1_000_000, 2_500_000)).toBe(2_500_000)

    // Invalid/inconsistent usage rejected
    expect(validateChatUsage({ prompt_tokens: 10, completion_tokens: 5, prompt_tokens_details: { cached_tokens: 8, cache_write_tokens: 3 } })).toBeNull()
    expect(validateChatUsage({ prompt_tokens: 10, completion_tokens: 5, completion_tokens_details: { reasoning_tokens: 6 } })).toBeNull()

    // Direct RunLedger race on each dimension (requests, tokens, cost)
    for (const dimension of ["requests", "tokens", "cost"] as const) {
      const snap = makeSnapshot({ contextWindow: 1_000, maxOutputTokens: 500, inputRate: 1_000_000, outputRate: 1_000_000 })
      const ceilings =
        dimension === "requests"
          ? { requests: 1, tokens: 100_000, cost: 100_000 }
          : dimension === "tokens"
            ? { requests: 10, tokens: 1_500, cost: 100_000 }
            : { requests: 10, tokens: 100_000, cost: 1_500 }

      const ledger = createRunLedger(`race-${dimension}`, snap, ceilings)
      const results = await Promise.allSettled([
        Promise.resolve().then(() => reserveRunAttempt(ledger)),
        Promise.resolve().then(() => reserveRunAttempt(ledger)),
      ])
      const fulfilled = results.filter((r) => r.status === "fulfilled")
      const rejected = results.filter((r) => r.status === "rejected")
      expect(fulfilled.length).toBe(1)
      expect(rejected.length).toBe(1)

      if (fulfilled[0]?.status === "fulfilled") {
        const winner = fulfilled[0].value
        markAttemptDispatched(ledger, winner)
        reconcileAttemptUsage(ledger, winner, {
          promptTokens: 500,
          completionTokens: 200,
          cachedTokens: 0,
          cacheWriteTokens: 0,
          reasoningTokens: 0,
        })
        expect(ledger.spent.requests).toBe(1)
        expect(ledger.spent.tokens).toBe(700)
        expect(ledger.reserved.tokens).toBe(0)
      }
    }

    // Direct dual-authenticated InferenceBridge HTTP race on requests/tokens/cost
    const tracker = new ResourceTracker()
    trackers.push(tracker)
    for (const dimension of ["requests", "tokens", "cost"] as const) {
      let releaseWinner!: () => void
      const winnerGate = new Promise<void>((res) => {
        releaseWinner = res
      })
      const mock = startMockBifrostServer({
        initialBehavior: {
          kind: "gated-stream",
          firstDelta: "winner-",
          gate: winnerGate,
          remainingChunks: [
            {
              id: "w-end",
              choices: [{ index: 0, delta: { content: "ok" }, finish_reason: "stop" }],
              usage: { prompt_tokens: 100, completion_tokens: 50 },
            },
          ],
          includeDone: true,
        },
      })
      const closeMock = tracker.register({ kind: "server", label: `mock-${dimension}`, release: () => mock.close() })

      const snap = makeSnapshot({ contextWindow: 1_000, maxOutputTokens: 500, inputRate: 1_000_000, outputRate: 1_000_000 })
      const ceilings =
        dimension === "requests"
          ? { requests: 1, tokens: 100_000, cost: 100_000 }
          : dimension === "tokens"
            ? { requests: 10, tokens: 1_500, cost: 100_000 }
            : { requests: 10, tokens: 100_000, cost: 1_500 }

      const bridge = createInferenceBridge({
        hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
        trustedBifrostBaseUrl: mock.baseUrl,
        resolveCredential: async () => ({
          providerId: "openai",
          apiKey: Secret.make(SYNTHETIC_PROVIDER_SECRETS.openai),
        }),
        snapshot: snap,
        ceilings,
        connectionId: "conn-race",
        pinnedModel: "gpt-6.1-sol",
        generation: `gen-race-${dimension}`,
        runId: `run-race-${dimension}`,
      })
      const closeBridge = tracker.register({ kind: "server", label: `bridge-${dimension}`, release: () => bridge.close() })
      bridge.activateRun(`run-race-${dimension}`)

      const reqInit: RequestInit = {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
        },
        body: makeValidChatBody(),
      }
      const [r1, r2] = await Promise.all([
        fetch(`${bridge.url}/chat/completions`, reqInit),
        fetch(`${bridge.url}/chat/completions`, reqInit),
      ])
      const statuses = [r1.status, r2.status].sort((a, b) => a - b)
      expect(statuses).toEqual([200, 403])
      expect(mock.requests.length).toBe(1)

      // Winner stream was NOT cancelled by rejected competitor!
      releaseWinner()
      const winnerResp = r1.status === 200 ? r1 : r2
      const winnerText = await winnerResp.text()
      expect(winnerText).toContain("winner-")
      expect(winnerText).toContain("[DONE]")

      await closeBridge()
      await closeMock()
    }

    // Uncertain spend blocks future attempts
    const uncertainLedger = createRunLedger("run-uncertain", makeSnapshot(), { requests: 5, tokens: 100_000, cost: 1_000_000 })
    const att = reserveRunAttempt(uncertainLedger)
    markAttemptDispatched(uncertainLedger, att)
    markAttemptUncertain(uncertainLedger, att)
    expect(() => reserveRunAttempt(uncertainLedger)).toThrow(/uncertain/)
  })

  test("verifies relay golden frames, serialized turns without deadlock, and combined-queue out-of-band abort within 2s", async () => {
    expect(relayGolden.version).toBe(RELAY_PROTOCOL_VERSION)
    expect(relayGolden.maxRecordBytes).toBe(MAX_RELAY_RECORD_BYTES)
    for (const frame of Object.values(relayGolden.validFrames)) {
      expect(encodeRelayRecord(frame as Record<string, unknown>).byteLength).toBeGreaterThan(4)
    }

    const tracker = new ResourceTracker()
    trackers.push(tracker)
    let releaseTurn2!: () => void
    const turn2Gate = new Promise<void>((res) => {
      releaseTurn2 = res
    })

    const mock = startMockBifrostServer({
      initialBehavior: {
        kind: "sequence",
        steps: [
          {
            kind: "gated-stream",
            firstDelta: "turn-1-",
            remainingChunks: [
              { id: "t1", choices: [{ index: 0, delta: { content: "done" }, finish_reason: "stop" }], usage: { prompt_tokens: 10, completion_tokens: 5 } },
            ],
            includeDone: true,
          },
          {
            kind: "gated-stream",
            firstDelta: "turn-2-",
            gate: turn2Gate,
            remainingChunks: [
              { id: "t2", choices: [{ index: 0, delta: { content: "never" }, finish_reason: "stop" }], usage: { prompt_tokens: 10, completion_tokens: 5 } },
            ],
            includeDone: true,
          },
        ],
      },
    })
    tracker.register({ kind: "server", label: "mock", release: () => mock.close() })

    const bridge = createInferenceBridge({
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      trustedBifrostBaseUrl: mock.baseUrl,
      resolveCredential: async () => ({
        providerId: "openai",
        apiKey: Secret.make(SYNTHETIC_PROVIDER_SECRETS.openai),
      }),
      snapshot: makeSnapshot(),
      ceilings: { requests: 10, tokens: 100_000, cost: 1_000_000 },
      connectionId: "conn-relay",
      pinnedModel: "gpt-6.1-sol",
      generation: "gen-relay",
      runId: "run-relay",
    })
    tracker.register({ kind: "server", label: "bridge", release: () => bridge.close() })
    bridge.activateRun("run-relay")

    const relayToHost = new PassThrough()
    const hostToRelay = new PassThrough()
    const relayHandle: RelayProcessHandle = {
      stdin: hostToRelay,
      stdout: relayToHost,
      stderr: new PassThrough(),
      exitPromise: Promise.resolve({ code: 0, signal: null }),
    }

    const hostWrittenRecords: Array<Record<string, unknown>> = []
    let readBuf = Buffer.alloc(0)
    hostToRelay.on("data", (chunk: Buffer) => {
      readBuf = Buffer.concat([readBuf, chunk])
      while (readBuf.byteLength >= 4) {
        const len = readBuf.readUInt32BE(0)
        if (readBuf.byteLength < 4 + len) break
        const payload = JSON.parse(readBuf.subarray(4, 4 + len).toString("utf8")) as Record<string, unknown>
        readBuf = readBuf.subarray(4 + len)
        hostWrittenRecords.push(payload)
      }
    })

    const adapterPromise = startHostRelayAdapter({
      bridge,
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      relayProcess: relayHandle,
    })

    relayToHost.write(encodeRelayRecord(relayGolden.validFrames.ready))
    const adapter = await adapterPromise
    tracker.register({ kind: "handle", label: "relay-adapter", release: () => adapter.close() })

    // Turn 1 through relay (verifies worker-supplied X-OpenAgent-Session is stripped and host secret is injected)
    relayToHost.write(
      encodeRelayRecord({
        version: 1,
        kind: "open",
        requestId: 1,
        method: "POST",
        target: "/chat/completions",
        headers: {
          "content-type": "application/json",
          authorization: `Bearer ${bridge.grant.bearerToken}`,
          "x-openagent-session": "worker-spoofed-session",
        },
      }),
    )
    relayToHost.write(
      encodeRelayRecord({
        version: 1,
        kind: "data",
        requestId: 1,
        chunkBase64: Buffer.from(makeValidChatBody(), "utf8").toString("base64"),
      }),
    )
    relayToHost.write(encodeRelayRecord({ version: 1, kind: "end", requestId: 1 }))

    await new Promise((r) => setTimeout(r, 80))
    expect(hostWrittenRecords.some((r) => r.kind === "head" && r.requestId === 1 && r.status === 200)).toBe(true)
    expect(hostWrittenRecords.some((r) => r.kind === "end" && r.requestId === 1)).toBe(true)
    expect(mock.requests[0]?.headers["x-openagent-session"]).toBeUndefined()

    // Turn 2 + ACP notification pressure + out-of-band abort within 2 seconds
    const acpStdin = new PassThrough()
    const acpStdout = new PassThrough()
    const acpClient = new FreehandAcpClient({
      generation: "gen-relay",
      stdin: acpStdin,
      stdout: acpStdout,
      onOutOfBandAbort: () => bridge.abortActiveTurn("GRANT_REVOKED"),
    })
    tracker.register({ kind: "handle", label: "acp", release: () => acpClient.dispose() })

    let acpWritten = ""
    acpStdin.on("data", (c: Buffer) => {
      acpWritten += c.toString("utf8")
    })
    const initP = acpClient.initialize(5_000)
    await Promise.resolve()
    const initReq = JSON.parse(acpWritten.trim()) as { id: number }
    acpStdout.write(encodeNdjsonLine({ jsonrpc: "2.0", id: initReq.id, result: { protocolVersion: 1, agentInfo: { name: "freehand", version: "0.1.5" }, agentCapabilities: { loadSession: true } } }))
    await initP

    const newP = acpClient.sessionNew({ cwd: "/tmp/e" })
    await Promise.resolve()
    const newReq = JSON.parse(acpWritten.trim().split("\n").pop()!) as { id: number }
    acpStdout.write(encodeNdjsonLine({ jsonrpc: "2.0", id: newReq.id, result: { sessionId: "sess-e" } }))
    await newP

    // Saturate ACP notification reader
    acpClient.subscribeUpdates("sess-e", () => new Promise<void>(() => undefined))
    for (let i = 0; i < 130; i++) {
      acpStdout.write(
        encodeNdjsonLine({
          jsonrpc: "2.0",
          method: "session/update",
          params: { sessionId: "sess-e", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "flood" } } },
        }),
      )
    }

    const promptAc = new AbortController()
    const promptP = acpClient.sessionPrompt({ sessionId: "sess-e", prompt: [{ type: "text", text: "go" }] }, promptAc.signal)
    relayToHost.write(
      encodeRelayRecord({
        version: 1,
        kind: "open",
        requestId: 2,
        method: "POST",
        target: "/chat/completions",
        headers: { "content-type": "application/json", authorization: `Bearer ${bridge.grant.bearerToken}` },
      }),
    )
    relayToHost.write(
      encodeRelayRecord({
        version: 1,
        kind: "data",
        requestId: 2,
        chunkBase64: Buffer.from(makeValidChatBody(), "utf8").toString("base64"),
      }),
    )
    relayToHost.write(encodeRelayRecord({ version: 1, kind: "end", requestId: 2 }))

    for (let i = 0; i < 40 && mock.requests.length < 2; i++) {
      await new Promise((r) => setTimeout(r, 15))
    }
    expect(mock.requests.length).toBe(2)
    const cancelStart = Date.now()
    promptAc.abort()
    await expect(promptP).rejects.toMatchObject({ category: "CANCELLED" })
    await mock.waitForAbortCount(1, 2_000)
    expect(Date.now() - cancelStart).toBeLessThan(2_000)
    releaseTurn2()
  })

  test("enforces 3-retry ceiling and 10s retry watchdog during backoff", async () => {
    const tracker = new ResourceTracker()
    trackers.push(tracker)
    const clock = new DeterministicClock()
    const mock = startMockBifrostServer({
      initialBehavior: {
        kind: "error-status",
        status: 503,
        body: { error: { message: "Overloaded" } },
        retryAfter: "60",
      },
    })
    tracker.register({ kind: "server", label: "mock", release: () => mock.close() })

    const aborts: Array<string> = []
    const bridge = createInferenceBridge({
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      trustedBifrostBaseUrl: mock.baseUrl,
      resolveCredential: async () => ({
        providerId: "openai",
        apiKey: Secret.make(SYNTHETIC_PROVIDER_SECRETS.openai),
      }),
      snapshot: makeSnapshot(),
      ceilings: { requests: 10, tokens: 100_000, cost: 1_000_000 },
      connectionId: "conn-retry",
      pinnedModel: "gpt-6.1-sol",
      generation: "gen-retry",
      runId: "run-retry",
      clock,
      onTerminalTurnAbort: (code) => aborts.push(code),
    })
    tracker.register({ kind: "server", label: "bridge", release: () => bridge.close() })
    bridge.activateRun("run-retry")

    const postOnce = () =>
      fetch(`${bridge.url}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
          Authorization: `Bearer ${bridge.grant.bearerToken}`,
        },
        body: makeValidChatBody(),
      })

    expect((await postOnce()).status).toBe(502)
    expect((await postOnce()).status).toBe(502)
    expect((await postOnce()).status).toBe(502)
    expect(aborts).toEqual(["GATEWAY_ERROR"])
    expect((await postOnce()).status).toBe(403)
    expect(mock.requests.length).toBe(3)

    // Watchdog 10 s test
    const abortsWatchdog: Array<string> = []
    const bridgeWatchdog = createInferenceBridge({
      hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
      trustedBifrostBaseUrl: mock.baseUrl,
      resolveCredential: async () => ({
        providerId: "openai",
        apiKey: Secret.make(SYNTHETIC_PROVIDER_SECRETS.openai),
      }),
      snapshot: makeSnapshot(),
      ceilings: { requests: 10, tokens: 100_000, cost: 1_000_000 },
      connectionId: "conn-wd",
      pinnedModel: "gpt-6.1-sol",
      generation: "gen-wd",
      runId: "run-wd",
      clock,
      onTerminalTurnAbort: (code) => abortsWatchdog.push(code),
    })
    tracker.register({ kind: "server", label: "bridge-wd", release: () => bridgeWatchdog.close() })
    bridgeWatchdog.activateRun("run-wd")

    const rWd = await fetch(`${bridgeWatchdog.url}/chat/completions`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-OpenAgent-Session": SYNTHETIC_HOST_SESSION_SECRET,
        Authorization: `Bearer ${bridgeWatchdog.grant.bearerToken}`,
      },
      body: makeValidChatBody(),
    })
    expect(rWd.status).toBe(502)
    clock.advance(TURN_RETRY_WATCHDOG_MS + 1)
    expect(abortsWatchdog).toEqual(["GATEWAY_TIMEOUT"])
  })
})

function buildWslOptInWorkerConfig(
  testRoot: string,
  tracker: ResourceTracker,
  handshakeOnly: boolean,
  connection?: { readonly connectionId: string; readonly pinnedModel: string },
): { readonly config: WorkerConfigInput; readonly linuxCwd: string; readonly linuxData: string; readonly pyBin: string } {
  const uidOut = execFileSync("C:\\Windows\\System32\\wsl.exe", ["-d", "Ubuntu", "--exec", "/usr/bin/id", "-u"], {
    encoding: "utf8",
    windowsHide: true,
  }).trim()
  if (uidOut === "0") {
    throw new Error("Opt-in E WSL2 exercise requires a non-root WSL2 Ubuntu user (got uid=0)")
  }
  const whoamiOut = execFileSync("C:\\Windows\\System32\\wsl.exe", ["-d", "Ubuntu", "--exec", "/usr/bin/id", "-un"], {
    encoding: "utf8",
    windowsHide: true,
  }).trim()

  const linuxBase = execFileSync(
    "C:\\Windows\\System32\\wsl.exe",
    ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", "mktemp -d /tmp/openagent-014-e-XXXXXX"],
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
  const relayPyPath = join(REPO_ROOT, "integrations", "freehand", "loopback_relay.py")
  const lockTxtPath = join(REPO_ROOT, "integrations", "freehand", "requirements.lock.txt")
  const leasePs1Path = join(REPO_ROOT, "integrations", "freehand", "worker_lease.ps1")
  const manifestPath = join(testRoot, "manifest.v1.json")
  const wslWorkerPy = `/mnt/c/${workerPyPath.slice(3).replaceAll("\\", "/")}`
  const wslRelayPy = `/mnt/c/${relayPyPath.slice(3).replaceAll("\\", "/")}`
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
      [wslRelayPy]: sha256Hex(readFileSync(relayPyPath)),
      [wslLockTxt]: sha256Hex(readFileSync(lockTxtPath)),
    },
  }
  const manifestRaw = JSON.stringify(manifest, null, 2)
  writeFileSync(manifestPath, manifestRaw, "utf8")

  return {
    config: {
      manifestPath,
      trustedManifestPinSha256: sha256Hex(manifestRaw),
      distro: "Ubuntu",
      user: whoamiOut,
      dataRoot: { windows: join(testRoot, "win-data"), linux: linuxData },
      homeId: "wsl-e-home",
      cwd: linuxCwd,
      connectionId: connection?.connectionId ?? null,
      pinnedModel: connection?.pinnedModel ?? null,
      handshakeOnly,
    },
    linuxCwd,
    linuxData,
    pyBin,
  }
}

const wslOptInTest = process.env.OPENAGENT_TEST_FREEHAND_WSL === "1" ? test : test.skip

wslOptInTest(
  "NAT WSL2 real Freehand",
  async () => {
    const testRoot = mkdtempSync(join(tmpdir(), "openagent-014-e-stream-"))
    const tracker = new ResourceTracker()
    tracker.trackTempDir(testRoot)
    trackers.push(tracker)

    let releaseFirstStream!: () => void
    const firstGate = new Promise<void>((res) => {
      releaseFirstStream = res
    })
    let releaseThirdStream!: () => void
    const thirdGate = new Promise<void>((res) => {
      releaseThirdStream = res
    })

    const mock = startMockBifrostServer({
      realWorkerTextOnly: true,
      initialBehavior: {
        kind: "sequence",
        steps: [
          {
            kind: "gated-stream",
            firstDelta: "Hello ",
            gate: firstGate,
            remainingChunks: [
              { id: "e-1", choices: [{ index: 0, delta: { content: "from NAT" }, finish_reason: "stop" }], usage: { prompt_tokens: 15, completion_tokens: 5 } },
            ],
            includeDone: true,
          },
          {
            kind: "gated-stream",
            firstDelta: "Turn ",
            remainingChunks: [
              { id: "e-2", choices: [{ index: 0, delta: { content: "two ok" }, finish_reason: "stop" }], usage: { prompt_tokens: 18, completion_tokens: 6 } },
            ],
            includeDone: true,
          },
          {
            kind: "gated-stream",
            firstDelta: "Interrupt ",
            gate: thirdGate,
            remainingChunks: [
              { id: "e-3", choices: [{ index: 0, delta: { content: "never" }, finish_reason: "stop" }], usage: { prompt_tokens: 20, completion_tokens: 4 } },
            ],
            includeDone: true,
          },
        ],
      },
    })
    tracker.register({ kind: "server", label: "mock-bifrost", release: () => mock.close() })

    const { config, linuxCwd } = buildWslOptInWorkerConfig(testRoot, tracker, false, {
      connectionId: "conn-e-openai",
      pinnedModel: "gpt-6.1-sol",
    })

    const worker = await startWorker(config, {
      bridge: {
        hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
        trustedBifrostBaseUrl: mock.baseUrl,
        resolveCredential: async () => ({
          providerId: "openai",
          apiKey: Secret.make(SYNTHETIC_PROVIDER_SECRETS.openai),
        }),
        snapshot: makeSnapshot(),
        ceilings: { requests: 10, tokens: 100_000, cost: 1_000_000 },
        runId: "run-e-1",
        realWorkerTextOnly: true,
      },
    })

    try {
      const { sessionId } = await worker.sessionNew({ cwd: linuxCwd })
      const updates: Array<OrderedSessionUpdate> = []
      worker.subscribeUpdates(sessionId, (u) => {
        updates.push(u)
      })

      const p1 = worker.sessionPrompt({ sessionId, prompt: [{ type: "text", text: "Say hello" }] })
      await mock.waitForFirstRequest()
      await new Promise((r) => setTimeout(r, 150))
      expect(updates.length).toBeGreaterThan(0)
      releaseFirstStream()
      expect(await p1).toEqual({ stopReason: "end_turn" })

      const p2 = worker.sessionPrompt({ sessionId, prompt: [{ type: "text", text: "Second turn" }] })
      expect(await p2).toEqual({ stopReason: "end_turn" })

      await worker.sessionLoad({ sessionId, cwd: linuxCwd })
      const ac = new AbortController()
      const p3 = worker.sessionPrompt({ sessionId, prompt: [{ type: "text", text: "Cancel me" }] }, ac.signal)
      await new Promise((r) => setTimeout(r, 150))
      ac.abort()
      await expect(p3).rejects.toMatchObject({ category: "CANCELLED" })
      await mock.waitForAbortCount(1, 2_000)
      releaseThirdStream()

      const out = await worker.stop()
      expect(out.status).toBe("stopped")
      expect(out.cleanupVerified).toBe(true)
      expect(findLeakedSentinels(JSON.stringify(worker.diagnostics), [SYNTHETIC_HOST_SESSION_SECRET, SYNTHETIC_PROVIDER_SECRETS.openai])).toEqual([])
    } finally {
      await worker.stop()
    }
  },
  120_000,
)

wslOptInTest(
  "E pinned worker containment",
  async () => {
    const testRoot = mkdtempSync(join(tmpdir(), "openagent-014-e-contain-"))
    const tracker = new ResourceTracker()
    tracker.trackTempDir(testRoot)
    trackers.push(tracker)

    const { config, linuxData, pyBin } = buildWslOptInWorkerConfig(testRoot, tracker, false, {
      connectionId: "conn-e-contain",
      pinnedModel: "gpt-6.1-sol",
    })
    const probe = await runPinnedWorkerGuardProbe({
      distro: config.distro,
      user: config.user,
      linuxInterpreter: pyBin,
      relayOrigin: "http://127.0.0.1:49999",
      pinnedModel: "gpt-6.1-sol",
      freehandHome: `${linuxData}/${config.homeId}`,
      homeDir: `${linuxData}/${config.homeId}`,
    })
    expect(probe.ok).toBe(true)
    expect(probe.popenCalls).toBe(0)
    expect(probe.canaryRequests).toBe(0)
  },
  120_000,
)

wslOptInTest(
  "E pinned worker failure bounds",
  async () => {
    const testRoot = mkdtempSync(join(tmpdir(), "openagent-014-e-bounds-"))
    const tracker = new ResourceTracker()
    tracker.trackTempDir(testRoot)
    trackers.push(tracker)

    const mock = startMockBifrostServer({
      initialBehavior: {
        kind: "error-status",
        status: 503,
        body: { error: { message: "Persistent outage" } },
        retryAfter: "60",
      },
    })
    tracker.register({ kind: "server", label: "mock", release: () => mock.close() })

    const { config, linuxCwd } = buildWslOptInWorkerConfig(testRoot, tracker, false, {
      connectionId: "conn-e-bounds",
      pinnedModel: "gpt-6.1-sol",
    })
    const worker = await startWorker(config, {
      bridge: {
        hostSessionSecret: SYNTHETIC_HOST_SESSION_SECRET,
        trustedBifrostBaseUrl: mock.baseUrl,
        resolveCredential: async () => ({
          providerId: "openai",
          apiKey: Secret.make(SYNTHETIC_PROVIDER_SECRETS.openai),
        }),
        snapshot: makeSnapshot(),
        ceilings: { requests: 10, tokens: 100_000, cost: 1_000_000 },
        runId: "run-e-bounds",
        realWorkerTextOnly: true,
      },
    })

    try {
      const { sessionId } = await worker.sessionNew({ cwd: linuxCwd })
      await expect(worker.sessionPrompt({ sessionId, prompt: [{ type: "text", text: "fail fast" }] })).rejects.toBeDefined()
      expect(mock.requests.length).toBeLessThanOrEqual(3)
    } finally {
      await worker.stop()
    }
  },
  120_000,
)
