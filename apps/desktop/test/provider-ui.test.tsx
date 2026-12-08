import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

await import("./setup.ts")
const { describe, expect, test } = await import("bun:test")
const { fireEvent, render, waitFor } = await import("@testing-library/react")
const { App } = await import("../src/App.tsx")
import type { SidecarIpcBridge } from "../src/transport/tauri-ipc.ts"
import type {
  DiscoveredModelCatalog,
  ProviderSummary,
  SidecarConnection,
  SidecarStatus,
} from "../src/types/sidecar.ts"

const encoder = new TextEncoder()

const createFetchStub = (
  impl: (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit) => Promise<Response>,
): typeof globalThis.fetch => Object.assign(impl, { preconnect: (): void => {} })

describe("Desktop React Provider Management & Chat Selector UI", () => {
  test("connects API key cleanly, runs OAuth PKCE & Device Code cancel, refreshes models with fallback notice, disconnects, and streams selected model", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50500", token: "tok-ui" }
    const status: SidecarStatus = { state: "running", port: 50500, restartCount: 0, lastError: null }
    const openedUrls: Array<string> = []

    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async (url: string) => {
        openedUrls.push(url)
      },
    }

    let providers: Array<ProviderSummary> = [
      {
        providerId: "openai",
        name: "OpenAI",
        source: "builtin",
        authMode: "none",
        supportedAuthModes: ["apiKey", "oauthPkce", "deviceCode"],
        status: "disconnected",
      },
      {
        providerId: "anthropic",
        name: "Anthropic",
        source: "builtin",
        authMode: "none",
        supportedAuthModes: ["apiKey", "oauthPkce"],
        status: "disconnected",
      },
    ]

    let oauthPolls = 0
    let deviceCancelled = false
    const seenChatPayloads: Array<Record<string, unknown>> = []

    const fetchMock = createFetchStub(async (input, init) => {
      const url = new URL(String(input))
      const method = init?.method ?? "GET"

      if (method === "GET" && url.pathname === "/v1/providers") {
        return new Response(JSON.stringify({ providers }), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      }

      if (method === "GET" && url.pathname === "/v1/plugins") {
        return new Response(JSON.stringify({ plugins: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      }

      if (method === "POST" && url.pathname === "/v1/providers/openai/connect") {
        const body = JSON.parse(String(init?.body ?? "{}")) as { defaultModel?: string }
        providers = providers.map((p) =>
          p.providerId === "openai"
            ? {
                ...p,
                authMode: "apiKey",
                status: "connected",
                defaultModel: body.defaultModel ?? "gpt-4o",
              }
            : p,
        )
        return new Response(JSON.stringify({ provider: providers[0] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      }

      if (method === "POST" && url.pathname === "/v1/providers/openai/disconnect") {
        providers = providers.map((p) =>
          p.providerId === "openai"
            ? {
                ...p,
                authMode: "none",
                status: "disconnected",
              }
            : p,
        )
        return new Response(JSON.stringify({ provider: providers[0] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      }

      if (method === "POST" && url.pathname === "/v1/providers/anthropic/oauth/start") {
        return new Response(
          JSON.stringify({
            flowId: "flow-oauth-1",
            providerId: "anthropic",
            authorizeUrl: "https://auth.anthropic.example/authorize?state=xyz",
            redirectUri: "http://127.0.0.1:59999/callback",
            status: "pending",
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        )
      }

      if (method === "GET" && url.pathname === "/v1/providers/anthropic/oauth/status") {
        oauthPolls += 1
        providers = providers.map((p) =>
          p.providerId === "anthropic"
            ? { ...p, authMode: "oauthPkce", status: "connected", defaultModel: "claude-sonnet-4" }
            : p,
        )
        return new Response(
          JSON.stringify({
            flowId: "flow-oauth-1",
            providerId: "anthropic",
            authorizeUrl: "https://auth.anthropic.example/authorize?state=xyz",
            redirectUri: "http://127.0.0.1:59999/callback",
            status: "authorized",
            provider: providers[1],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        )
      }

      if (method === "POST" && url.pathname === "/v1/providers/openai/device/start") {
        return new Response(
          JSON.stringify({
            flowId: "flow-dev-1",
            providerId: "openai",
            userCode: "CODE-9876",
            verificationUri: "https://auth.openai.example/device",
            intervalSec: 5,
            expiresAt: Date.now() + 60_000,
            status: "pending",
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        )
      }

      if (method === "POST" && url.pathname === "/v1/providers/openai/device/cancel") {
        deviceCancelled = true
        return new Response(JSON.stringify({ cancelled: true }), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      }

      if (method === "GET" && url.pathname === "/v1/providers/anthropic/models") {
        const catalog: DiscoveredModelCatalog = {
          providerId: "anthropic",
          models: [{ id: "claude-sonnet-4", name: "Claude Sonnet 4", provider: "anthropic", kind: "language" }],
          fetchedAt: Date.now(),
          source: "remote",
        }
        return new Response(JSON.stringify(catalog), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      }

      if (
        (method === "GET" && url.pathname === "/v1/providers/openai/models") ||
        (method === "POST" && url.pathname === "/v1/providers/openai/models/refresh")
      ) {
        const isRefresh = method === "POST" || url.searchParams.get("refresh") === "true"
        const catalog: DiscoveredModelCatalog = {
          providerId: "openai",
          models: [
            { id: "gpt-4o", name: "GPT-4o", provider: "openai", kind: "language" },
            { id: "gpt-4o-mini", name: "GPT-4o Mini", provider: "openai", kind: "language" },
          ],
          fetchedAt: Date.now(),
          source: isRefresh ? "static-fallback" : "remote",
          ...(isRefresh ? { warning: "Discovery timed out; showing static models" } : {}),
        }
        return new Response(JSON.stringify(catalog), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      }

      if (method === "POST" && url.pathname === "/v1/chat/stream") {
        seenChatPayloads.push(JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>)
        const sse = new ReadableStream<Uint8Array>({
          start(controller): void {
            controller.enqueue(
              encoder.encode('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Provider chat ok"}\n\n'),
            )
            controller.enqueue(
              encoder.encode('event: finish\ndata: {"type":"finish","finish":{"reason":"stop"}}\n\n'),
            )
            controller.close()
          },
        })
        return new Response(sse, {
          status: 200,
          headers: { "content-type": "text/event-stream" },
        })
      }

      return new Response("not found", { status: 404 })
    })

    const view = render(<App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />)

    await waitFor(() => {
      expect(view.getByText("OpenAI")).toBeTruthy()
      expect(view.getByText("Anthropic")).toBeTruthy()
    })

    // 1. Connect OpenAI via API key and ensure raw key clears from input state cleanly.
    const apiKeyInput = view.getByLabelText(/api key for openai/i) as HTMLInputElement
    fireEvent.change(apiKeyInput, { target: { value: "sk-ui-secret-999" } })
    fireEvent.click(view.getByRole("button", { name: /connect openai/i }))

    await waitFor(() => {
      expect(apiKeyInput.value).toBe("")
      expect(view.getByTestId("provider-status-openai").textContent).toMatch(/connected/i)
    })

    // 2. Refresh OpenAI models and observe static fallback warning notice.
    fireEvent.click(view.getByRole("button", { name: /refresh models for openai/i }))
    await waitFor(() => {
      expect(view.getByText(/Discovery timed out; showing static models/i)).toBeTruthy()
    })

    // 3. Send a chat message using connected OpenAI + discovered model selector in ChatPanel.
    await waitFor(() => {
      const providerSelect = view.getByLabelText(/chat provider/i) as HTMLSelectElement
      expect(providerSelect.value).toBe("openai")
    })
    const modelSelect = view.getByLabelText(/chat model/i) as HTMLSelectElement
    fireEvent.change(modelSelect, { target: { value: "gpt-4o-mini" } })
    fireEvent.change(view.getByLabelText(/prompt/i), { target: { value: "Hello OpenAI" } })
    fireEvent.click(view.getByRole("button", { name: /send/i }))

    await waitFor(() => {
      expect(view.getByText("Provider chat ok")).toBeTruthy()
    })
    expect(seenChatPayloads[0]).toMatchObject({
      provider: "openai",
      model: "gpt-4o-mini",
      prompt: "Hello OpenAI",
    })

    // 4. Trigger OAuth PKCE for Anthropic -> calls openExternalUrl and polls to connected.
    fireEvent.click(view.getByRole("button", { name: /oauth pkce for anthropic/i }))
    await waitFor(() => {
      expect(openedUrls).toContain("https://auth.anthropic.example/authorize?state=xyz")
      expect(oauthPolls).toBeGreaterThanOrEqual(1)
      expect(view.getByTestId("provider-status-anthropic").textContent).toMatch(/connected/i)
    })

    // 5. Disconnect OpenAI, then start and cancel Device Code flow on OpenAI.
    fireEvent.click(view.getByRole("button", { name: /disconnect openai/i }))
    await waitFor(() => {
      expect(view.getByTestId("provider-status-openai").textContent).toMatch(/disconnected/i)
    })

    fireEvent.click(view.getByRole("button", { name: /device code for openai/i }))
    await waitFor(() => {
      expect(view.getByText("CODE-9876")).toBeTruthy()
    })
    fireEvent.click(view.getByRole("button", { name: /cancel device auth/i }))
    await waitFor(() => {
      expect(deviceCancelled).toBe(true)
    })
  })
})
