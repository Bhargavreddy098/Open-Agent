import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

await import("./setup.ts")
const { describe, expect, test } = await import("bun:test")
const { act, fireEvent, render, renderHook, waitFor, within } = await import("@testing-library/react")
const { StrictMode } = await import("react")
const { App } = await import("../src/App.tsx")
const { useModelCatalogs } = await import("../src/features/providers/index.ts")
const { Theme } = await import("@astryxdesign/core/theme")
const { themes, defaultThemeSlug, themeModes } = await import("../src/astryx-themes.ts")
const { PROVIDER_ALIASES_STORAGE_KEY, useProviderAliases } = await import(
  "../src/features/providers/index.ts"
)
import type { SidecarClient, SidecarIpcBridge } from "../src/transport/index.ts"
import type {
  DiscoveredModelCatalog,
  PluginSummary,
  ProviderSummary,
  SidecarConnection,
  SidecarStatus,
} from "../src/contracts/index.ts"

const encoder = new TextEncoder()

const createFetchStub = (
  impl: (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit) => Promise<Response>,
): typeof globalThis.fetch => Object.assign(impl, { preconnect: (): void => {} })

// The provider choice is a Selector dropdown at the top of the Models form. Its
// options render in a portal with the display name plus a status/model-count
// description, so match on normalized text: the label followed by a status word
// (or the full longer label, e.g. "OpenAI Compatible" vs plain "OpenAI").
const normalizeOptionText = (raw: string): string => raw.replace(/[^a-z0-9]/gi, "").toLowerCase()
const PROVIDER_STATUS_WORDS = ["notconfigured", "connected", "connecting", "error", "expired"]

function matchesProviderOption(option: HTMLElement, label: string): boolean {
  const text = normalizeOptionText(option.textContent ?? "")
  const wanted = normalizeOptionText(label)
  return (
    text === wanted ||
    (text.startsWith(wanted) &&
      (wanted.length > 8 || PROVIDER_STATUS_WORDS.some((word) => text.startsWith(wanted + word))))
  )
}

async function openProviderDropdown(
  scope: ReturnType<typeof within>,
): Promise<Array<HTMLElement>> {
  const open = within(document.body).queryAllByRole("option") as Array<HTMLElement>
  if (open.length > 0) return open
  fireEvent.click(scope.getByRole("combobox", { name: /provider/i }))
  return (await within(document.body).findAllByRole("option")) as Array<HTMLElement>
}

async function closeProviderDropdown(scope: ReturnType<typeof within>): Promise<void> {
  if (within(document.body).queryAllByRole("option").length > 0) {
    fireEvent.click(scope.getByRole("combobox", { name: /provider/i }))
  }
}

async function selectProviderByName(
  scope: ReturnType<typeof within>,
  label: string,
): Promise<void> {
  const options = await openProviderDropdown(scope)
  const option = options.find((candidate) => matchesProviderOption(candidate, label))
  expect(option).toBeTruthy()
  fireEvent.click(option!)
}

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
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    const settingsRegion = await view.findByRole("dialog", { name: "Settings" })
    const settingsWithin = within(settingsRegion)

    const getProviderDropdownOptions = async (): Promise<Array<HTMLElement>> => {
      const currentSettings = within(view.getByRole("dialog", { name: "Settings" }))
      const options = await openProviderDropdown(currentSettings)
      await closeProviderDropdown(currentSettings)
      return options
    }

    const selectProviderOption = async (label: string): Promise<void> => {
      const currentSettings = within(view.getByRole("dialog", { name: "Settings" }))
      await selectProviderByName(currentSettings, label)
    }

    // Roster ordering: built-in -> compatible -> plugin, auto-selects first roster entry (OpenAI)
    await waitFor(async () => {
      const options = await getProviderDropdownOptions()
      const expectedLabels = [
        "OpenAI",
        "Anthropic",
        "Google Gemini",
        "OpenAI Compatible",
        "Anthropic Compatible",
        "Zulu Gateway",
      ]
      expect(options).toHaveLength(expectedLabels.length)
      options.forEach((option, index) => {
        expect(matchesProviderOption(option, expectedLabels[index]!)).toBe(true)
      })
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
    await waitFor(() => expect(Boolean(view.queryByRole("dialog", { name: "Settings" }))).toBe(false))
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Work OpenAI / gpt-4o-mini"))

    // Reopen Settings -> fetching models for Anthropic does NOT steal active Work OpenAI / gpt-4o-mini selection!
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    const reopened = await view.findByRole("dialog", { name: "Settings" })
    const reopenedWithin = within(reopened)
    // Auto-selects first connected provider (Work OpenAI) on entry
    expect(reopenedWithin.getByRole("heading", { name: "Work OpenAI" })).toBeTruthy()

    // Switch to Anthropic: PS-02 resets key input, reveal state, errors
    await selectProviderOption("Anthropic")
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
    fireEvent.click(reopenedWithin.getByRole("button", { name: "Close" }))
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Work OpenAI / gpt-4o-mini"))

    // Disconnect Work OpenAI -> falls back cleanly to connected Anthropic without targeting disconnected OpenAI
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    const settings3 = within(await view.findByRole("dialog", { name: "Settings" }))
    await selectProviderOption("Work OpenAI")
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
      expect(settings3.getByRole("heading", { name: "OpenAI" })).toBeTruthy()
    })

    // Return to Chat -> streams cleanly using Anthropic (not disconnected OpenAI)
    fireEvent.click(settings3.getByRole("button", { name: "Close" }))
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Anthropic / claude-sonnet-4"))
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
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )
    const restartedSettings = within(await restarted.findByRole("dialog", { name: "Settings" }))
    await waitFor(() => {
      expect(restartedSettings.getByRole("heading", { name: "Team Claude" })).toBeTruthy()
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
    let oauthCancelCalls = 0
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
      if (url.pathname === "/v1/providers/anthropic/oauth/cancel") {
        oauthCancelCalls += 1
        return Response.json({ cancelled: true, provider: providers[1] })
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
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    const settingsRegion = await view.findByRole("dialog", { name: "Settings" })
    const sw = within(settingsRegion)

    const selectProviderOption = async (label: string): Promise<void> => {
      await selectProviderByName(sw, label)
    }

    // First connected provider (Anthropic) is auto-selected; offers 2 modes
    await waitFor(() => {
      expect(sw.getByRole("heading", { name: "Anthropic" })).toBeTruthy()
    })
    expect(sw.queryByRole("radio", { name: "Device Code" })).toBeNull()
    expect(sw.getByRole("radio", { name: "OAuth 2.0 PKCE" })).toBeTruthy()

    // Google Gemini only supports API key (no switcher radios)
    await selectProviderOption("Google Gemini")
    expect(sw.queryAllByRole("radio")).toHaveLength(0)

    // Back to Anthropic: reject non-HTTPS authorize URL without calling openExternalUrl
    await selectProviderOption("Anthropic")
    fireEvent.click(sw.getByRole("radio", { name: "OAuth 2.0 PKCE" }))
    const saveBtn = sw.getByRole("button", { name: /save & fetch models for/i })
    await waitFor(() => expect(saveBtn.getAttribute("aria-disabled")).not.toBe("true"))
    fireEvent.click(saveBtn)
    await waitFor(() => expect(sw.getByText(/must use https:\/\//i)).toBeTruthy())
    expect(openedUrls).toHaveLength(0)

    // Pending HTTPS OAuth -> cancel calls /oauth/cancel and preserves already-connected Anthropic without disconnecting
    oauthMode = "pending-only"
    fireEvent.click(saveBtn)
    await waitFor(() => expect(openedUrls).toEqual(["https://auth.anthropic.example/authorize?state=1"]))
    fireEvent.click(await sw.findByRole("button", { name: /cancel oauth/i }))
    await waitFor(() => expect(Boolean(sw.queryByText(/waiting for oauth callback/i))).toBe(false))
    expect(oauthCancelCalls).toBe(2)
    expect(disconnectCalled).toBe(false)

    // Successful PKCE flow completes
    oauthMode = "succeed"
    fireEvent.click(saveBtn)
    await waitFor(() => expect(Boolean(sw.queryByText(/waiting for oauth callback/i))).toBe(false))

    // OpenAI Device Code: displays user code + verification URI and cancels cleanly
    await selectProviderOption("OpenAI")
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
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )
    const sw = within(await view.findByRole("dialog", { name: "Settings" }))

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
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    const settingsRegion = await view.findByRole("dialog", { name: "Settings" })
    const sw = within(settingsRegion)
    fireEvent.click(sw.getByRole("button", { name: "Plugins" }))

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

    // Provider appears in the Models dropdown immediately without page reload
    fireEvent.click(sw.getByRole("button", { name: "Models" }))
    await waitFor(async () => {
      const options = await openProviderDropdown(sw)
      expect(options.some((option) => matchesProviderOption(option, "Corp Gateway"))).toBe(true)
    })
    await closeProviderDropdown(sw)

    // Remove with AlertDialog confirmation updates Table & removes from dropdown
    fireEvent.click(sw.getByRole("button", { name: "Plugins" }))
    fireEvent.click(await sw.findByRole("button", { name: "Remove Corp Gateway" }))
    const dialog = await view.findByRole("alertdialog")
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove plugin" }))
    await waitFor(() => expect(sw.getByText(/No plugins registered/i)).toBeTruthy())

    fireEvent.click(sw.getByRole("button", { name: "Models" }))
    await waitFor(async () => {
      const options = await openProviderDropdown(sw)
      expect(options.some((option) => matchesProviderOption(option, "Corp Gateway"))).toBe(false)
    })
    await closeProviderDropdown(sw)
    view.unmount()
  })

  test("renders Sidecar diagnostics panel, serializes restart, handles error/stopped states, and enforces zero-call browser preview (US6)", async () => {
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
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    const sw = within(await view.findByRole("dialog", { name: "Settings" }))
    fireEvent.click(sw.getByRole("button", { name: "Sidecar" }))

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
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={previewIpc} fetchImpl={previewFetch} defaultProvidersOpen={true} />
      </Theme>,
    )
    const psw = within(await preview.findByRole("dialog", { name: "Settings" }))
    fireEvent.click(psw.getByRole("button", { name: "Sidecar" }))
    expect(psw.getAllByText("Browser preview").length).toBeGreaterThanOrEqual(1)
    expect(psw.getByText("Unavailable")).toBeTruthy()
    expect(psw.getByText("Unavailable in browser preview")).toBeTruthy()
    expect(psw.queryByRole("button", { name: "Restart Sidecar" })).toBeNull()
    fireEvent.click(psw.getByRole("button", { name: "Plugins" }))
    expect(psw.getAllByText("Browser preview").length).toBeGreaterThanOrEqual(1)
    expect(previewIpcCalls).toBe(0)
    expect(previewFetchCalls).toBe(0)
    preview.unmount()
  })

  test("tracks per-provider OAuth and Device Code auth sessions at App level across Back to Chat and provider switching", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50550", token: "tok-app-auth" }
    const status: SidecarStatus = { state: "running", port: 50550, restartCount: 0, lastError: null }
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
    ]

    let anthropicOAuthAuthorized = false
    let anthropicCancelCalls = 0
    let openaiDeviceCancelCalls = 0
    let anthropicModelFetches = 0

    const fetchMock = createFetchStub(async (input) => {
      const url = new URL(String(input))
      if (url.pathname === "/v1/providers") return Response.json({ providers })
      if (url.pathname === "/v1/providers/anthropic/oauth/start") {
        providers = providers.map((p) => (p.providerId === "anthropic" ? { ...p, status: "connecting" } : p))
        return Response.json({
          flowId: "flow-ant-app",
          providerId: "anthropic",
          authorizeUrl: "https://auth.anthropic.example/authorize?state=app",
          redirectUri: "http://127.0.0.1:59001/callback",
          status: "pending",
        })
      }
      if (url.pathname === "/v1/providers/anthropic/oauth/status") {
        if (anthropicOAuthAuthorized) {
          providers = providers.map((p) =>
            p.providerId === "anthropic"
              ? { ...p, status: "connected", authMode: "oauthPkce", defaultModel: "claude-sonnet-4" }
              : p,
          )
        }
        return Response.json({
          flowId: "flow-ant-app",
          providerId: "anthropic",
          authorizeUrl: "https://auth.anthropic.example/authorize?state=app",
          redirectUri: "http://127.0.0.1:59001/callback",
          status: anthropicOAuthAuthorized ? "authorized" : "pending",
          ...(anthropicOAuthAuthorized ? { provider: providers[1] } : {}),
        })
      }
      if (url.pathname === "/v1/providers/anthropic/oauth/cancel") {
        anthropicCancelCalls += 1
        providers = providers.map((p) => (p.providerId === "anthropic" ? { ...p, status: "disconnected" } : p))
        return Response.json({ cancelled: true, provider: providers[1] })
      }
      if (
        url.pathname === "/v1/providers/anthropic/models" ||
        url.pathname === "/v1/providers/anthropic/models/refresh"
      ) {
        anthropicModelFetches += 1
        return Response.json({
          providerId: "anthropic",
          models: [{ id: "claude-sonnet-4", provider: "anthropic", kind: "language" }],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      if (url.pathname === "/v1/providers/openai/device/start") {
        providers = providers.map((p) => (p.providerId === "openai" ? { ...p, status: "connecting" } : p))
        return Response.json({
          flowId: "flow-oai-dev",
          providerId: "openai",
          userCode: "APP-TRACK",
          verificationUri: "https://auth.openai.example/device",
          intervalSec: 1,
          expiresAt: Date.now() + 60_000,
          status: "pending",
        })
      }
      if (url.pathname === "/v1/providers/openai/device/status") {
        return Response.json({
          flowId: "flow-oai-dev",
          providerId: "openai",
          userCode: "APP-TRACK",
          verificationUri: "https://auth.openai.example/device",
          intervalSec: 1,
          expiresAt: Date.now() + 60_000,
          status: "pending",
        })
      }
      if (url.pathname === "/v1/providers/openai/device/cancel") {
        openaiDeviceCancelCalls += 1
        providers = providers.map((p) => (p.providerId === "openai" ? { ...p, status: "disconnected" } : p))
        return Response.json({ cancelled: true })
      }
      return new Response("not found", { status: 404 })
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    const selectProviderOption = async (sw: ReturnType<typeof within>, label: string): Promise<void> => {
      await selectProviderByName(sw, label)
    }

    let sw = within(await view.findByRole("dialog", { name: "Settings" }))
    await waitFor(() =>
      expect(
        sw.getByRole("button", { name: /save & fetch models for/i }).getAttribute("aria-disabled"),
      ).not.toBe("true"),
    )

    // Start Device Code on OpenAI
    await selectProviderOption(sw, "OpenAI")
    fireEvent.click(sw.getByRole("radio", { name: "Device Code" }))
    fireEvent.click(sw.getByRole("button", { name: /save & fetch models for/i }))
    await waitFor(() => expect(sw.getByText("APP-TRACK")).toBeTruthy())

    // Switch to Anthropic -> start OAuth PKCE concurrently
    await selectProviderOption(sw, "Anthropic")
    fireEvent.click(sw.getByRole("radio", { name: "OAuth 2.0 PKCE" }))
    fireEvent.click(sw.getByRole("button", { name: /save & fetch models for/i }))
    await waitFor(() => expect(sw.getByText(/waiting for oauth callback/i)).toBeTruthy())

    // Switching back to OpenAI preserves its pending Device Code flow
    await selectProviderOption(sw, "OpenAI")
    expect(sw.getByText("APP-TRACK")).toBeTruthy()

    // Close Settings ("Back to Chat") while both auth flows are active
    fireEvent.click(sw.getByRole("button", { name: "Close" }))
    await view.findByLabelText("Conversation")

    // Backend completes Anthropic OAuth while Settings is closed -> App-level polling imports models into Chat!
    anthropicOAuthAuthorized = true
    await waitFor(() => expect(anthropicModelFetches).toBeGreaterThanOrEqual(1), { timeout: 2000 })
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Anthropic / claude-sonnet-4"))

    // Reopen Settings -> Anthropic reflects Connected, OpenAI still resumes pending Device Code flow
    fireEvent.click(within(view.getByLabelText("Navigation")).getByRole("button", { name: /settings/i }))
    sw = within(await view.findByRole("dialog", { name: "Settings" }))
    await selectProviderOption(sw, "Anthropic")
    expect(sw.queryByText(/waiting for oauth callback/i)).toBeNull()
    expect(sw.getAllByText(/Connected/).length).toBeGreaterThanOrEqual(1)

    await selectProviderOption(sw, "OpenAI")
    expect(sw.getByText("APP-TRACK")).toBeTruthy()
    fireEvent.click(sw.getByRole("button", { name: /cancel device auth/i }))
    await waitFor(() => expect(openaiDeviceCancelCalls).toBe(1))
    expect(anthropicCancelCalls).toBe(0)
    view.unmount()
  })

  test("surfaces explicit ProviderLoadStatus error with Retry UX in both Chat empty state and Settings Models", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50560", token: "tok-load-err" }
    const status: SidecarStatus = { state: "running", port: 50560, restartCount: 0, lastError: null }
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
    }

    let shouldFail = true
    let listCalls = 0
    const providers: ReadonlyArray<ProviderSummary> = [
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

    const fetchMock = createFetchStub(async (input) => {
      const url = new URL(String(input))
      if (url.pathname === "/v1/providers") {
        listCalls += 1
        if (shouldFail) {
          return new Response(
            JSON.stringify({ error: { code: "LOAD_FAILED", message: "Sidecar vault unavailable" } }),
            { status: 500, headers: { "Content-Type": "application/json" } },
          )
        }
        return Response.json({ providers })
      }
      if (url.pathname === "/v1/providers/openai/models") {
        return Response.json({
          providerId: "openai",
          models: [{ id: "gpt-4o", provider: "openai", kind: "language" }],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      return new Response("not found", { status: 404 })
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )

    // Chat empty state shows explicit error + Retry instead of zero-connected-providers copy
    expect(await view.findByText(/could not load providers/i)).toBeTruthy()
    expect(view.getByText(/sidecar vault unavailable/i)).toBeTruthy()
    expect(view.queryByText(/connect a provider and select a model in settings/i)).toBeNull()
    expect(view.getByRole("button", { name: "Retry" })).toBeTruthy()

    // Settings -> Models also shows distinct load error + working Retry
    fireEvent.click(within(view.getByLabelText("Navigation")).getByRole("button", { name: /settings/i }))
    const sw = within(await view.findByRole("dialog", { name: "Settings" }))
    expect(sw.getByText(/could not load providers/i)).toBeTruthy()
    expect(within(sw.getByRole("tabpanel", { name: "Models" })).getByText(/sidecar vault unavailable/i)).toBeTruthy()

    shouldFail = false
    const callsBeforeRetry = listCalls
    fireEvent.click(sw.getByRole("button", { name: "Retry" }))
    await waitFor(() => expect(listCalls).toBeGreaterThan(callsBeforeRetry))
    await waitFor(() => expect(sw.queryByText(/could not load providers/i)).toBeNull())
    expect(await sw.findByText("gpt-4o")).toBeTruthy()

    // Return to Chat -> target is ready and error is gone
    fireEvent.click(sw.getByRole("button", { name: "Close" }))
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("OpenAI / gpt-4o"))
    view.unmount()
  })

  test("shares single-flight catalog promises, supersedes on forced refresh, and ignores stale resolutions/rejections after disconnect, removal, or restart", async () => {
    interface Deferred<T> {
      readonly promise: Promise<T>
      readonly resolve: (value: T) => void
      readonly reject: (reason?: unknown) => void
    }
    const defer = <T,>(): Deferred<T> => {
      let resolve!: (value: T) => void
      let reject!: (reason?: unknown) => void
      const promise = new Promise<T>((res, rej) => {
        resolve = res
        reject = rej
      })
      return { promise, resolve, reject }
    }

    const calls: Array<{ providerId: string; refresh: boolean; deferred: Deferred<DiscoveredModelCatalog> }> = []
    const mockClient = {
      listProviderModels: async (providerId: string, refresh = false) => {
        const deferred = defer<DiscoveredModelCatalog>()
        calls.push({ providerId, refresh, deferred })
        return deferred.promise
      },
    } as SidecarClient

    const { result, unmount } = renderHook(() => useModelCatalogs(mockClient))

    // 1. Concurrent non-forced callers share the same in-flight promise (1 request)
    let p1!: Promise<DiscoveredModelCatalog | undefined>
    let p2!: Promise<DiscoveredModelCatalog | undefined>
    act(() => {
      p1 = result.current.loadCatalog("openai", false)
      p2 = result.current.loadCatalog("openai", false)
    })
    expect(calls).toHaveLength(1)
    expect(p1).toBe(p2)

    const cat1: DiscoveredModelCatalog = {
      providerId: "openai",
      models: [{ id: "gpt-4o", provider: "openai", kind: "language" }],
      fetchedAt: 100,
      source: "cache",
    }
    await act(async () => {
      calls[0]!.deferred.resolve(cat1)
      expect(await p1).toEqual(cat1)
      expect(await p2).toEqual(cat1)
    })
    expect(result.current.catalogs.openai?.catalog).toEqual(cat1)

    // 2. Forced refresh supersedes older pending request; stale resolution returns undefined without mutating state
    let staleP!: Promise<DiscoveredModelCatalog | undefined>
    let forcedP!: Promise<DiscoveredModelCatalog | undefined>
    act(() => {
      staleP = result.current.loadCatalog("openai", false)
      forcedP = result.current.loadCatalog("openai", true)
    })
    expect(calls).toHaveLength(3)
    expect(calls[1]!.refresh).toBe(false)
    expect(calls[2]!.refresh).toBe(true)

    const forcedCat: DiscoveredModelCatalog = {
      providerId: "openai",
      models: [{ id: "gpt-4.1", provider: "openai", kind: "language" }],
      fetchedAt: 200,
      source: "remote",
    }
    await act(async () => {
      calls[2]!.deferred.resolve(forcedCat)
      expect(await forcedP).toEqual(forcedCat)
    })
    await act(async () => {
      calls[1]!.deferred.resolve({
        providerId: "openai",
        models: [{ id: "stale-old", provider: "openai", kind: "language" }],
        fetchedAt: 50,
        source: "cache",
      })
      expect(await staleP).toBeUndefined()
    })
    expect(result.current.catalogs.openai?.catalog).toEqual(forcedCat)

    // 3. Stale rejection after disconnect/plugin removal (clearCatalog) returns undefined and does not set error
    let disconnectP!: Promise<DiscoveredModelCatalog | undefined>
    act(() => {
      disconnectP = result.current.loadCatalog("openai", true)
      result.current.clearCatalog("openai")
    })
    await act(async () => {
      calls[3]!.deferred.reject(new Error("Stale disconnect error"))
      expect(await disconnectP).toBeUndefined()
    })
    expect(result.current.catalogs.openai).toBeUndefined()

    // 4. Stale resolution after sidecar restart (clearAllCatalogs) returns undefined and does not resurrect catalog
    let restartP!: Promise<DiscoveredModelCatalog | undefined>
    act(() => {
      restartP = result.current.loadCatalog("anthropic", false)
      result.current.clearAllCatalogs()
    })
    await act(async () => {
      calls[4]!.deferred.resolve({
        providerId: "anthropic",
        models: [{ id: "claude-old", provider: "anthropic", kind: "language" }],
        fetchedAt: 300,
        source: "remote",
      })
      expect(await restartP).toBeUndefined()
    })
    expect(result.current.catalogs.anthropic).toBeUndefined()
    unmount()
  })

  test("keeps provider alias updates pure outside state updaters and surfaces a non-blocking warning on storage failure", async () => {
    let setItemCalls = 0
    const origStorageDesc = Object.getOwnPropertyDescriptor(globalThis, "localStorage")
    const origStorage = globalThis.localStorage
    const backing = new Map<string, string>()
    const failingStorage: Storage = {
      get length() {
        return backing.size
      },
      clear() {
        backing.clear()
      },
      getItem(key: string) {
        return backing.get(key) ?? null
      },
      key(index: number) {
        return Array.from(backing.keys())[index] ?? null
      },
      removeItem(key: string) {
        backing.delete(key)
      },
      setItem(key: string, value: string) {
        setItemCalls += 1
        if (key === PROVIDER_ALIASES_STORAGE_KEY) {
          throw new Error("QuotaExceededError")
        }
        backing.set(key, value)
      },
    }
    Object.defineProperty(globalThis, "localStorage", {
      value: failingStorage,
      configurable: true,
      writable: true,
    })

    try {
      const strictHook = renderHook(() => useProviderAliases(), {
        wrapper: ({ children }) => <StrictMode>{children}</StrictMode>,
      })
      act(() => {
        const res = strictHook.result.current.commitAlias("openai", "Primary Gateway")
        expect(res).toEqual({ ok: true, alias: "Primary Gateway" })
      })
      expect(setItemCalls).toBe(1)
      expect(strictHook.result.current.aliases.openai).toBe("Primary Gateway")
      expect(strictHook.result.current.persistenceWarning).toBeTruthy()
      strictHook.unmount()

      // UI renders non-blocking warning while still allowing Save & Fetch Models to succeed
      const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50570", token: "tok-alias-warn" }
      const status: SidecarStatus = { state: "running", port: 50570, restartCount: 0, lastError: null }
      const ipc: SidecarIpcBridge = {
        getSidecarConnection: async () => conn,
        getSidecarStatus: async () => status,
        restartSidecar: async () => conn,
        openExternalUrl: async () => {},
      }
      let providers: ReadonlyArray<ProviderSummary> = [
        {
          providerId: "openai",
          name: "OpenAI",
          source: "builtin",
          authMode: "none",
          supportedAuthModes: ["apiKey"],
          status: "disconnected",
        },
      ]
      const fetchMock = createFetchStub(async (input) => {
        const url = new URL(String(input))
        if (url.pathname === "/v1/providers") return Response.json({ providers })
        if (url.pathname === "/v1/providers/openai/connect") {
          providers = [{ ...providers[0]!, authMode: "apiKey", status: "connected", defaultModel: "gpt-4o" }]
          return Response.json({ provider: providers[0] })
        }
        if (url.pathname === "/v1/providers/openai/models/refresh") {
          return Response.json({
            providerId: "openai",
            models: [{ id: "gpt-4o", provider: "openai", kind: "language" }],
            fetchedAt: Date.now(),
            source: "remote",
          })
        }
        return new Response("not found", { status: 404 })
      })

      const view = render(
        <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
          <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
        </Theme>,
      )
      const sw = within(await view.findByRole("dialog", { name: "Settings" }))
      await waitFor(() =>
        expect(
          sw.getByRole("button", { name: /save & fetch models for/i }).getAttribute("aria-disabled"),
        ).not.toBe("true"),
      )

      const nameInput = sw.getByLabelText("Provider Name") as HTMLInputElement
      fireEvent.change(nameInput, { target: { value: "Alias Fail Test" } })
      fireEvent.blur(nameInput)
      expect(await sw.findByText(/could not save provider display name/i)).toBeTruthy()

      fireEvent.change(sw.getByLabelText(/api key for openai/i, { selector: "input" }), {
        target: { value: "sk-still-works" },
      })
      fireEvent.click(sw.getByRole("button", { name: /save & fetch models for/i }))
      expect(await sw.findByText("gpt-4o")).toBeTruthy()
      view.unmount()
    } finally {
      if (origStorageDesc) {
        Object.defineProperty(globalThis, "localStorage", origStorageDesc)
      } else {
        Object.defineProperty(globalThis, "localStorage", {
          value: origStorage,
          configurable: true,
          writable: true,
        })
      }
    }
  })

  test("preserves App-owned manual provider selection in Settings across Back to Chat and reopen", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50580", token: "tok-manual-sel" }
    const status: SidecarStatus = { state: "running", port: 50580, restartCount: 0, lastError: null }
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
    }

    const providers: ReadonlyArray<ProviderSummary> = [
      {
        providerId: "openai",
        name: "OpenAI",
        source: "builtin",
        authMode: "apiKey",
        supportedAuthModes: ["apiKey"],
        status: "connected",
        defaultModel: "gpt-4o",
      },
      {
        providerId: "anthropic",
        name: "Anthropic",
        source: "builtin",
        authMode: "none",
        supportedAuthModes: ["apiKey"],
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
    ]

    const fetchMock = createFetchStub(async (input) => {
      const url = new URL(String(input))
      if (url.pathname === "/v1/providers") return Response.json({ providers })
      if (url.pathname === "/v1/providers/openai/models") {
        return Response.json({
          providerId: "openai",
          models: [{ id: "gpt-4o", provider: "openai", kind: "language" }],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      return new Response("not found", { status: 404 })
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} defaultProvidersOpen={true} />
      </Theme>,
    )

    let sw = within(await view.findByRole("dialog", { name: "Settings" }))
    await waitFor(() => expect(sw.getByRole("heading", { name: "OpenAI" })).toBeTruthy())

    // Manually select Google Gemini in Settings
    await selectProviderByName(sw, "Google Gemini")
    await waitFor(() => expect(sw.getByRole("heading", { name: "Google Gemini" })).toBeTruthy())

    // Close Settings ("Back to Chat") and reopen Settings -> manual selection ("Google Gemini") must remain!
    fireEvent.click(sw.getByRole("button", { name: "Close" }))
    await view.findByLabelText("Conversation")
    fireEvent.click(within(view.getByLabelText("Navigation")).getByRole("button", { name: /settings/i }))
    sw = within(await view.findByRole("dialog", { name: "Settings" }))
    expect(sw.getByRole("heading", { name: "Google Gemini" })).toBeTruthy()
    view.unmount()
  })
})
