import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

const { cleanupDesktopTest } = await import("./setup.ts")
const { afterEach } = await import("bun:test")
afterEach(cleanupDesktopTest)
const { setTestViewport } = await import("./setup.ts")
const { describe, expect, test } = await import("bun:test")
const { fireEvent, render, waitFor, within } = await import("@testing-library/react")
const { App } = await import("../src/App.tsx")
const { Theme } = await import("@astryxdesign/core/theme")
const { themes, defaultThemeSlug, themeModes } = await import("../src/astryx-themes.ts")
const {
  REFERENCE_PALETTE,
  VIEWPORT_PRESETS,
  WORKBENCH_LAYOUT,
  settingsShortcutLabel,
  setPlatformOverride,
} = await import("../src/platform/index.ts")
const { deriveWorkbenchStatus } = await import("../src/features/chat/index.ts")
const { colorModes, neutralTheme } = await import("../src/themes/neutral/neutralTheme.ts")
import type { SidecarIpcBridge } from "../src/transport/index.ts"
import type { ProviderSummary, SidecarConnection, SidecarStatus } from "../src/contracts/index.ts"

const createFetchStub = (
  impl: (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit) => Promise<Response>,
): typeof globalThis.fetch => Object.assign(impl, { preconnect: (): void => { } })

describe("Reference workbench layout & token contract", () => {
  test("starts with the Neutral preset in system mode", () => {
    expect(defaultThemeSlug).toBe("neutral")
    expect(themes[defaultThemeSlug].name).toBe("neutral")
    expect(Object.keys(themes)).toEqual(["neutral"])
    // No fixed mode registered: main.tsx falls back to "system".
    expect(themeModes[defaultThemeSlug]).toBeUndefined()
  })

  test("exports the reference geometry decisions D1, D2 and D4", () => {
    expect(WORKBENCH_LAYOUT.sidebarWidth).toBe(240)
    expect(WORKBENCH_LAYOUT.sidebarIntermediateWidth).toBe(220)
    expect(WORKBENCH_LAYOUT.sidebarCollapsedWidth).toBe(52)
    expect(WORKBENCH_LAYOUT.sidebarBreakpoint).toBe(1050)
    expect(WORKBENCH_LAYOUT.contentHeaderHeight).toBe(46)
    expect(WORKBENCH_LAYOUT.panelInset).toBe(6)
    expect(WORKBENCH_LAYOUT.panelRadius).toBe(12)
    expect(WORKBENCH_LAYOUT.transcriptWidth).toBe(820)
    expect(WORKBENCH_LAYOUT.settingsWidth).toBe(820)
    expect(WORKBENCH_LAYOUT.settingsFormMaxWidth).toBe(640)
    expect(WORKBENCH_LAYOUT.providerRosterWidth).toBe(220)
    expect(WORKBENCH_LAYOUT.composerMinHeight).toBe(87)
    expect(WORKBENCH_LAYOUT.composerRadius).toBe(16)
    expect(WORKBENCH_LAYOUT.actionSlotSize).toBe(30)
    expect(WORKBENCH_LAYOUT.fontStack).toContain("Arial")

    expect(REFERENCE_PALETTE.rail).toBe("#f5f4f2")
    expect(REFERENCE_PALETTE.panel).toBe("#fdfdfd")
    expect(REFERENCE_PALETTE.panelBorder).toBe("#efeeec")
    expect(REFERENCE_PALETTE.ink).toBe("#171717")
    expect(REFERENCE_PALETTE.selected).toBe("#eae9e7")
    expect(REFERENCE_PALETTE.accent).toBe("#6654a0")
    expect(REFERENCE_PALETTE.borderControlOnPanel).toBe("#93928e")
    expect(REFERENCE_PALETTE.borderControlOnRail).toBe("#8d8c88")
    expect(REFERENCE_PALETTE.muted).toBe("#626260")
    expect(REFERENCE_PALETTE.focusRing).toBe("#7665aa")

    expect(VIEWPORT_PRESETS.compact).toEqual({ width: 1280, height: 720, label: "1280×720" })
    expect(VIEWPORT_PRESETS.standard).toEqual({ width: 1440, height: 900, label: "1440×900" })
  })

  test("ships the ejected Neutral fork with light and dark color modes", () => {
    expect(colorModes).toEqual(["light", "dark"])
    expect(neutralTheme.name).toBe("neutral")
  })

  test("provides deterministic OS-aware settings shortcut labels", () => {
    setPlatformOverride("mac")
    expect(settingsShortcutLabel()).toBe("⌘,")
    setPlatformOverride("other")
    expect(settingsShortcutLabel()).toBe("Ctrl+,")
  })

  test("derives the header status pill from real runtime state only (D7)", () => {
    const running: SidecarStatus = { state: "running", port: 50000, restartCount: 0, lastError: null }
    expect(
      deriveWorkbenchStatus({
        sidecarStatus: running,
        isRestarting: false,
        isPreview: false,
        sessionStatus: "idle",
      }),
    ).toEqual({ label: "Ready", variant: "success", isPulsing: false })

    expect(
      deriveWorkbenchStatus({
        sidecarStatus: running,
        isRestarting: false,
        isPreview: false,
        sessionStatus: "streaming",
      }),
    ).toEqual({ label: "Generating", variant: "accent", isPulsing: true })

    expect(
      deriveWorkbenchStatus({
        sidecarStatus: { state: "error", restartCount: 1, lastError: "boom" },
        isRestarting: false,
        isPreview: false,
        sessionStatus: "idle",
      }).label,
    ).toBe("Error")

    expect(
      deriveWorkbenchStatus({
        sidecarStatus: running,
        isRestarting: true,
        isPreview: false,
        sessionStatus: "idle",
      }).label,
    ).toBe("Restarting")

    expect(
      deriveWorkbenchStatus({
        sidecarStatus: { state: "starting", restartCount: 0 },
        isRestarting: false,
        isPreview: true,
        sessionStatus: "idle",
      }).label,
    ).toBe("Preview")
  })

  const renderApp = (conn: SidecarConnection, status: SidecarStatus, providers: ReadonlyArray<ProviderSummary>) => {
    setTestViewport(VIEWPORT_PRESETS.compact.width, VIEWPORT_PRESETS.compact.height)
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => { },
    }
    const fetchMock = createFetchStub(async (input) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/provider-connections") return Response.json({ connections: providers.map(connectionFixture) })
      if (path === "/v1/plugins") return Response.json({ plugins: [] })
      return new Response(null, { status: 404 })
    })
    return render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )
  }

  test("renders the 240px flush rail, 46px panel header, derived status pill and 820px thread", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50400", token: "tok-layout" }
    const status: SidecarStatus = { state: "running", port: 50400, restartCount: 0, lastError: null }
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
      {
        providerId: "anthropic",
        name: "Anthropic",
        source: "builtin",
        authMode: "none",
        supportedAuthModes: ["apiKey"],
        status: "disconnected",
      },
    ]

    const view = renderApp(conn, status, providers)

    expect(view.getAllByRole("main")).toHaveLength(1)
    expect(view.queryByRole("dialog", { name: "Settings" })).toBeNull()

    const sidebar = await view.findByLabelText("Navigation")
    expect(sidebar.className).toContain("w-rail")
    expect(within(sidebar).getByText("OpenAgent")).toBeTruthy()
    expect(within(sidebar).getByRole("button", { name: "New Chat" })).toBeTruthy()
    expect(within(sidebar).getByRole("button", { name: /Settings/ })).toBeTruthy()
    expect(within(sidebar).getByRole("button", { name: "Collapse sidebar" })).toBeTruthy()
    // Models / Plugins / Sidecar are never sidebar items.
    expect(within(sidebar).queryByText("Models")).toBeNull()
    expect(within(sidebar).queryByText("Plugins")).toBeNull()
    expect(within(sidebar).queryByText("Sidecar")).toBeNull()
    expect(within(sidebar).queryByText("Bifrost")).toBeNull()

    const topBar = view.container.querySelector("header")!
    expect(topBar.className).toContain("h-topbar")
    // The rail toggle lives only in the sidebar header, never the content header.
    expect(within(topBar).queryByRole("button", { name: /sidebar/i })).toBeNull()
    expect(await within(topBar).findByText("Ready")).toBeTruthy()

    const chatSection = view.getByLabelText("Conversation")
    expect(chatSection.innerHTML).toContain("max-w-transcript")

    // Settings opens as a dialog over Chat, with the rail still present.
    fireEvent.click(within(sidebar).getByRole("button", { name: /Settings/ }))
    const settingsDialog = await view.findByRole("dialog", { name: "Settings" })
    expect(settingsDialog).toBeTruthy()
    expect(view.getByLabelText("Navigation")).toBeTruthy()
    expect(view.getByLabelText("Conversation")).toBeTruthy()
    expect(view.getByRole("region", { name: "Chat" })).toBeTruthy()

    view.unmount()
  })

  test("collapses to the 52px rail with the stacked brand and header-only toggle (D5)", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50402", token: "tok-collapse" }
    const status: SidecarStatus = { state: "running", port: 50402, restartCount: 0, lastError: null }
    const view = renderApp(conn, status, [])

    const sidebar = await view.findByLabelText("Navigation")
    fireEvent.click(within(sidebar).getByRole("button", { name: "Collapse sidebar" }))

    await waitFor(() => expect(sidebar.className).toContain("w-rail-collapsed"))
    expect(within(sidebar).getByRole("button", { name: "Expand sidebar" })).toBeTruthy()
    expect(within(sidebar).queryByText("OpenAgent")).toBeNull()

    fireEvent.click(within(sidebar).getByRole("button", { name: "Expand sidebar" }))
    await waitFor(() => expect(sidebar.className).toContain("w-rail"))

    view.unmount()
  })

  test("renders the Settings dialog with a responsive provider master-detail layout", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50401", token: "tok-set" }
    const status: SidecarStatus = { state: "running", port: 50401, restartCount: 0, lastError: null }

    setPlatformOverride("other")
    const view = renderApp(conn, status, [])

    const sidebar = await view.findByLabelText("Navigation")
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    const settingsDialog = await view.findByRole("dialog", { name: "Settings" })
    expect(settingsDialog).toBeTruthy()

    const sectionNav = within(settingsDialog).getByRole("navigation", { name: "Settings sections" })
    expect(
      within(sectionNav).getByRole("button", { name: "Models & Providers" }).getAttribute("aria-current"),
    ).toBe("page")

    expect(within(settingsDialog).queryByRole("navigation", { name: "Providers" })).toBeNull()
    expect(within(settingsDialog).queryByRole("combobox", { name: /provider/i })).toBeNull()

    const modelsPanel = within(settingsDialog).getByRole("tabpanel", { name: "Models & Providers" })
    const providerPanel = within(modelsPanel)

    expect(
      providerPanel.getByRole("complementary", {
        name: "Providers",
      }),
    ).toBeTruthy()

    expect(
      providerPanel.getByRole("region", {
        name: "Provider details",
      }),
    ).toBeTruthy()

    expect(
      providerPanel.getByRole("searchbox", {
        name: "Search providers",
      }),
    ).toBeTruthy()

    expect(
      modelsPanel.className,
    ).toContain("@container/providers")

    expect(
      modelsPanel.innerHTML,
    ).toContain("grid-cols-[220px_minmax(0,1fr)]")
    expect(within(sectionNav).queryByRole("button", { name: "Plugins" })).toBeNull()

    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    expect(view.queryByRole("dialog", { name: "Settings" })).toBeNull()
    expect(view.getByLabelText("Navigation")).toBeTruthy()
    await waitFor(() =>
      expect(document.activeElement?.getAttribute("data-settings-trigger")).toBe("true"),
    )

    setPlatformOverride(undefined)
    view.unmount()
  })
})

function connectionFixture(p: { providerId: string; name: string; status: string }) {
  return { id: p.providerId, displayName: p.name, providerId: "openai", status: p.status, kind: "builtin", modelIds: ["gpt-4o"] }
}
