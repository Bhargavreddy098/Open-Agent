import { afterEach, describe, expect, test } from "bun:test"
import { createHash } from "node:crypto"
import { mkdtempSync, readFileSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { AI } from "@openagent/ai"
import { echoProvider } from "@openagent/ai/testing"
import { InMemorySecretVault } from "../src/secret-vault.ts"
import { startSidecarServer, type SidecarServerHandle } from "../src/server.ts"

const TEST_TOKEN = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"

describe("Feature 04 Provider Lifecycle, Storage & Chat Secret Wiring", () => {
  const handles: Array<SidecarServerHandle> = []
  const tempDirs: Array<string> = []

  const makeTempDataDir = (): string => {
    const dir = mkdtempSync(join(tmpdir(), "openagent-sidecar-f04-"))
    tempDirs.push(dir)
    return dir
  }

  afterEach(async () => {
    while (handles.length > 0) {
      const handle = handles.pop()
      if (handle) {
        await handle.close()
      }
    }
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop()
      if (dir) {
        rmSync(dir, { recursive: true, force: true })
      }
    }
  })

  test("connects via API key with validation, isolates secrets from disk/HTTP, reloads across restarts, and streams with Secret", async () => {
    const dataDir = makeTempDataDir()
    const vault = new InMemorySecretVault()
    const mockServer = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      async fetch(req): Promise<Response> {
        const url = new URL(req.url)
        const auth = req.headers.get("authorization")
        if (url.pathname === "/v1/models") {
          if (auth !== "Bearer sk-valid-secret-key") {
            return new Response(JSON.stringify({ error: { message: "Invalid key" } }), {
              status: 401,
              headers: { "content-type": "application/json" },
            })
          }
          return new Response(
            JSON.stringify({
              data: [{ id: "gpt-mock-4o", object: "model" }],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          )
        }
        return new Response("not found", { status: 404 })
      },
    })

    const aiFetch: typeof globalThis.fetch = Object.assign(
      async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
        const headers = new Headers(input instanceof Request ? input.headers : init?.headers)
        expect(headers.get("authorization")).toBe("Bearer sk-valid-secret-key")
        return new Response(
          JSON.stringify({
            choices: [{ delta: { content: "Streamed via keychain" }, finish_reason: "stop" }],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        )
      },
      { preconnect: (): void => {} },
    )

    try {
      const server1 = await startSidecarServer({
        token: TEST_TOKEN,
        dataDir,
        vault,
        client: AI.make({ fetch: aiFetch }),
        fetchImpl: globalThis.fetch,
      })
      handles.push(server1)
      const baseUrl1 = `http://127.0.0.1:${server1.port}`

      const invalidRes = await fetch(`${baseUrl1}/v1/providers/openai/connect`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${TEST_TOKEN}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          authMode: "apiKey",
          apiKey: "sk-wrong",
          baseURL: `http://127.0.0.1:${mockServer.port}/v1`,
        }),
      })
      expect(invalidRes.status).toBe(401)
      expect(await vault.getSecret("openai")).toBeNull()

      const connectRes = await fetch(`${baseUrl1}/v1/providers/openai/connect`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${TEST_TOKEN}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          authMode: "apiKey",
          apiKey: "sk-valid-secret-key",
          baseURL: `http://127.0.0.1:${mockServer.port}/v1`,
          defaultModel: "gpt-mock-4o",
        }),
      })
      expect(connectRes.status).toBe(200)
      const connectJson = (await connectRes.json()) as {
        provider: { providerId: string; status: string; defaultModel?: string }
      }
      expect(connectJson.provider.status).toBe("connected")
      expect(JSON.stringify(connectJson)).not.toContain("sk-valid-secret-key")

      const providersDisk = readFileSync(join(dataDir, "providers.json"), "utf8")
      expect(providersDisk).not.toContain("sk-valid-secret-key")
      expect(providersDisk).toContain("gpt-mock-4o")
      expect((await vault.getSecret("openai"))?.apiKey).toBe("sk-valid-secret-key")

      await server1.close()
      handles.pop()

      // Simulate sidecar restart loading non-secret providers.json while secret lives in Rust vault.
      const echoClient = AI.make({
        fetch: Object.assign(
          async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
            const headers = new Headers(input instanceof Request ? input.headers : init?.headers)
            expect(headers.get("authorization")).toBe("Bearer sk-valid-secret-key")
            return new Response(JSON.stringify({ text: "Echoed with vault secret" }), {
              status: 200,
              headers: { "content-type": "application/json" },
            })
          },
          { preconnect: (): void => {} },
        ),
      })

      const echoPlug = echoProvider({ apiKey: "ECHO_API_KEY" })
      const server2 = await startSidecarServer({
        token: TEST_TOKEN,
        dataDir,
        vault,
        client: echoClient,
        plugins: [
          {
            id: "echo-plugin",
            name: "Echo Plugin",
            kind: "custom",
            supportedAuthModes: ["apiKey"],
            supportsDiscovery: false,
            staticModels: [{ id: "echo-1", name: "Echo 1", provider: "echo-plugin", kind: "language" }],
            createModel: (modelId, credentials) =>
              echoProvider({ apiKey: credentials?.secret ?? false }).model(modelId),
          },
        ],
      })
      handles.push(server2)
      const baseUrl2 = `http://127.0.0.1:${server2.port}`

      const listAfterRestart = await fetch(`${baseUrl2}/v1/providers`, {
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      const listJson = (await listAfterRestart.json()) as {
        providers: ReadonlyArray<{ providerId: string; status: string }>
      }
      expect(listJson.providers.find((p) => p.providerId === "openai")?.status).toBe("connected")

      const pluginConnect = await fetch(`${baseUrl2}/v1/providers/echo-plugin/connect`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${TEST_TOKEN}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          authMode: "apiKey",
          apiKey: "sk-valid-secret-key",
          skipValidation: true,
        }),
      })
      expect(pluginConnect.status).toBe(200)

      const chatRes = await fetch(`${baseUrl2}/v1/chat/stream`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${TEST_TOKEN}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          provider: "echo-plugin",
          model: "echo-1",
          prompt: "hello",
        }),
      })
      expect(chatRes.status).toBe(200)
      const chatText = await chatRes.text()
      expect(chatText).toContain("Echoed with vault secret")
      void echoPlug

      const discRes = await fetch(`${baseUrl2}/v1/providers/echo-plugin/disconnect`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      expect(discRes.status).toBe(200)
      expect(await vault.getSecret("echo-plugin")).toBeNull()

      const afterDiscChat = await fetch(`${baseUrl2}/v1/chat/stream`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${TEST_TOKEN}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          provider: "echo-plugin",
          model: "echo-1",
          prompt: "hello after disconnect",
        }),
      })
      expect(afterDiscChat.status).toBe(400)
    } finally {
      await mockServer.stop(true)
    }
  })

  test("completes OAuth 2.0 PKCE loopback callback, Device Code polling/cancel, and single-flight 60s refresh", async () => {
    const dataDir = makeTempDataDir()
    const vault = new InMemorySecretVault()

    let refreshCount = 0
    let devicePollAttempt = 0
    let refreshMode: "ok" | "revoked" | "transient-error" = "ok"
    let expectedChallenge = ""

    const mockAuthServer = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      async fetch(req): Promise<Response> {
        const url = new URL(req.url)
        if (url.pathname === "/oauth/token") {
          const params = new URLSearchParams(await req.text())
          const grantType = params.get("grant_type")
          if (grantType === "authorization_code") {
            const verifier = params.get("code_verifier") ?? ""
            const computed = createHash("sha256").update(verifier).digest("base64url")
            expect(computed).toBe(expectedChallenge)
            return new Response(
              JSON.stringify({
                access_token: "at-pkce-1",
                refresh_token: "rt-pkce-1",
                expires_in: 3600,
                token_type: "Bearer",
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            )
          }
          if (grantType === "refresh_token") {
            refreshCount += 1
            if (refreshMode === "revoked") {
              return new Response(JSON.stringify({ error: "invalid_grant" }), {
                status: 400,
                headers: { "content-type": "application/json" },
              })
            }
            if (refreshMode === "transient-error") {
              return new Response("upstream busy", { status: 503 })
            }
            return new Response(
              JSON.stringify({
                access_token: "at-refreshed-2",
                refresh_token: "rt-refreshed-2",
                expires_in: 3600,
                token_type: "Bearer",
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            )
          }
          if (grantType === "urn:ietf:params:oauth:grant-type:device_code") {
            devicePollAttempt += 1
            if (devicePollAttempt === 1) {
              return new Response(JSON.stringify({ error: "authorization_pending" }), {
                status: 400,
                headers: { "content-type": "application/json" },
              })
            }
            return new Response(
              JSON.stringify({
                access_token: "at-device-1",
                refresh_token: "rt-device-1",
                expires_in: 3600,
                token_type: "Bearer",
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            )
          }
        }
        if (url.pathname === "/device/code") {
          return new Response(
            JSON.stringify({
              device_code: "dev-code-abc",
              user_code: "ABCD-1234",
              verification_uri: "https://auth.example.com/device",
              expires_in: 60,
              interval: 0.05,
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          )
        }
        return new Response("not found", { status: 404 })
      },
    })

    const observedBearerTokens: Array<string | null> = []
    const aiFetch: typeof globalThis.fetch = Object.assign(
      async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
        const headers = new Headers(input instanceof Request ? input.headers : init?.headers)
        observedBearerTokens.push(headers.get("authorization"))
        return new Response(JSON.stringify({ text: "OAuth reply" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      },
      { preconnect: (): void => {} },
    )

    try {
      const server = await startSidecarServer({
        token: TEST_TOKEN,
        dataDir,
        vault,
        client: AI.make({ fetch: aiFetch }),
        plugins: [
          {
            id: "oauth-echo",
            name: "OAuth Echo",
            kind: "custom",
            supportedAuthModes: ["oauthPkce", "deviceCode"],
            supportsDiscovery: false,
            staticModels: [{ id: "echo-1", name: "Echo 1", provider: "oauth-echo", kind: "language" }],
            createModel: (modelId, credentials) =>
              echoProvider({ apiKey: credentials?.secret ?? false }).model(modelId),
          },
        ],
      })
      handles.push(server)
      const baseUrl = `http://127.0.0.1:${server.port}`
      const authBase = `http://127.0.0.1:${mockAuthServer.port}`

      const startPkce = await fetch(`${baseUrl}/v1/providers/oauth-echo/oauth/start`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${TEST_TOKEN}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          clientId: "test-client",
          authorizeUrl: "https://auth.example.com/authorize",
          tokenUrl: `${authBase}/oauth/token`,
          scopes: ["chat"],
        }),
      })
      expect(startPkce.status).toBe(200)
      const pkceJson = (await startPkce.json()) as {
        flowId: string
        authorizeUrl: string
        redirectUri: string
        status: string
      }
      expect(pkceJson.status).toBe("pending")
      const authParsed = new URL(pkceJson.authorizeUrl)
      expect(authParsed.searchParams.get("code_challenge_method")).toBe("S256")
      expectedChallenge = authParsed.searchParams.get("code_challenge") ?? ""
      const state = authParsed.searchParams.get("state") ?? ""

      const badCb = await fetch(`${pkceJson.redirectUri}?state=wrong&code=abc`)
      expect(badCb.status).toBe(400)

      const goodCb = await fetch(`${pkceJson.redirectUri}?state=${encodeURIComponent(state)}&code=good-code`)
      expect(goodCb.status).toBe(200)

      const statusRes = await fetch(
        `${baseUrl}/v1/providers/oauth-echo/oauth/status?flowId=${encodeURIComponent(pkceJson.flowId)}`,
        { headers: { Authorization: `Bearer ${TEST_TOKEN}` } },
      )
      const statusJson = (await statusRes.json()) as {
        status: string
        provider?: { status: string; oauthClientId?: string; oauthTokenUrl?: string }
      }
      expect(statusJson.status).toBe("authorized")
      expect(statusJson.provider?.status).toBe("connected")
      expect(statusJson.provider?.oauthClientId).toBe("test-client")
      expect((await vault.getSecret("oauth-echo"))?.accessToken).toBe("at-pkce-1")

      // Force token inside 60s refresh window and fire 3 concurrent chat requests.
      await vault.setSecret("oauth-echo", {
        accessToken: "at-expiring",
        refreshToken: "rt-pkce-1",
        expiresAt: Date.now() + 15_000,
        tokenType: "Bearer",
      })
      const concurrentChats = await Promise.all([
        fetch(`${baseUrl}/v1/chat/stream`, {
          method: "POST",
          headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
          body: JSON.stringify({ provider: "oauth-echo", model: "echo-1", prompt: "1" }),
        }),
        fetch(`${baseUrl}/v1/chat/stream`, {
          method: "POST",
          headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
          body: JSON.stringify({ provider: "oauth-echo", model: "echo-1", prompt: "2" }),
        }),
        fetch(`${baseUrl}/v1/chat/stream`, {
          method: "POST",
          headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
          body: JSON.stringify({ provider: "oauth-echo", model: "echo-1", prompt: "3" }),
        }),
      ])
      for (const res of concurrentChats) {
        expect(res.status).toBe(200)
        await res.text()
      }
      expect(refreshCount).toBe(1)
      expect(observedBearerTokens).toEqual([
        "Bearer at-refreshed-2",
        "Bearer at-refreshed-2",
        "Bearer at-refreshed-2",
      ])

      // Revoked refresh transitions cleanly to expired.
      refreshMode = "revoked"
      await vault.setSecret("oauth-echo", {
        accessToken: "at-expiring-2",
        refreshToken: "rt-revoked",
        expiresAt: Date.now() + 5_000,
        tokenType: "Bearer",
      })
      const revokedChat = await fetch(`${baseUrl}/v1/chat/stream`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({ provider: "oauth-echo", model: "echo-1", prompt: "4" }),
      })
      expect(revokedChat.status).toBe(401)
      const listAfterRevoke = await fetch(`${baseUrl}/v1/providers`, {
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      const listRevokedJson = (await listAfterRevoke.json()) as {
        providers: ReadonlyArray<{ providerId: string; status: string }>
      }
      expect(listRevokedJson.providers.find((p) => p.providerId === "oauth-echo")?.status).toBe(
        "expired",
      )

      // Device code flow: start -> poll authorization_pending -> connected, plus cancellation.
      const deviceStart = await fetch(`${baseUrl}/v1/providers/oauth-echo/device/start`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({
          clientId: "test-client",
          deviceAuthorizationUrl: `${authBase}/device/code`,
          tokenUrl: `${authBase}/oauth/token`,
        }),
      })
      expect(deviceStart.status).toBe(200)
      const deviceJson = (await deviceStart.json()) as { flowId: string; userCode: string }
      expect(deviceJson.userCode).toBe("ABCD-1234")

      let deviceStatus = "pending"
      for (let i = 0; i < 20; i += 1) {
        const pollRes = await fetch(
          `${baseUrl}/v1/providers/oauth-echo/device/status?flowId=${encodeURIComponent(deviceJson.flowId)}`,
          { headers: { Authorization: `Bearer ${TEST_TOKEN}` } },
        )
        const pollBody = (await pollRes.json()) as { status: string }
        deviceStatus = pollBody.status
        if (deviceStatus === "authorized") {
          break
        }
        await new Promise((r) => setTimeout(r, 40))
      }
      expect(deviceStatus).toBe("authorized")
      expect((await vault.getSecret("oauth-echo"))?.accessToken).toBe("at-device-1")

      // Cancel device code flow cleanly.
      devicePollAttempt = -100
      const cancelStart = await fetch(`${baseUrl}/v1/providers/openai/device/start`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({
          clientId: "test-client",
          deviceAuthorizationUrl: `${authBase}/device/code`,
          tokenUrl: `${authBase}/oauth/token`,
        }),
      })
      const cancelJson = (await cancelStart.json()) as { flowId: string }
      const cancelRes = await fetch(`${baseUrl}/v1/providers/openai/device/cancel`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({ flowId: cancelJson.flowId }),
      })
      expect(cancelRes.status).toBe(200)
      const cancelledStatus = await fetch(
        `${baseUrl}/v1/providers/openai/device/status?flowId=${encodeURIComponent(cancelJson.flowId)}`,
        { headers: { Authorization: `Bearer ${TEST_TOKEN}` } },
      )
      expect(((await cancelledStatus.json()) as { status: string }).status).toBe("cancelled")
    } finally {
      await mockAuthServer.stop(true)
    }
  })

  test("registers declarative/programmatic plugins, caches dynamic models (300s TTL), refreshes, falls back cleanly, and disposes", async () => {
    const dataDir = makeTempDataDir()
    const vault = new InMemorySecretVault()
    let pluginInitializedCount = 0
    let pluginDisposedCount = 0
    let modelEndpointCalls = 0
    let discoveryMode: "ok" | "fail" = "ok"

    const mockUpstream = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      fetch(req): Response {
        const url = new URL(req.url)
        if (url.pathname === "/v1/models") {
          modelEndpointCalls += 1
          if (discoveryMode === "fail") {
            return new Response("service unavailable", { status: 503 })
          }
          return new Response(
            JSON.stringify({
              data: [
                { id: "remote-model-1" },
                { id: "remote-model-2" },
              ],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          )
        }
        return new Response("not found", { status: 404 })
      },
    })

    try {
      const server1 = await startSidecarServer({
        token: TEST_TOKEN,
        dataDir,
        vault,
        plugins: [
          {
            id: "custom-lifecycle",
            name: "Custom Lifecycle Plugin",
            kind: "custom",
            supportedAuthModes: ["apiKey"],
            supportsDiscovery: true,
            staticModels: [
              { id: "fallback-1", name: "Fallback 1", provider: "custom-lifecycle", kind: "language" },
            ],
            initialize: () => {
              pluginInitializedCount += 1
            },
            discoverModels: async () => {
              modelEndpointCalls += 1
              if (discoveryMode === "fail") {
                throw new Error("Upstream plugin catalog unreachable")
              }
              return [
                { id: "live-plugin-a", name: "Live A", provider: "custom-lifecycle", kind: "language" },
              ]
            },
            createModel: (modelId, credentials) =>
              echoProvider({ apiKey: credentials?.secret ?? false }).model(modelId),
            dispose: () => {
              pluginDisposedCount += 1
            },
          },
        ],
      })
      handles.push(server1)
      const baseUrl = `http://127.0.0.1:${server1.port}`
      expect(pluginInitializedCount).toBe(1)

      const pluginsRes = await fetch(`${baseUrl}/v1/plugins`, {
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      const pluginsJson = (await pluginsRes.json()) as {
        plugins: ReadonlyArray<{ id: string; initialized: boolean }>
      }
      expect(pluginsJson.plugins.find((p) => p.id === "custom-lifecycle")?.initialized).toBe(true)

      // First model query fetches remotely, second uses 300s cache.
      await fetch(`${baseUrl}/v1/providers/custom-lifecycle/connect`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({ authMode: "apiKey", apiKey: "sk-p", skipValidation: true }),
      })

      const firstModelsRes = await fetch(`${baseUrl}/v1/providers/custom-lifecycle/models`, {
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      const firstModels = (await firstModelsRes.json()) as {
        source: string
        models: ReadonlyArray<{ id: string }>
      }
      expect(firstModels.source).toBe("remote")
      expect(firstModels.models[0]?.id).toBe("live-plugin-a")
      expect(modelEndpointCalls).toBe(1)

      const cachedModelsRes = await fetch(`${baseUrl}/v1/providers/custom-lifecycle/models`, {
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      const cachedModels = (await cachedModelsRes.json()) as { source: string }
      expect(cachedModels.source).toBe("cache")
      expect(modelEndpointCalls).toBe(1)

      const refreshModelsRes = await fetch(`${baseUrl}/v1/providers/custom-lifecycle/models/refresh`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      const refreshedModels = (await refreshModelsRes.json()) as { source: string }
      expect(refreshedModels.source).toBe("remote")
      expect(modelEndpointCalls).toBe(2)

      // When discovery fails, fallback cleanly to static models with warning.
      discoveryMode = "fail"
      const fallbackRes = await fetch(`${baseUrl}/v1/providers/custom-lifecycle/models?refresh=true`, {
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      const fallbackJson = (await fallbackRes.json()) as {
        source: string
        warning?: string
        models: ReadonlyArray<{ id: string }>
      }
      expect(fallbackJson.source).toBe("static-fallback")
      expect(fallbackJson.models[0]?.id).toBe("fallback-1")
      expect(typeof fallbackJson.warning).toBe("string")

      // Register declarative HTTP compatible plugin and verify plugins.json persistence across restart.
      discoveryMode = "ok"
      const registerDecl = await fetch(`${baseUrl}/v1/plugins`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({
          id: "local-vllm",
          name: "Local vLLM",
          kind: "openai-compatible",
          baseURL: `http://127.0.0.1:${mockUpstream.port}/v1`,
          supportsDiscovery: true,
          staticModels: [{ id: "qwen-static", name: "Qwen", provider: "local-vllm", kind: "language" }],
        }),
      })
      expect(registerDecl.status).toBe(201)

      const pluginsDisk = readFileSync(join(dataDir, "plugins.json"), "utf8")
      expect(pluginsDisk).toContain("local-vllm")

      await server1.close()
      handles.pop()
      expect(pluginDisposedCount).toBe(1)

      const server2 = await startSidecarServer({
        token: TEST_TOKEN,
        dataDir,
        vault,
      })
      handles.push(server2)
      const baseUrl2 = `http://127.0.0.1:${server2.port}`

      const reloadedPlugins = await fetch(`${baseUrl2}/v1/plugins`, {
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      expect(
        ((await reloadedPlugins.json()) as { plugins: ReadonlyArray<{ id: string }> }).plugins.some(
          (p) => p.id === "local-vllm",
        ),
      ).toBe(true)

      const delDecl = await fetch(`${baseUrl2}/v1/plugins/local-vllm`, {
        method: "DELETE",
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      expect(delDecl.status).toBe(200)
      expect(readFileSync(join(dataDir, "plugins.json"), "utf8")).not.toContain("local-vllm")
    } finally {
      await mockUpstream.stop(true)
    }
  })

  test("POST /v1/providers/:providerId/oauth/cancel enforces auth/Origin, closes listeners, blocks late callbacks, preserves secrets, and restores priorStatus", async () => {
    const dataDir = makeTempDataDir()
    const vault = new InMemorySecretVault()
    let releaseTokenExchange: (() => void) | undefined
    let markTokenStarted!: () => void
    const tokenExchangeStarted = new Promise<void>((resolve) => {
      markTokenStarted = resolve
    })

    const mockTokenServer = Bun.serve({
      hostname: "127.0.0.1",
      port: 0,
      async fetch(req): Promise<Response> {
        if (new URL(req.url).pathname === "/oauth/token") {
          markTokenStarted()
          await new Promise<void>((resolveWait) => {
            releaseTokenExchange = resolveWait
          })
          return new Response(
            JSON.stringify({
              access_token: "at-late-should-never-persist",
              refresh_token: "rt-late",
              expires_in: 3600,
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          )
        }
        return new Response("not found", { status: 404 })
      },
    })

    try {
      const server = await startSidecarServer({
        token: TEST_TOKEN,
        dataDir,
        vault,
      })
      handles.push(server)
      const baseUrl = `http://127.0.0.1:${server.port}`
      const tokenUrl = `http://127.0.0.1:${mockTokenServer.port}/oauth/token`

      // 1. Auth (401) and Origin (403) enforcement
      const unauth = await fetch(`${baseUrl}/v1/providers/openai/oauth/cancel`, { method: "POST" })
      expect(unauth.status).toBe(401)
      const badOrigin = await fetch(`${baseUrl}/v1/providers/openai/oauth/cancel`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, Origin: "https://evil.example" },
      })
      expect(badOrigin.status).toBe(403)

      // 2. Disconnected -> OAuth start -> cancel (explicit flowId) -> restores disconnected, closes listener, rejects late callback (410)
      const startDisc = await fetch(`${baseUrl}/v1/providers/openai/oauth/start`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({
          clientId: "cid-1",
          authorizeUrl: "https://auth.example.com/authorize",
          tokenUrl,
        }),
      })
      expect(startDisc.status).toBe(200)
      const discFlow = (await startDisc.json()) as {
        flowId: string
        authorizeUrl: string
        redirectUri: string
      }
      const discState = new URL(discFlow.authorizeUrl).searchParams.get("state") ?? ""

      // Trigger callback and pause inside token exchange, then cancel concurrently -> late exchange must reject (410) and never persist
      const inFlightCallback = fetch(
        `${discFlow.redirectUri}?state=${encodeURIComponent(discState)}&code=late-code`,
      )
      await tokenExchangeStarted

      const cancelDisc = await fetch(`${baseUrl}/v1/providers/openai/oauth/cancel`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({ flowId: discFlow.flowId }),
      })
      expect(cancelDisc.status).toBe(200)
      const cancelDiscJson = (await cancelDisc.json()) as {
        cancelled: boolean
        provider: { status: string }
      }
      expect(cancelDiscJson.cancelled).toBe(true)
      expect(cancelDiscJson.provider.status).toBe("disconnected")

      releaseTokenExchange?.()
      const cbResp = await inFlightCallback
      expect(cbResp.status).toBe(410)
      expect(await vault.getSecret("openai")).toBeNull()

      // Listener is closed after cancel
      await expect(
        fetch(`${discFlow.redirectUri}?state=${encodeURIComponent(discState)}&code=after-close`),
      ).rejects.toBeDefined()

      // Idempotent repeat cancel returns cancelled: false without error
      const idemp = await fetch(`${baseUrl}/v1/providers/openai/oauth/cancel`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({ flowId: discFlow.flowId }),
      })
      expect(idemp.status).toBe(200)
      expect(((await idemp.json()) as { cancelled: boolean }).cancelled).toBe(false)

      // 3. Connected provider -> OAuth start -> cancel (omitted flowId) -> preserves vault secret & restores "connected"
      await fetch(`${baseUrl}/v1/providers/openai/connect`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({ authMode: "apiKey", apiKey: "sk-existing-secret", skipValidation: true }),
      })
      const startConn = await fetch(`${baseUrl}/v1/providers/openai/oauth/start`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({
          clientId: "cid-2",
          authorizeUrl: "https://auth.example.com/authorize",
          tokenUrl,
        }),
      })
      expect(startConn.status).toBe(200)
      const cancelConn = await fetch(`${baseUrl}/v1/providers/openai/oauth/cancel`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      expect(cancelConn.status).toBe(200)
      const cancelConnJson = (await cancelConn.json()) as {
        cancelled: boolean
        provider: { status: string }
      }
      expect(cancelConnJson.cancelled).toBe(true)
      expect(cancelConnJson.provider.status).toBe("connected")
      expect((await vault.getSecret("openai"))?.apiKey).toBe("sk-existing-secret")

      // 4. Error priorStatus restoration (with priorLastError preserved)
      const failValidationServer = Bun.serve({
        hostname: "127.0.0.1",
        port: 0,
        fetch(): Response {
          return new Response(JSON.stringify({ error: { message: "bad key" } }), {
            status: 401,
            headers: { "content-type": "application/json" },
          })
        },
      })
      try {
        await fetch(`${baseUrl}/v1/providers/anthropic/connect`, {
          method: "POST",
          headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
          body: JSON.stringify({
            authMode: "apiKey",
            apiKey: "sk-invalid-for-err",
            baseURL: `http://127.0.0.1:${failValidationServer.port}/v1`,
          }),
        })
      } finally {
        await failValidationServer.stop(true)
      }
      const startErr = await fetch(`${baseUrl}/v1/providers/anthropic/oauth/start`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({
          clientId: "cid-3",
          authorizeUrl: "https://auth.example.com/authorize",
          tokenUrl,
        }),
      })
      expect(startErr.status).toBe(200)
      const cancelErr = await fetch(`${baseUrl}/v1/providers/anthropic/oauth/cancel`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      expect(cancelErr.status).toBe(200)
      const cancelErrJson = (await cancelErr.json()) as {
        cancelled: boolean
        provider: { status: string; lastError?: string }
      }
      expect(cancelErrJson.cancelled).toBe(true)
      expect(cancelErrJson.provider.status).toBe("error")
      expect(cancelErrJson.provider.lastError).toContain("401")

      // 5. Expired priorStatus restoration (set via revoked refresh -> start OAuth -> cancel restores "expired")
      let tokenCallCount = 0
      const okThenRevokeServer = Bun.serve({
        hostname: "127.0.0.1",
        port: 0,
        fetch(): Response {
          tokenCallCount += 1
          if (tokenCallCount === 1) {
            return new Response(
              JSON.stringify({ access_token: "at-exp-1", refresh_token: "rt-exp-1", expires_in: 1 }),
              { status: 200, headers: { "content-type": "application/json" } },
            )
          }
          return new Response(JSON.stringify({ error: "invalid_grant" }), {
            status: 400,
            headers: { "content-type": "application/json" },
          })
        },
      })
      try {
        const s1 = await fetch(`${baseUrl}/v1/providers/anthropic/oauth/start`, {
          method: "POST",
          headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
          body: JSON.stringify({
            clientId: "cid-exp",
            authorizeUrl: "https://auth.example.com/authorize",
            tokenUrl: `http://127.0.0.1:${okThenRevokeServer.port}/token`,
          }),
        })
        const s1Json = (await s1.json()) as { authorizeUrl: string; redirectUri: string }
        const s1State = new URL(s1Json.authorizeUrl).searchParams.get("state") ?? ""
        await fetch(`${s1Json.redirectUri}?state=${encodeURIComponent(s1State)}&code=c1`)

        // Trigger proactive refresh -> 400 invalid_grant transitions anthropic to "expired"
        const expChat = await fetch(`${baseUrl}/v1/chat/stream`, {
          method: "POST",
          headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
          body: JSON.stringify({ provider: "anthropic", model: "claude-sonnet-4", prompt: "trigger refresh" }),
        })
        expect(expChat.status).toBe(401)

        const startExp = await fetch(`${baseUrl}/v1/providers/anthropic/oauth/start`, {
          method: "POST",
          headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
          body: JSON.stringify({
            clientId: "cid-exp",
            authorizeUrl: "https://auth.example.com/authorize",
            tokenUrl,
          }),
        })
        expect(startExp.status).toBe(200)
        const cancelExp = await fetch(`${baseUrl}/v1/providers/anthropic/oauth/cancel`, {
          method: "POST",
          headers: { Authorization: `Bearer ${TEST_TOKEN}` },
        })
        expect(cancelExp.status).toBe(200)
        const cancelExpJson = (await cancelExp.json()) as {
          cancelled: boolean
          provider: { status: string; lastError?: string }
        }
        expect(cancelExpJson.cancelled).toBe(true)
        expect(cancelExpJson.provider.status).toBe("expired")
        expect(cancelExpJson.provider.lastError).toBeTruthy()
      } finally {
        await okThenRevokeServer.stop(true)
      }
    } finally {
      await mockTokenServer.stop(true)
    }
  })
})
