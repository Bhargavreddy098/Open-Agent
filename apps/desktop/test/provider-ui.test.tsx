import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

await import("./setup.ts")
const { describe, expect, test } = await import("bun:test")
const { fireEvent, render, waitFor, within } = await import("@testing-library/react")
const { App } = await import("../src/App.tsx")
const { Theme } = await import("@astryxdesign/core/theme")
const { themes, defaultThemeSlug } = await import("../src/astryx-themes.ts")
const { PROVIDER_ALIASES_STORAGE_KEY } = await import("../src/provider-aliases.ts")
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
  test("auto-selects first connected or first roster provider, persists aliases cleanly with corrupt fallback, hides/clears API key, prevents selection stealing, Use in Chat works, and disconnects safely", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50500", token: "tok-ui" }
    const status: SidecarStatus = { state: "running", port: 50500, restartCount: 0, lastError: null }

    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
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
      {
        providerId: "google",
        name: "Google Gemini",
        source: "builtin",
        authMode: "none",
        supportedAuthModes: ["apiKey"],
        status: "disconnected",
      },
      {
        providerId: "openai-compatible",
        name: "OpenAI Compatible",
        source: "builtin",
        authMode: "none",
        supportedAuthModes: ["apiKey"],
        status: "disconnected",
      },
      {
        providerId: "anthropic-compatible",
        name: "Anthropic Compatible",
        source: "builtin",
        authMode: "none",
        supportedAuthModes: ["apiKey"],
        status: "disconnected",
      },
      {
        providerId: "z-gw",
        name: "Zulu Gateway",
        source: "plugin",
        authMode: "none",
        supportedAuthModes: ["apiKey"],
        status: "disconnected",
      },
    ]

    const connectBodies: Array<Record<string, unknown>> = []
    const plugins: PluginSummary[] = []
    const seenChatPayloads: Array<Record<string, unknown>> = []

    const fetchMock = createFetchStub(async (input, init) => {
      const url = new URL(String(input))
      const method = init?.method ?? "GET"

      if (method === "GET" && url.pathname === "/v1/providers") {
        return Response.json({ providers })
      }
      if (method === "GET" && url.pathname === "/v1/plugins") {
        return Response.json({ plugins })
      }
      if (method === "POST" && url.pathname === "/v1/providers/openai/connect") {
        connectBodies.push(JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>)
        providers = providers.map((p) =>
          p.providerId === "openai"
            ? { ...p, authMode: "apiKey", status: "connected", defaultModel: "gpt-4o" }
            : p,
        )
        return Response.json({ provider: providers[0] })
      }
      if (method === "POST" && url.pathname === "/v1/providers/anthropic/connect") {
        connectBodies.push(JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>)
        providers = providers.map((p) =>
          p.providerId === "anthropic"
            ? { ...p, authMode: "apiKey", status: "connected", defaultModel: "claude-sonnet-4" }
            : p,
        )
        return Response.json({ provider: providers[1] })
      }
      if (method === "POST" && url.pathname === "/v1/providers/openai/disconnect") {
        providers = providers.map((p) => {
          if (p.providerId !== "openai") return p
          const { defaultModel: _removed, ...rest } = p
          return { ...rest, authMode: "none", status: "disconnected" }
        })
        return Response.json({ provider: providers[0] })
      }
      if (
        (method === "GET" && url.pathname === "/v1/providers/openai/models") ||
        (method === "POST" && url.pathname === "/v1/providers/openai/models/refresh")
      ) {
        const catalog: DiscoveredModelCatalog = {
          providerId: "openai",
          models: [
            { id: "gpt-4o", name: "GPT-4o", provider: "openai", kind: "language" },
            { id: "gpt-4o-mini", name: "GPT-4o Mini", provider: "openai", kind: "language" },
          ],
          fetchedAt: Date.now(),
          source: "remote",
        }
        return Response.json(catalog)
      }
      if (
        (method === "GET" && url.pathname === "/v1/providers/anthropic/models") ||
        (method === "POST" && url.pathname === "/v1/providers/anthropic/models/refresh")
      ) {
        const catalog: DiscoveredModelCatalog = {
          providerId: "anthropic",
          models: [
            { id: "claude-sonnet-4", name: "Claude Sonnet 4", provider: "anthropic", kind: "language" },
          ],
          fetchedAt: Date.now(),
          source: "remote",
        }
        return Response.json(catalog)
      }
      if (method === "POST" && url.pathname === "/v1/chat/stream") {
        seenChatPayloads.push(JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>)
        const sse = new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(
              encoder.encode('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Stream ok"}\n\n'),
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

    // Seed corrupt alias storage first: must fall back cleanly to canonical names without crashing
    globalThis.localStorage.setItem(PROVIDER_ALIASES_STORAGE_KEY, "{not-valid-json")

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    const settingsRegion = await view.findByRole("region", { name: "Settings" })
    const settingsWithin = within(settingsRegion)

    const getProviderDropdownIds = async (): Promise<Array<string | null>> => {
      const currentSettings = within(view.getByRole("region", { name: "Settings" }))
      const trigger = currentSettings.getByRole("combobox", { name: /provider/i })
      fireEvent.click(trigger)
      const listbox = await view.findByRole("listbox")
      const ids = Array.from(listbox.querySelectorAll("[data-provider-id]")).map((el) =>
        el.getAttribute("data-provider-id"),
      )
      fireEvent.click(trigger)
      return ids
    }

    const selectProviderOption = async (providerId: string): Promise<void> => {
      const currentSettings = within(view.getByRole("region", { name: "Settings" }))
      fireEvent.click(currentSettings.getByRole("combobox", { name: /provider/i }))
      const listbox = await view.findByRole("listbox")
      const marker = listbox.querySelector(`[data-provider-id="${providerId}"]`) as HTMLElement | null
      const option = marker?.closest('[role="option"]') as HTMLElement | null
      expect(option).toBeTruthy()
      fireEvent.click(option!)
    }

    // Roster ordering: built-in -> compatible -> plugin, auto-selects first roster entry (OpenAI)
    await waitFor(async () => {
      expect(await getProviderDropdownIds()).toEqual([
        "openai",
        "anthropic",
        "google",
        "openai-compatible",
        "anthropic-compatible",
        "z-gw",
      ])
    })
    expect(settingsWithin.getByRole("heading", { name: "OpenAI" })).toBeTruthy()

    // Direct visibility without accordion: Provider Name, Base URL, and masked API key with reveal toggle
    const nameInput = settingsWithin.getByLabelText(/provider name/i) as HTMLInputElement
    const keyInput = settingsWithin.getByLabelText(/api key for openai/i, {
      selector: "input",
    }) as HTMLInputElement
    expect(keyInput.type).toBe("password")
    fireEvent.click(settingsWithin.getByRole("button", { name: "Show API key" }))
    expect(keyInput.type).toBe("text")
    fireEvent.click(settingsWithin.getByRole("button", { name: "Hide API key" }))
    expect(keyInput.type).toBe("password")

    // Wait until sidecar runtime reaches Ready before submitting
    const saveButton = settingsWithin.getByRole("button", { name: /save & fetch models for/i })
    await waitFor(() => expect(saveButton.getAttribute("aria-disabled")).not.toBe("true"))

    // Edit display alias & commit on Save & Fetch Models (never sent to connectApiKey)
    fireEvent.change(nameInput, { target: { value: "Work OpenAI" } })
    fireEvent.change(keyInput, { target: { value: "sk-secret-openai" } })
    fireEvent.click(saveButton)

    await waitFor(() => {
      expect(keyInput.value).toBe("")
      expect(settingsWithin.getByText(/stored in operating system vault/i)).toBeTruthy()
    })
    expect(settingsWithin.getByRole("heading", { name: "Work OpenAI" })).toBeTruthy()
    expect(connectBodies[0]).toEqual({ authMode: "apiKey", apiKey: "sk-secret-openai" })
    expect(settingsWithin.getByText("gpt-4o")).toBeTruthy()
    expect(settingsWithin.getByText("gpt-4o-mini")).toBeTruthy()

    // Use in Chat selects specific model and returns directly to Chat
    fireEvent.click(settingsWithin.getByRole("button", { name: /use gpt-4o-mini in chat/i }))
    await waitFor(() => expect(Boolean(view.queryByRole("region", { name: "Settings" }))).toBe(false))
    expect(within(view.container.querySelector("header")!).getByText("Work OpenAI / gpt-4o-mini")).toBeTruthy()

    // Reopen Settings -> fetching models for Anthropic does NOT steal active Work OpenAI / gpt-4o-mini selection!
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    const reopened = await view.findByRole("region", { name: "Settings" })
    const reopenedWithin = within(reopened)
    // Auto-selects first connected provider (Work OpenAI) on entry
    expect(reopenedWithin.getByRole("heading", { name: "Work OpenAI" })).toBeTruthy()

    // Switch to Anthropic: PS-02 resets key input, reveal state, errors
    await selectProviderOption("anthropic")
    expect(
      (
        reopenedWithin.getByLabelText(/api key for anthropic/i, {
          selector: "input",
        }) as HTMLInputElement
      ).value,
    ).toBe("")
    fireEvent.change(
      reopenedWithin.getByLabelText(/api key for anthropic/i, { selector: "input" }),
      {
        target: { value: "sk-ant-123" },
      },
    )
    fireEvent.click(reopenedWithin.getByRole("button", { name: /save & fetch models for anthropic/i }))
    await waitFor(() => expect(reopenedWithin.getByText("claude-sonnet-4")).toBeTruthy())

    // Return to Chat -> selection remained Work OpenAI / gpt-4o-mini
    fireEvent.click(reopenedWithin.getByRole("button", { name: /Back to Chat/i }))
    expect(within(view.container.querySelector("header")!).getByText("Work OpenAI / gpt-4o-mini")).toBeTruthy()

    // Disconnect Work OpenAI -> falls back cleanly to connected Anthropic without targeting disconnected OpenAI
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    const settings3 = within(await view.findByRole("region", { name: "Settings" }))
    await selectProviderOption("openai")
    fireEvent.click(settings3.getByRole("button", { name: /disconnect work openai/i }))
    const confirmDialog = await view.findByRole("alertdialog")
    fireEvent.click(within(confirmDialog).getByRole("button", { name: "Disconnect" }))
    await waitFor(() => {
      expect(Boolean(settings3.queryByText("gpt-4o-mini"))).toBe(false)
      expect(Boolean(view.queryByRole("alertdialog"))).toBe(false)
    })

    // Clear alias restores canonical name
    const clearName = settings3.getByLabelText(/provider name/i) as HTMLInputElement
    fireEvent.change(clearName, { target: { value: "   " } })
    fireEvent.blur(clearName)
    await waitFor(() => {
      const h2 = view.container.querySelector("h2")
      expect(h2?.textContent).toBe("OpenAI")
    })

    // Return to Chat -> streams cleanly using Anthropic (not disconnected OpenAI)
    fireEvent.click(settings3.getByRole("button", { name: /Back to Chat/i }))
    expect(within(view.container.querySelector("header")!).getByText("Anthropic / claude-sonnet-4")).toBeTruthy()
    fireEvent.change(view.getByLabelText(/prompt/i), { target: { value: "After disconnect" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(view.getByText("Stream ok")).toBeTruthy())
    expect(seenChatPayloads[0]).toEqual({
      provider: "anthropic",
      model: "claude-sonnet-4",
      prompt: "After disconnect",
    })

    // Unmount and remount verifies alias survives restart when persisted
    view.unmount()
    globalThis.localStorage.setItem(
      PROVIDER_ALIASES_STORAGE_KEY,
      JSON.stringify({ version: 1, aliases: { anthropic: "Team Claude" } }),
    )
    const restarted = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )
    const restartedSettings = within(await restarted.findByRole("region", { name: "Settings" }))
    await waitFor(() => {
      const h2 = restarted.container.querySelector("h2")
      expect(h2?.textContent).toBe("Team Claude")
    })
    expect(restartedSettings.getByRole("heading", { name: "Team Claude" })).toBeTruthy()
    restarted.unmount()
  })

  test("filters supported auth modes, validates HTTPS PKCE launches, preserves prior connections on cancel, supports Device Code cancel, and displays zero tokens (US3)", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50510", token: "tok-auth" }
    const status: SidecarStatus = { state: "running", port: 50510, restartCount: 0, lastError: null }
    const openedUrls: Array<string> = []
    let oauthMode: "bad-url" | "pending-only" | "succeed" = "bad-url"
    let deviceCancelled = false
    let disconnectCalled = false

    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async (url) => {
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
        authMode: "oauthPkce",
        supportedAuthModes: ["apiKey", "oauthPkce"],
        status: "connected",
        defaultModel: "claude-sonnet-4",
      },
      {
        providerId: "google",
        name: "Google Gemini",
        source: "builtin",
        authMode: "none",
        supportedAuthModes: ["apiKey"],
        status: "disconnected",
      },
    ]

    const fetchMock = createFetchStub(async (input) => {
      const url = new URL(String(input))
      if (url.pathname === "/v1/providers") return Response.json({ providers })
      if (url.pathname === "/v1/providers/anthropic/models") {
        return Response.json({
          providerId: "anthropic",
          models: [{ id: "claude-sonnet-4", provider: "anthropic", kind: "language" }],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      if (url.pathname === "/v1/providers/anthropic/disconnect") {
        disconnectCalled = true
        return Response.json({ provider: providers[1] })
      }
      if (url.pathname === "/v1/providers/anthropic/oauth/start") {
        return Response.json({
          flowId: "flow-oauth-ant",
          providerId: "anthropic",
          authorizeUrl:
            oauthMode === "bad-url"
              ? "http://insecure.example/authorize"
              : "https://auth.anthropic.example/authorize?state=1",
          redirectUri: "http://127.0.0.1:59999/callback",
          status: "pending",
        })
      }
      if (url.pathname === "/v1/providers/anthropic/oauth/status") {
        if (oauthMode === "pending-only") {
          return Response.json({
            flowId: "flow-oauth-ant",
            providerId: "anthropic",
            authorizeUrl: "https://auth.anthropic.example/authorize?state=1",
            redirectUri: "http://127.0.0.1:59999/callback",
            status: "pending",
          })
        }
        providers = providers.map((p) =>
          p.providerId === "anthropic" ? { ...p, authMode: "oauthPkce", status: "connected" } : p,
        )
        return Response.json({
          flowId: "flow-oauth-ant",
          providerId: "anthropic",
          authorizeUrl: "https://auth.anthropic.example/authorize?state=1",
          redirectUri: "http://127.0.0.1:59999/callback",
          status: "authorized",
          provider: providers[1],
        })
      }
      if (url.pathname === "/v1/providers/openai/device/start") {
        return Response.json({
          flowId: "flow-dev-1",
          providerId: "openai",
          userCode: "CODE-9876",
          verificationUri: "https://auth.openai.example/device",
          intervalSec: 5,
          expiresAt: Date.now() + 60_000,
          status: "pending",
        })
      }
      if (url.pathname === "/v1/providers/openai/device/status") {
        return Response.json({
          flowId: "flow-dev-1",
          providerId: "openai",
          userCode: "CODE-9876",
          verificationUri: "https://auth.openai.example/device",
          intervalSec: 5,
          expiresAt: Date.now() + 60_000,
          status: "pending",
        })
      }
      if (url.pathname === "/v1/providers/openai/device/cancel") {
        deviceCancelled = true
        return Response.json({ cancelled: true })
      }
      return new Response("not found", { status: 404 })
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    const settingsRegion = await view.findByRole("region", { name: "Settings" })
    const sw = within(settingsRegion)

    const selectProviderOption = async (providerId: string): Promise<void> => {
      fireEvent.click(sw.getByRole("combobox", { name: /provider/i }))
      const listbox = await view.findByRole("listbox")
      const marker = listbox.querySelector(`[data-provider-id="${providerId}"]`) as HTMLElement | null
      const option = marker?.closest('[role="option"]') as HTMLElement | null
      expect(option).toBeTruthy()
      fireEvent.click(option!)
    }

    // First connected provider (Anthropic) is auto-selected; offers 2 modes
    await waitFor(() => {
      expect(view.container.querySelector("h2")?.textContent).toBe("Anthropic")
    })
    expect(sw.queryByRole("radio", { name: "Device Code" })).toBeNull()
    expect(sw.getByRole("radio", { name: "OAuth 2.0 PKCE" })).toBeTruthy()

    // Google Gemini only supports API key (no switcher radios)
    await selectProviderOption("google")
    expect(sw.queryAllByRole("radio")).toHaveLength(0)

    // Back to Anthropic: reject non-HTTPS authorize URL without calling openExternalUrl
    await selectProviderOption("anthropic")
    fireEvent.click(sw.getByRole("radio", { name: "OAuth 2.0 PKCE" }))
    const saveBtn = sw.getByRole("button", { name: /save & fetch models for/i })
    await waitFor(() => expect(saveBtn.getAttribute("aria-disabled")).not.toBe("true"))
    fireEvent.click(saveBtn)
    await waitFor(() => expect(sw.getByText(/must use https:\/\//i)).toBeTruthy())
    expect(openedUrls).toHaveLength(0)

    // Pending HTTPS OAuth -> cancel preserves already-connected Anthropic without disconnecting
    oauthMode = "pending-only"
    fireEvent.click(saveBtn)
    await waitFor(() => expect(openedUrls).toEqual(["https://auth.anthropic.example/authorize?state=1"]))
    fireEvent.click(await sw.findByRole("button", { name: /cancel oauth/i }))
    await waitFor(() => expect(Boolean(sw.queryByText(/waiting for oauth callback/i))).toBe(false))
    expect(disconnectCalled).toBe(false)

    // Successful PKCE flow completes
    oauthMode = "succeed"
    fireEvent.click(saveBtn)
    await waitFor(() => expect(Boolean(sw.queryByText(/waiting for oauth callback/i))).toBe(false))

    // OpenAI Device Code: displays user code + verification URI and cancels cleanly
    await selectProviderOption("openai")
    fireEvent.click(sw.getByRole("radio", { name: "Device Code" }))
    fireEvent.click(sw.getByRole("button", { name: /save & fetch models for/i }))
    await waitFor(() => {
      expect(sw.getByText("CODE-9876")).toBeTruthy()
      expect(sw.getByText("https://auth.openai.example/device")).toBeTruthy()
    })
    fireEvent.click(sw.getByRole("button", { name: /cancel device auth/i }))
    await waitFor(() => expect(deviceCancelled).toBe(true))
    expect(view.container.textContent).not.toContain("tok-auth")
    view.unmount()
  })

  test("enforces provenance tags (Live/Cached/Static fallback), forced refresh, fallback warnings, empty catalogs, and disconnect clearing (US4)", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50520", token: "tok-prov" }
    const status: SidecarStatus = { state: "running", port: 50520, restartCount: 0, lastError: null }
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
    }

    let providers: Array<ProviderSummary> = [
      {
        providerId: "openai",
        name: "OpenAI",
        source: "builtin",
        authMode: "apiKey",
        supportedAuthModes: ["apiKey"],
        status: "connected",
        defaultModel: "gpt-4o",
      },
    ]
    let mode: "cache" | "fallback" | "empty" = "cache"
    let refreshPostCount = 0

    const fetchMock = createFetchStub(async (input, init) => {
      const url = new URL(String(input))
      const method = init?.method ?? "GET"
      if (url.pathname === "/v1/providers") return Response.json({ providers })
      if (method === "POST" && url.pathname === "/v1/providers/openai/disconnect") {
        providers = [{ ...providers[0]!, authMode: "none", status: "disconnected" }]
        return Response.json({ provider: providers[0] })
      }
      if (url.pathname === "/v1/providers/openai/models" || url.pathname === "/v1/providers/openai/models/refresh") {
        if (method === "POST") refreshPostCount += 1
        if (mode === "cache") {
          return Response.json({
            providerId: "openai",
            models: [{ id: "gpt-4o", provider: "openai", kind: "language" }],
            fetchedAt: Date.now(),
            source: "cache",
          })
        }
        if (mode === "fallback") {
          return Response.json({
            providerId: "openai",
            models: [{ id: "gpt-4o-mini", provider: "openai", kind: "language" }],
            fetchedAt: Date.now(),
            source: "static-fallback",
            warning: "Remote discovery failed; using static fallback",
          })
        }
        return Response.json({
          providerId: "openai",
          models: [],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      return new Response("not found", { status: 404 })
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )
    const sw = within(await view.findByRole("region", { name: "Settings" }))

    // Initial cache hit renders single "Cached" provenance tag
    await waitFor(() => expect(sw.getByText("Cached")).toBeTruthy())
    expect(sw.queryByText("Live")).toBeNull()
    expect(sw.queryByText("Static fallback")).toBeNull()

    // Manual refresh forces POST /models/refresh -> fallback warning leaves models usable
    mode = "fallback"
    fireEvent.click(sw.getByRole("button", { name: /refresh models for/i }))
    await waitFor(() => {
      expect(refreshPostCount).toBe(1)
      expect(sw.getByText("Static fallback")).toBeTruthy()
      expect(sw.getByText("Remote discovery failed; using static fallback")).toBeTruthy()
      expect(sw.getByRole("button", { name: /use gpt-4o-mini in chat/i })).toBeTruthy()
    })

    // Zero-model discovery renders explicit empty state
    mode = "empty"
    fireEvent.click(sw.getByRole("button", { name: /refresh models for/i }))
    await waitFor(() => expect(sw.getByText(/no models were returned/i)).toBeTruthy())

    // Disconnect clears catalog
    mode = "cache"
    fireEvent.click(sw.getByRole("button", { name: /refresh models for/i }))
    await waitFor(() => expect(sw.getByText("gpt-4o")).toBeTruthy())
    fireEvent.click(sw.getByRole("button", { name: /disconnect openai/i }))
    fireEvent.click(within(await view.findByRole("alertdialog")).getByRole("button", { name: "Disconnect" }))
    await waitFor(() => expect(Boolean(sw.queryByText("gpt-4o"))).toBe(false))
    view.unmount()
  })

  test("manages declarative plugins via Table with inline validation, duplicate rejection, confirmation, and roster sync (US5)", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50530", token: "tok-plug" }
    const status: SidecarStatus = { state: "running", port: 50530, restartCount: 0, lastError: null }
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
    }

    let providers: Array<ProviderSummary> = []
    let plugins: Array<PluginSummary> = []
    let registerCalls = 0

    const fetchMock = createFetchStub(async (input, init) => {
      const url = new URL(String(input))
      const method = init?.method ?? "GET"
      if (method === "GET" && url.pathname === "/v1/providers") return Response.json({ providers })
      if (method === "GET" && url.pathname === "/v1/plugins") return Response.json({ plugins })
      if (method === "POST" && url.pathname === "/v1/plugins") {
        registerCalls += 1
        const body = JSON.parse(String(init?.body ?? "{}")) as {
          id: string
          name: string
          kind: string
          baseURL: string
          supportsDiscovery?: boolean
        }
        const created: PluginSummary = {
          id: body.id,
          name: body.name,
          kind: body.kind,
          supportedAuthModes: ["apiKey"],
          supportsDiscovery: Boolean(body.supportsDiscovery),
          initialized: true,
        }
        plugins = [...plugins, created]
        providers = [
          ...providers,
          {
            providerId: body.id,
            name: body.name,
            source: "plugin",
            authMode: "none",
            supportedAuthModes: ["apiKey"],
            status: "disconnected",
            baseURL: body.baseURL,
          },
        ]
        return Response.json({ plugin: created })
      }
      if (method === "DELETE" && url.pathname.startsWith("/v1/plugins/")) {
        const targetId = decodeURIComponent(url.pathname.slice("/v1/plugins/".length))
        plugins = plugins.filter((p) => p.id !== targetId)
        providers = providers.filter((p) => p.providerId !== targetId)
        return Response.json({ unloaded: true })
      }
      return new Response("not found", { status: 404 })
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    const settingsRegion = await view.findByRole("region", { name: "Settings" })
    const sw = within(settingsRegion)
    fireEvent.click(sw.getByRole("tab", { name: "Plugins" }))

    // Empty state renders inline form directly (no extra click needed)
    expect(await sw.findByText(/No plugins registered/i)).toBeTruthy()
    const registerBtn = sw.getByRole("button", { name: "Register plugin" })
    await waitFor(() => expect(registerBtn.getAttribute("aria-disabled")).not.toBe("true"))

    // Validation: invalid ID rejected inline before POST
    fireEvent.change(sw.getByLabelText(/Plugin ID/i), { target: { value: "Bad_ID!" } })
    fireEvent.change(sw.getByLabelText(/Plugin name/i), { target: { value: "Bad Gateway" } })
    fireEvent.change(sw.getByLabelText(/Plugin base URL/i), { target: { value: "https://gateway.example/v1" } })
    fireEvent.click(registerBtn)
    expect(await sw.findByText(/Plugin ID must match/i)).toBeTruthy()
    expect(registerCalls).toBe(0)

    // Validation: ID exceeding 48 chars rejected inline
    fireEvent.change(sw.getByLabelText(/Plugin ID/i), { target: { value: "a".repeat(49) } })
    fireEvent.click(registerBtn)
    expect(await sw.findByText(/at most 48 characters/i)).toBeTruthy()
    expect(registerCalls).toBe(0)

    // Valid registration populates Table and updates provider roster
    fireEvent.change(sw.getByLabelText(/Plugin ID/i), { target: { value: "corp-gateway" } })
    fireEvent.change(sw.getByLabelText(/Plugin name/i), { target: { value: "Corp Gateway" } })
    fireEvent.change(sw.getByLabelText(/Plugin base URL/i), { target: { value: "https://gateway.example/v1" } })
    fireEvent.click(registerBtn)

    await waitFor(() => {
      expect(registerCalls).toBe(1)
      expect(sw.getByRole("table")).toBeTruthy()
      expect(sw.getByText("Corp Gateway")).toBeTruthy()
      expect(sw.getByText("corp-gateway")).toBeTruthy()
      expect(sw.getByText("Loaded")).toBeTruthy()
    })

    // Duplicate ID rejected inline when expanding collapsible form
    fireEvent.click(sw.getByRole("button", { name: "Register a plugin" }))
    fireEvent.change(sw.getByLabelText(/Plugin ID/i), { target: { value: "corp-gateway" } })
    fireEvent.change(sw.getByLabelText(/Plugin name/i), { target: { value: "Duplicate" } })
    fireEvent.change(sw.getByLabelText(/Plugin base URL/i), { target: { value: "https://dup.example/v1" } })
    fireEvent.click(sw.getByRole("button", { name: "Register plugin" }))
    expect(await sw.findByText(/already registered/i)).toBeTruthy()
    expect(registerCalls).toBe(1)

    // Provider appears in Models dropdown immediately without page reload
    fireEvent.click(sw.getByRole("tab", { name: "Models" }))
    fireEvent.click(sw.getByRole("combobox", { name: /provider/i }))
    const listboxAfterRegister = await view.findByRole("listbox")
    expect(listboxAfterRegister.querySelector('[data-provider-id="corp-gateway"]')).toBeTruthy()
    fireEvent.click(sw.getByRole("combobox", { name: /provider/i }))

    // Remove with AlertDialog confirmation updates Table & removes from dropdown
    fireEvent.click(sw.getByRole("tab", { name: "Plugins" }))
    fireEvent.click(await sw.findByRole("button", { name: "Remove Corp Gateway" }))
    const dialog = await view.findByRole("alertdialog")
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove plugin" }))
    await waitFor(() => expect(sw.getByText(/No plugins registered/i)).toBeTruthy())

    fireEvent.click(sw.getByRole("tab", { name: "Models" }))
    fireEvent.click(sw.getByRole("combobox", { name: /provider/i }))
    const listboxAfterRemove = await view.findByRole("listbox")
    expect(listboxAfterRemove.querySelector('[data-provider-id="corp-gateway"]')).toBeNull()
    view.unmount()
  })

  test("renders Sidecar diagnostics table, serializes restart, handles error/stopped states, and enforces zero-call browser preview (US6)", async () => {
    let conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50540", token: "tok-s1" }
    let status: SidecarStatus = { state: "error", port: null, restartCount: 2, lastError: "Sidecar exited unexpectedly" }
    let resolveRestart!: (value: SidecarConnection) => void
    let restartCalls = 0

    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => {
        restartCalls += 1
        return new Promise<SidecarConnection>((resolve) => {
          resolveRestart = (nextConn) => {
            conn = nextConn
            status = { state: "running", port: 50541, restartCount: 3, lastError: null }
            resolve(nextConn)
          }
        })
      },
      openExternalUrl: async () => {},
    }

    const fetchMock = createFetchStub(async (input) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/providers") return Response.json({ providers: [] })
      return new Response("not found", { status: 404 })
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    const sw = within(await view.findByRole("region", { name: "Settings" }))
    fireEvent.click(sw.getByRole("tab", { name: "Sidecar" }))

    await waitFor(() => {
      expect(sw.getByText("Error")).toBeTruthy()
      expect(sw.getByText("Sidecar exited unexpectedly")).toBeTruthy()
      expect(sw.getByText("HTTP + SSE · loopback")).toBeTruthy()
    })

    // Restart from error state and verify serialization while in flight
    const restartBtn = sw.getByRole("button", { name: "Restart Sidecar" })
    fireEvent.click(restartBtn)
    fireEvent.click(restartBtn)
    expect(restartCalls).toBe(1)
    expect(sw.getByText("Restarting")).toBeTruthy()

    resolveRestart({ baseUrl: "http://127.0.0.1:50541", token: "tok-s2" })
    await waitFor(() => {
      expect(sw.getByText("Ready")).toBeTruthy()
      expect(sw.getByText("127.0.0.1:50541")).toBeTruthy()
      expect(sw.getByText("3")).toBeTruthy()
    })
    view.unmount()

    // Browser preview zero-call check across Sidecar & Plugins
    let previewIpcCalls = 0
    let previewFetchCalls = 0
    const previewIpc: SidecarIpcBridge = {
      isBrowserPreview: true,
      getSidecarConnection: async () => {
        previewIpcCalls += 1
        throw new Error("Should not call")
      },
      getSidecarStatus: async () => {
        previewIpcCalls += 1
        throw new Error("Should not call")
      },
      restartSidecar: async () => {
        previewIpcCalls += 1
        throw new Error("Should not call")
      },
      openExternalUrl: async () => {
        previewIpcCalls += 1
      },
    }
    const previewFetch = createFetchStub(async () => {
      previewFetchCalls += 1
      return new Response(null, { status: 500 })
    })

    const preview = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={previewIpc} fetchImpl={previewFetch} defaultProvidersOpen={true} />
      </Theme>,
    )
    const psw = within(await preview.findByRole("region", { name: "Settings" }))
    fireEvent.click(psw.getByRole("tab", { name: "Sidecar" }))
    expect(psw.getAllByText("Browser preview").length).toBeGreaterThanOrEqual(1)
    expect(psw.getByText("Unavailable")).toBeTruthy()
    expect(psw.getByText("Unavailable in browser preview")).toBeTruthy()
    expect(psw.queryByRole("button", { name: "Restart Sidecar" })).toBeNull()
    fireEvent.click(psw.getByRole("tab", { name: "Plugins" }))
    expect(psw.getAllByText("Browser preview").length).toBeGreaterThanOrEqual(1)
    expect(previewIpcCalls).toBe(0)
    expect(previewFetchCalls).toBe(0)
    preview.unmount()
  })
})
