import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

const { cleanupDesktopTest } = await import("./setup.ts")
const { afterEach } = await import("bun:test")
afterEach(cleanupDesktopTest)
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
  ProviderSummary,
  SidecarConnection,
  SidecarStatus,
} from "../src/contracts/index.ts"

const createFetchStub = (
  impl: (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit) => Promise<Response>,
): typeof globalThis.fetch => Object.assign(impl, { preconnect: (): void => { } })
describe("Provider settings", () => {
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
      openExternalUrl: async () => { },
    }

    const fetchMock = createFetchStub(async (input) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/provider-connections") return Response.json({ connections: [] })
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
    fireEvent.click(psw.getByRole("button", { name: "Models & Providers" }))
    expect(psw.getAllByText("Browser preview").length).toBeGreaterThanOrEqual(1)
    expect(previewIpcCalls).toBe(0)
    expect(previewFetchCalls).toBe(0)
    preview.unmount()
  })

  test("surfaces explicit ProviderLoadStatus error with Retry UX in both Chat empty state and Settings Models", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50560", token: "tok-load-err" }
    const status: SidecarStatus = { state: "running", port: 50560, restartCount: 0, lastError: null }
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => { },
    }

    let shouldFail = true
    let listCalls = 0
    const providers: ReadonlyArray<ProviderSummary> = [
      {
        providerId: "bifrost",
        name: "Bifrost",
        source: "builtin",
        authMode: "apiKey",
        supportedAuthModes: ["apiKey"],
        status: "connected",
        defaultModel: "gpt-4o",
      },
    ]

    const fetchMock = createFetchStub(async (input) => {
      const url = new URL(String(input))
      if (url.pathname === "/v1/provider-connections") {
        listCalls += 1
        if (shouldFail) {
          return new Response(
            JSON.stringify({ error: { code: "LOAD_FAILED", message: "Sidecar vault unavailable" } }),
            { status: 500, headers: { "Content-Type": "application/json" } },
          )
        }
        return Response.json({ connections: providers.map(connectionFixture) })
      }
      if (url.pathname === "/v1/provider-connections/bifrost/models") {
        return Response.json({
          stale: false, providerId: "bifrost",
          models: [{ id: "gpt-4o", provider: "bifrost", kind: "language" }],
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
    expect(view.getByText(/secure storage/i)).toBeTruthy()
    expect(view.queryByText(/connect a provider and select a model in settings/i)).toBeNull()
    expect(view.getByRole("button", { name: "Retry" })).toBeTruthy()

    // Settings -> Models also shows distinct load error + working Retry
    fireEvent.click(within(view.getByLabelText("Navigation")).getByRole("button", { name: /settings/i }))
    const sw = within(await view.findByRole("dialog", { name: "Settings" }))
    expect(sw.getByText(/could not load providers/i)).toBeTruthy()
    expect(within(sw.getByRole("tabpanel", { name: "Models & Providers" })).getByText(/secure storage/i)).toBeTruthy()

    shouldFail = false
    const callsBeforeRetry = listCalls
    fireEvent.click(sw.getByRole("button", { name: "Retry" }))
    await waitFor(() => expect(listCalls).toBeGreaterThan(callsBeforeRetry))
    await waitFor(() => expect(sw.queryByText(/could not load providers/i)).toBeNull())
    fireEvent.click(await sw.findByText("Show models"))
    fireEvent.click(await sw.findByText("gpt-4o"))

    // Return to Chat -> target is ready and error is gone
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o"))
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
      p1 = result.current.loadCatalog("bifrost", false)
      p2 = result.current.loadCatalog("bifrost", false)
    })
    expect(calls).toHaveLength(1)
    expect(p1).toBe(p2)

    const cat1: DiscoveredModelCatalog = {
      providerId: "bifrost",
      models: [{ id: "gpt-4o", provider: "bifrost", kind: "language" }],
      fetchedAt: 100,
      source: "cache",
    }
    await act(async () => {
      calls[0]!.deferred.resolve(cat1)
      expect(await p1).toEqual(cat1)
      expect(await p2).toEqual(cat1)
    })
    expect(result.current.catalogs.bifrost?.catalog).toEqual(cat1)

    // 2. Forced refresh supersedes older pending request; stale resolution returns undefined without mutating state
    let staleP!: Promise<DiscoveredModelCatalog | undefined>
    let forcedP!: Promise<DiscoveredModelCatalog | undefined>
    act(() => {
      staleP = result.current.loadCatalog("bifrost", false)
      forcedP = result.current.loadCatalog("bifrost", true)
    })
    expect(calls).toHaveLength(3)
    expect(calls[1]!.refresh).toBe(false)
    expect(calls[2]!.refresh).toBe(true)

    const forcedCat: DiscoveredModelCatalog = {
      providerId: "bifrost",
      models: [{ id: "gpt-4.1", provider: "bifrost", kind: "language" }],
      fetchedAt: 200,
      source: "remote",
    }
    await act(async () => {
      calls[2]!.deferred.resolve(forcedCat)
      expect(await forcedP).toEqual(forcedCat)
    })
    await act(async () => {
      calls[1]!.deferred.resolve({
        providerId: "bifrost",
        models: [{ id: "stale-old", provider: "bifrost", kind: "language" }],
        fetchedAt: 50,
        source: "cache",
      })
      expect(await staleP).toBeUndefined()
    })
    expect(result.current.catalogs.bifrost?.catalog).toEqual(forcedCat)

    // 3. Stale rejection after disconnect/plugin removal (clearCatalog) returns undefined and does not set error
    let disconnectP!: Promise<DiscoveredModelCatalog | undefined>
    act(() => {
      disconnectP = result.current.loadCatalog("bifrost", true)
      result.current.clearCatalog("bifrost")
    })
    await act(async () => {
      calls[3]!.deferred.reject(new Error("Stale disconnect error"))
      expect(await disconnectP).toBeUndefined()
    })
    expect(result.current.catalogs.bifrost).toBeUndefined()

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
        const res = strictHook.result.current.commitAlias("bifrost", "Primary Gateway")
        expect(res).toEqual({ ok: true, alias: "Primary Gateway" })
      })
      expect(setItemCalls).toBe(1)
      expect(strictHook.result.current.aliases.bifrost).toBe("Primary Gateway")
      expect(strictHook.result.current.persistenceWarning).toBeTruthy()
      strictHook.unmount()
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

})

function connectionFixture(p: { providerId: string; name: string; status: string }) {
  return { id: p.providerId, displayName: p.name, providerId: "openai", status: p.status, kind: "builtin", modelIds: ["gpt-4o"] }
}

test("custom connection uses the live catalog and never replays a lost creation response", async () => {
  const conn = { baseUrl: "http://127.0.0.1:50000", token: "test" }
  const ipc: SidecarIpcBridge = {
    getSidecarConnection: async () => conn, restartSidecar: async () => conn,
    getSidecarStatus: async () => ({ state: "running", restartCount: 0 }), openExternalUrl: async () => { },
  }
  const sent: unknown[] = []
  const fetchImpl = createFetchStub(async (url, init) => {
    if (String(url).endsWith("/catalog")) return Response.json({
      providers: [
        { id: "azure", displayName: "Azure", kind: "builtin", configured: true },
        { id: "openai", displayName: "OpenAI", kind: "builtin", configured: true },
      ]
    })
    if (init?.method === "POST") {
      sent.push(JSON.parse(String(init.body)))
      throw new Error("response lost")
    }
    return Response.json({ connections: [] })
  })
  const view = render(<Theme theme={themes[defaultThemeSlug]} mode="system">
    <App ipc={ipc} fetchImpl={fetchImpl} defaultProvidersOpen />
  </Theme>)
  try {
    const sw = within(await view.findByRole("dialog", { name: "Settings" }))
    const additionalSetup = await sw.findByRole("button", {
      name: /Additional setup required/,
    })

    expect(
      additionalSetup.getAttribute("aria-expanded"),
    ).toBe("false")

    fireEvent.click(additionalSetup)

    expect(
      additionalSetup.getAttribute("aria-expanded"),
    ).toBe("true")

    const azure = await sw.findByRole("button", {
      name: /Azure/,
    })
    expect(azure.hasAttribute("disabled") || azure.getAttribute("aria-disabled") === "true").toBe(true)
    expect(sw.getByRole("button", { name: "OpenAI" })).toBeTruthy()
    fireEvent.click(sw.getByRole("button", { name: /Add Custom Provider/ }))
    for (const [label, value] of [["Provider identifier", "router"], ["Display name", "My Router"],
    ["Base URL", "https://example.com"], ["API key", "private-fixture"]] as const) {
      fireEvent.change(sw.getByLabelText(label), { target: { value } })
    }
    fireEvent.click(sw.getByRole("button", { name: "Connect & Fetch Models" }))
    await sw.findByText(/Could not confirm/)
    expect(sent).toEqual([{
      providerId: "router", displayName: "My Router", baseURL: "https://example.com",
      customBaseProvider: "openai", apiKey: "private-fixture"
    }])
    expect(sw.queryByLabelText("API key")).toBeNull()
    expect(view.container.innerHTML).not.toContain("private-fixture")
  } finally { view.unmount() }
})

test("same-name models stay bound to the selected connection and reject stale or removed models", async () => {
  const { resolveEffectiveChatTarget } = await import("../src/features/chat/index.ts")
  const { buildProviderRoster } = await import("../src/features/providers/index.ts")
  const roster = buildProviderRoster(["a", "b"].map(providerId => ({
    name: providerId, providerId, status: "connected", authMode: "apiKey", supportedAuthModes: ["apiKey"], source: "builtin",
  })), {})
  const entry = (provider: string) => ({
    isLoading: false, catalog: {
      providerId: provider, fetchedAt: 1, source: "remote" as const,
      models: [{ provider, id: "same", kind: "language" as const }]
    }
  })
  const catalogs = { a: entry("a"), b: entry("b") }
  const selection = { provider: "b", model: "same" }
  expect(resolveEffectiveChatTarget(roster, selection, catalogs)?.provider.providerId).toBe("b")
  expect(resolveEffectiveChatTarget(roster.slice(0, 1), selection, catalogs)).toBeUndefined()
  expect(resolveEffectiveChatTarget(roster, undefined, catalogs)).toBeUndefined()
  for (const change of [{ stale: true }, { models: [] }]) {
    expect(resolveEffectiveChatTarget(roster, selection, {
      ...catalogs, b: {
        isLoading: false,
        catalog: { ...catalogs.b.catalog, ...change }
      }
    })).toBeUndefined()
  }
})
