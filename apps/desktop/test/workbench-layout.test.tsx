import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

await import("./setup.ts")
const { setTestViewport } = await import("./setup.ts")
const { describe, expect, test } = await import("bun:test")
const { fireEvent, render, waitFor, within } = await import("@testing-library/react")
const { App } = await import("../src/App.tsx")
const { Theme } = await import("@astryxdesign/core/theme")
const { themes, defaultThemeSlug } = await import("../src/astryx-themes.ts")
const {
  REFERENCE_PALETTE,
  VIEWPORT_PRESETS,
  WORKBENCH_LAYOUT,
  settingsShortcutLabel,
  setPlatformOverride,
} = await import("../src/design-tokens.ts")
const { deriveWorkbenchStatus } = await import("../src/workbench-status.ts")
const { colorModes, openagentTheme } = await import("../src/themes/openagent/openagentTheme.ts")
const { openagentTheme: builtTheme } = await import("../src/themes/openagent/openagent.js")
const { themeModes } = await import("../src/astryx-themes.ts")
import type { SidecarIpcBridge } from "../src/transport/tauri-ipc.ts"
import type { ProviderSummary, SidecarConnection, SidecarStatus } from "../src/types/sidecar.ts"

const createFetchStub = (
  impl: (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit) => Promise<Response>,
): typeof globalThis.fetch => Object.assign(impl, { preconnect: (): void => {} })

describe("Reference workbench layout & token contract", () => {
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

  test("locks the daylight-only Astryx theme to reference surfaces, radius ramp and soft elevation", () => {
    expect(colorModes).toEqual(["light"])
    expect(themeModes.openagent).toBe("light")
    expect(openagentTheme.tokens["--color-background-surface"]).toBe(REFERENCE_PALETTE.rail)
    expect(openagentTheme.tokens["--color-background-card"]).toBe(REFERENCE_PALETTE.panel)
    expect(openagentTheme.tokens["--color-border"]).toBe(REFERENCE_PALETTE.panelBorder)
    expect(openagentTheme.tokens["--color-text-primary"]).toBe(REFERENCE_PALETTE.ink)
    expect(openagentTheme.tokens["--color-accent"]).toBe(REFERENCE_PALETTE.accent)
    expect(openagentTheme.tokens["--color-border-control"]).toBe(
      REFERENCE_PALETTE.borderControlOnPanel,
    )
    expect(openagentTheme.tokens["--font-family-body"]).toContain("Arial")
    expect(openagentTheme.tokens["--shadow-low"]).not.toBe("none")
    expect(openagentTheme.tokens["--radius-element"]).toBe("8px")
    expect(openagentTheme.tokens["--radius-container"]).toBe("12px")
    expect(openagentTheme.tokens["--radius-chat"]).toBe("16px")
    expect(builtTheme.tokens["--color-background-surface"]).toBe(REFERENCE_PALETTE.rail)
    expect(builtTheme.tokens["--radius-element"]).toBe("8px")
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
      openExternalUrl: async () => {},
    }
    const fetchMock = createFetchStub(async (input) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/providers") return Response.json({ providers })
      if (path === "/v1/plugins") return Response.json({ plugins: [] })
      return new Response(null, { status: 404 })
    })
    return render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )
  }

  test("renders the 240px flush rail, 46px panel header, derived status pill and 820px thread", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50400", token: "tok-layout" }
    const status: SidecarStatus = { state: "running", port: 50400, restartCount: 0, lastError: null }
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
    ]

    const view = renderApp(conn, status, providers)

    expect(view.getAllByRole("main")).toHaveLength(1)
    expect(view.queryByRole("region", { name: "Settings" })).toBeNull()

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
    expect(within(sidebar).queryByText("OpenAI")).toBeNull()

    const topBar = view.container.querySelector("header")!
    expect(topBar.className).toContain("h-topbar")
    // The rail toggle lives only in the sidebar header, never the content header.
    expect(within(topBar).queryByRole("button", { name: /sidebar/i })).toBeNull()
    expect(await within(topBar).findByText("Ready")).toBeTruthy()

    const chatSection = view.getByLabelText("Conversation")
    expect(chatSection.innerHTML).toContain("max-w-transcript")

    // Settings renders inside the main panel with the rail still present.
    fireEvent.click(within(sidebar).getByRole("button", { name: /Settings/ }))
    const settingsRegion = await view.findByRole("region", { name: "Settings" })
    expect(settingsRegion).toBeTruthy()
    expect(view.getByLabelText("Navigation")).toBeTruthy()
    expect(view.queryByLabelText("Conversation")).toBeNull()
    expect(view.queryByRole("region", { name: "Chat" })).toBeNull()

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

  test("renders horizontal Settings tabs, a 220px provider roster and a 640px-capped form", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50401", token: "tok-set" }
    const status: SidecarStatus = { state: "running", port: 50401, restartCount: 0, lastError: null }

    setPlatformOverride("other")
    const view = renderApp(conn, status, [])

    const sidebar = await view.findByLabelText("Navigation")
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    const settingsRegion = await view.findByRole("region", { name: "Settings" })
    expect(document.activeElement?.getAttribute("data-settings-back")).toBe("true")

    const modelsTab = within(settingsRegion).getByRole("tab", { name: "Models" })
    expect(modelsTab.getAttribute("aria-selected")).toBe("true")
    expect(modelsTab.getAttribute("aria-controls")).toBe("models-tab")

    const roster = within(settingsRegion).getByRole("navigation", { name: "Providers" })
    expect(roster.className).toContain("w-providers")

    const modelsPanel = within(settingsRegion).getByRole("tabpanel", { name: "Models" })
    expect(modelsPanel.innerHTML).toContain("max-w-settings-form")

    fireEvent.click(within(settingsRegion).getByRole("tab", { name: "Plugins" }))
    expect(within(settingsRegion).getByRole("tabpanel", { name: "Plugins" })).toBeTruthy()
    expect(
      within(settingsRegion).getByRole("tab", { name: "Plugins" }).getAttribute("aria-selected"),
    ).toBe("true")

    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    expect(view.queryByRole("region", { name: "Settings" })).toBeNull()
    expect(view.getByLabelText("Navigation")).toBeTruthy()
    await waitFor(() =>
      expect(document.activeElement?.getAttribute("data-settings-trigger")).toBe("true"),
    )

    setPlatformOverride(undefined)
    view.unmount()
  })
})
