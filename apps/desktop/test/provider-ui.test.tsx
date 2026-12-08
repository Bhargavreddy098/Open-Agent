import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

await import("./setup.ts")
const { describe, expect, test } = await import("bun:test")
const { fireEvent, render, waitFor, within } = await import("@testing-library/react")
const { App } = await import("../src/App.tsx")
const { Theme } = await import("@astryxdesign/core/theme")
const { themes, defaultThemeSlug } = await import("../src/astryx-themes.ts")
import type { SidecarIpcBridge } from "../src/transport/tauri-ipc.ts"
import type {
  DiscoveredModelCatalog,
  PluginSummary,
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
    let plugins: PluginSummary[] = []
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
        return new Response(JSON.stringify({ plugins }), {
          status: 200,
          headers: { "content-type": "application/json" },
        })
      }

      if (method === "POST" && url.pathname === "/v1/plugins") {
        const body = JSON.parse(String(init?.body)) as PluginSummary & { baseURL: string }
        expect(body.baseURL).toBe("https://gateway.example/v1")
        const plugin: PluginSummary = {
          id: body.id, name: body.name, kind: body.kind, supportsDiscovery: body.supportsDiscovery,
          supportedAuthModes: ["apiKey"], initialized: true,
        }
        plugins.push(plugin)
        return Response.json({ plugin })
      }

      if (method === "DELETE" && url.pathname === "/v1/plugins/gateway") {
        plugins = []
        return Response.json({ unloaded: true })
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

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    // The Settings view opens exclusively (Chat sidebar & panel are not mounted) and auto-selects first provider (OpenAI)
    const settingsView = await view.findByRole("dialog", { name: "Settings" })
    expect(view.queryByLabelText("Navigation")).toBeNull()
    expect(view.queryByLabelText("Conversation")).toBeNull()
    const settingsWithin = within(settingsView)
    expect(settingsWithin.getByRole("heading", { name: "OpenAI" })).toBeTruthy()

    // 1. Connect OpenAI via API key and ensure raw key clears from input state cleanly.
    // Find the OpenAI provider in the provider column (nav with aria-label="Providers")
    const providerColumn = settingsWithin.getByLabelText("Providers")
    const openaiProviderBtn = within(providerColumn).getByRole("button", { name: "Not configured OpenAI" })
    fireEvent.click(openaiProviderBtn)

    const apiKeyInput = settingsWithin.getByLabelText(/api key for openai/i) as HTMLInputElement
    fireEvent.change(apiKeyInput, { target: { value: "sk-ui-secret-999" } })
    fireEvent.click(settingsWithin.getByRole("button", { name: /save & fetch models for openai/i }))

    await waitFor(() => {
      expect(apiKeyInput.value).toBe("")
      // Check if provider shows as connected - look at the provider button in sidebar
      const updatedOpenaiBtn = within(providerColumn).getByRole("button", { name: /connected OpenAI/ })
      expect(updatedOpenaiBtn).toBeTruthy()
    })

    // 2. Refresh OpenAI models and observe static fallback warning notice.
    // Wait for models to be loaded (the save & fetch models triggers a refresh)
    // Then click the refresh button again to see the fallback warning
    await waitFor(() => {
      const refresh = settingsWithin.getByRole("button", { name: /refresh models for openai/i })
      expect(refresh.hasAttribute("aria-disabled")).toBe(false)
      fireEvent.click(refresh)
    })
    await waitFor(() => {
      expect(settingsWithin.getByText(/Discovery timed out; showing static models/i)).toBeTruthy()
    })

    // Close settings via Back to Chat button
    fireEvent.click(settingsWithin.getByRole("button", { name: /Back to Chat/i }))

    await waitFor(() => {
      expect(view.queryByRole("dialog", { name: "Settings" })).toBeNull()
    })

    // 3. Send a chat message using connected OpenAI + discovered model selector in ChatPanel.
    await waitFor(() => {
      const modelButton = view.getByRole("button", { name: /select model/i })
      expect(modelButton).toBeTruthy()
    })

    fireEvent.keyDown(window, { key: "/", ctrlKey: true })

    const pickerDialog = await waitFor(() =>
      view.getByRole("dialog", { name: /select model and provider/i }),
    )

    const search = within(pickerDialog).getByRole("searchbox")
    fireEvent.change(search, { target: { value: "mini" } })
    expect(within(pickerDialog).getByRole("button", { name: /gpt-4o-mini/i })).toBeTruthy()
    fireEvent.keyDown(search, { key: "Enter" })

    await waitFor(() => {
      expect(view.queryByRole("dialog", { name: /select model and provider/i })).toBeNull()
    })

    fireEvent.change(view.getByLabelText(/prompt/i), { target: { value: "Hello OpenAI" } })
    fireEvent.click(view.getByLabelText("Send"))

    await waitFor(() => {
      expect(view.getByText("Provider chat ok")).toBeTruthy()
    })
    expect(seenChatPayloads[0]).toEqual({
      provider: "openai",
      model: "gpt-4o-mini",
      prompt: "Hello OpenAI",
    })
    const prompt = view.getByLabelText(/prompt/i)
    fireEvent.change(prompt, { target: { value: "Follow up" } })
    fireEvent.keyDown(prompt, { key: "Enter" })
    await waitFor(() => expect(seenChatPayloads[1]).toEqual({
      provider: "openai",
      model: "gpt-4o-mini",
      messages: [
        { role: "user", content: "Hello OpenAI" },
        { role: "assistant", content: "Provider chat ok" },
        { role: "user", content: "Follow up" },
      ],
    }))

    // 4. Open Settings, select Anthropic, trigger OAuth PKCE -> calls openExternalUrl and polls to connected.
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    await waitFor(() => {
      expect(view.getByRole("dialog", { name: "Settings" })).toBeTruthy()
    })
    const reopenedSettings = view.getByRole("dialog", { name: "Settings" })
    const reopenedSettingsWithin = within(reopenedSettings)
    const reopenedProviderColumn = reopenedSettingsWithin.getByLabelText("Providers")
    fireEvent.click(within(reopenedProviderColumn).getByRole("button", { name: /disconnected Anthropic/ }))

    // Select OAuth 2.0 PKCE segment
    fireEvent.click(reopenedSettingsWithin.getByRole("radio", { name: "OAuth 2.0 PKCE" }))
    fireEvent.click(reopenedSettingsWithin.getByRole("button", { name: /save & fetch models for anthropic/i }))
    await waitFor(() => {
      expect(openedUrls).toContain("https://auth.anthropic.example/authorize?state=xyz")
      expect(oauthPolls).toBeGreaterThanOrEqual(1)
      const updatedAnthropicBtn = within(reopenedProviderColumn).getByRole("button", { name: /connected Anthropic/ })
      expect(updatedAnthropicBtn).toBeTruthy()
    })

    // 5. Select OpenAI, disconnect it, then start and cancel Device Code flow on OpenAI.
    fireEvent.click(within(reopenedProviderColumn).getByRole("button", { name: /connected OpenAI/ }))
    fireEvent.click(reopenedSettingsWithin.getByRole("button", { name: /disconnect openai/i }))
    const confirmation = await view.findByRole("alertdialog")
    fireEvent.click(within(confirmation).getByRole("button", { name: "Disconnect" }))
    await waitFor(() => {
      const updatedOpenaiBtn = within(reopenedProviderColumn).getByRole("button", { name: /disconnected OpenAI/ })
      expect(updatedOpenaiBtn).toBeTruthy()
    })

    // Select Device Code option cleanly
    fireEvent.click(reopenedSettingsWithin.getByRole("radio", { name: "Device Code" }))
    fireEvent.click(reopenedSettingsWithin.getByRole("button", { name: /save & fetch models for openai/i }))
    await waitFor(() => {
      expect(reopenedSettingsWithin.getByText(/CODE-9876/)).toBeTruthy()
    })
    fireEvent.click(reopenedSettingsWithin.getByRole("button", { name: /cancel device auth/i }))
    await waitFor(() => {
      expect(deviceCancelled).toBe(true)
    })

    // 6. Test Plugins tab
    fireEvent.click(reopenedSettingsWithin.getByRole("tab", { name: "Plugins" }))
    expect(await reopenedSettingsWithin.findByText("No plugins registered")).toBeTruthy()
    fireEvent.click(reopenedSettingsWithin.getByRole("button", { name: "Register a plugin" }))
    fireEvent.change(reopenedSettingsWithin.getByLabelText(/Plugin ID/i), { target: { value: "gateway" } })
    fireEvent.change(reopenedSettingsWithin.getByLabelText(/Plugin name/i), { target: { value: "Gateway" } })
    fireEvent.change(reopenedSettingsWithin.getByLabelText(/Plugin base URL/i), { target: { value: "https://gateway.example/v1" } })
    fireEvent.click(reopenedSettingsWithin.getByRole("button", { name: "Register plugin" }))
    const remove = await reopenedSettingsWithin.findByRole("button", { name: "Remove Gateway" })
    expect(reopenedSettingsWithin.getByText("Loaded")).toBeTruthy()
    fireEvent.click(remove)
    expect(await reopenedSettingsWithin.findByText("No plugins registered")).toBeTruthy()
  })
})