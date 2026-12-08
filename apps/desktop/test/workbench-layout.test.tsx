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
  SWISS_PALETTE,
  VIEWPORT_PRESETS,
  WORKBENCH_LAYOUT,
  settingsShortcutLabel,
  setPlatformOverride,
} = await import("../src/design-tokens.ts")
const { colorModes, openagentTheme } = await import("../src/themes/openagent/openagentTheme.ts")
const { openagentTheme: builtTheme } = await import("../src/themes/openagent/openagent.js")
const { themeModes } = await import("../src/astryx-themes.ts")
import type { SidecarIpcBridge } from "../src/transport/tauri-ipc.ts"
import type { ProviderSummary, SidecarConnection, SidecarStatus } from "../src/types/sidecar.ts"

const createFetchStub = (
  impl: (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit) => Promise<Response>,
): typeof globalThis.fetch => Object.assign(impl, { preconnect: (): void => {} })

describe("Swiss workbench layout & token contract", () => {
  test("exports exact calibrated widths, spacing, radii, zero shadows, and palette", () => {
    expect(WORKBENCH_LAYOUT.chatSidebarWidth).toBe(232)
    expect(WORKBENCH_LAYOUT.topBarHeight).toBe(48)
    expect(WORKBENCH_LAYOUT.settingsRailWidth).toBe(220)
    expect(WORKBENCH_LAYOUT.providerRosterWidth).toBe(220)
    expect(WORKBENCH_LAYOUT.transcriptWidth).toBe(768)
    expect(WORKBENCH_LAYOUT.settingsFormWidth).toBe(640)
    expect(WORKBENCH_LAYOUT.spacingUnit).toBe(4)
    expect(WORKBENCH_LAYOUT.spacingStep).toBe(8)
    expect(WORKBENCH_LAYOUT.minRadius).toBe(0)
    expect(WORKBENCH_LAYOUT.maxRadius).toBe(2)
    expect(WORKBENCH_LAYOUT.shadows).toBe("none")

    expect(SWISS_PALETTE).toEqual({
      canvas: "#FFFFFF",
      pane: "#F6F6F6",
      hairline: "#E4E4E7",
      ink: "#09090B",
      secondary: "#52525B",
      metadata: "#71717A",
      signal: "#D92D20",
    })

    expect(VIEWPORT_PRESETS.compact).toEqual({ width: 1280, height: 720, label: "1280×720" })
    expect(VIEWPORT_PRESETS.standard).toEqual({ width: 1440, height: 900, label: "1440×900" })
  })

  test("locks daylight-only Astryx theme with zero shadows and sharp radii", () => {
    expect(colorModes).toEqual(["light"])
    expect(themeModes.openagent).toBe("light")
    expect(openagentTheme.tokens["--color-background-surface"]).toBe(SWISS_PALETTE.canvas)
    expect(openagentTheme.tokens["--color-background-muted"]).toBe(SWISS_PALETTE.pane)
    expect(openagentTheme.tokens["--color-border"]).toBe(SWISS_PALETTE.hairline)
    expect(openagentTheme.tokens["--color-text-primary"]).toBe(SWISS_PALETTE.ink)
    expect(openagentTheme.tokens["--color-accent"]).toBe(SWISS_PALETTE.ink)
    expect(openagentTheme.tokens["--shadow-low"]).toBe("none")
    expect(openagentTheme.tokens["--shadow-med"]).toBe("none")
    expect(openagentTheme.tokens["--shadow-high"]).toBe("none")
    expect(openagentTheme.tokens["--radius-element"]).toBe("2px")
    expect(builtTheme.tokens["--shadow-low"]).toBe("none")
    expect(builtTheme.tokens["--radius-element"]).toBe("2px")
  })

  test("provides deterministic OS-aware settings shortcut labels", () => {
    setPlatformOverride("mac")
    expect(settingsShortcutLabel()).toBe("⌘,")
    setPlatformOverride("other")
    expect(settingsShortcutLabel()).toBe("Ctrl+,")
  })

  test("renders exclusive Chat workspace with 232px sidebar, 48px top bar, <=768px column, non-interactive chip, and zero truncation", async () => {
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

    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
    }

    const fetchMock = createFetchStub(async (input) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/providers") return Response.json({ providers })
      if (path === "/v1/providers/openai/models") {
        return Response.json({
          providerId: "openai",
          models: [{ id: "gpt-4o", name: "GPT-4o", provider: "openai", kind: "language" }],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      return new Response(null, { status: 404 })
    })

    for (const preset of [VIEWPORT_PRESETS.compact, VIEWPORT_PRESETS.standard]) {
      setTestViewport(preset.width, preset.height)
      const view = render(
        <Theme theme={themes[defaultThemeSlug]} mode="light">
          <App ipc={ipc} fetchImpl={fetchMock} />
        </Theme>,
      )

      // Exclusively Chat (zero Settings landmarks or dialog)
      expect(view.getAllByRole("main")).toHaveLength(1)
      expect(view.queryByRole("region", { name: "Settings" })).toBeNull()
      expect(view.queryByRole("dialog", { name: "Settings" })).toBeNull()

      const sidebar = await view.findByLabelText("Navigation")
      expect(sidebar.className).toContain("w-rail")
      expect(within(sidebar).getByText("OpenAgent")).toBeTruthy()
      expect(within(sidebar).getByRole("button", { name: "New Chat" })).toBeTruthy()
      expect(within(sidebar).getByText(/In-memory session/)).toBeTruthy()
      // No provider list in sidebar
      expect(within(sidebar).queryByText("OpenAI")).toBeNull()
      expect(within(sidebar).queryByText("Anthropic")).toBeNull()
      expect(within(sidebar).getByRole("button", { name: /Settings/ })).toBeTruthy()

      const topBar = view.container.querySelector("header")!
      expect(topBar.className).toContain("h-topbar")
      expect(within(topBar).queryByRole("button", { name: /Providers|Settings/i })).toBeNull()
      const specChip = await within(topBar).findByText("OpenAI / gpt-4o")
      expect(specChip.closest("button")).toBeNull()

      const chatSection = view.getByLabelText("Conversation")
      expect(chatSection.innerHTML).toContain("max-w-transcript")
      expect(view.container.querySelector(".truncate, .text-ellipsis")).toBeNull()

      // Switch to Settings removes Chat completely
      fireEvent.click(within(sidebar).getByRole("button", { name: /Settings/ }))
      const settingsRegion = await view.findByRole("region", { name: "Settings" })
      expect(settingsRegion).toBeTruthy()
      expect(view.queryByLabelText("Navigation")).toBeNull()
      expect(view.queryByLabelText("Conversation")).toBeNull()
      expect(view.container.querySelector("[aria-label='Navigation'][hidden], [aria-label='Conversation'][hidden]")).toBeNull()

      view.unmount()
    }
  })

  test("renders Settings workbench 220/640 columns with Provider dropdown, Vermilion active rule, controlled tabs, OS-aware keycaps, and toggles cleanly at both viewports", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50401", token: "tok-set" }
    const status: SidecarStatus = { state: "running", port: 50401, restartCount: 0, lastError: null }
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
    }
    const fetchMock = createFetchStub(async (input) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/providers") return Response.json({ providers: [] })
      if (path === "/v1/plugins") return Response.json({ plugins: [] })
      return new Response(null, { status: 404 })
    })

    for (const [preset, platform, expectedKbdText, shortcutEvent] of [
      [VIEWPORT_PRESETS.compact, "other", "Ctrl,", { key: ",", ctrlKey: true }],
      [VIEWPORT_PRESETS.standard, "mac", "⌘,", { key: ",", metaKey: true }],
    ] as const) {
      setPlatformOverride(platform)
      setTestViewport(preset.width, preset.height)
      const view = render(
        <Theme theme={themes[defaultThemeSlug]} mode="light">
          <App ipc={ipc} fetchImpl={fetchMock} />
        </Theme>,
      )

      const sidebar = await view.findByLabelText("Navigation")
      expect(sidebar.querySelector(".astryx-kbd")?.textContent).toBe(expectedKbdText)

      // Open Settings via OS-aware shortcut and verify focus entry
      fireEvent.keyDown(window, shortcutEvent)
      const settingsRegion = await view.findByRole("region", { name: "Settings" })
      const rail = within(settingsRegion).getByLabelText("Settings navigation")
      expect(document.activeElement?.getAttribute("data-settings-back")).toBe("true")
      expect(rail.className).toContain("w-settings")
      const railKbds = Array.from(rail.querySelectorAll(".astryx-kbd")).map((el) => el.textContent)
      expect(railKbds).toContain(expectedKbdText)
      expect(railKbds).toContain("Esc")

      // Models tab renders 640px-capped form with Provider dropdown (no nested Providers sidebar), active Vermilion rule, and tabpanel wiring
      const modelsTab = within(rail).getByRole("tab", { name: "Models" })
      expect(modelsTab.getAttribute("aria-selected")).toBe("true")
      expect(modelsTab.getAttribute("aria-current")).toBe("page")
      expect(modelsTab.getAttribute("aria-controls")).toBe("models-tab")
      const modelsPanel = within(settingsRegion).getByRole("tabpanel", { name: "Models" })
      expect(modelsPanel).toBeTruthy()
      expect(within(settingsRegion).queryByRole("navigation", { name: "Providers" })).toBeNull()
      expect(settingsRegion.querySelector(".w-roster")).toBeNull()
      expect(within(modelsPanel).getByRole("combobox", { name: /provider/i })).toBeTruthy()
      expect(modelsTab.closest("[data-active-rule='true']")?.className).toContain("border-signal")

      expect(settingsRegion.innerHTML).toContain("max-w-settings-form")
      expect(view.container.querySelector(".truncate, .text-ellipsis")).toBeNull()

      // Plugins tab retains rail and mounts Plugins tabpanel
      fireEvent.click(within(rail).getByRole("tab", { name: "Plugins" }))
      expect(within(settingsRegion).queryByRole("combobox", { name: /provider/i })).toBeNull()
      expect(within(rail).getByRole("tab", { name: "Plugins" }).getAttribute("aria-selected")).toBe("true")
      expect(within(settingsRegion).getByRole("tabpanel", { name: "Plugins" })).toBeTruthy()

      // Shortcut toggles Settings back to Chat and restores focus to Settings trigger
      fireEvent.keyDown(window, shortcutEvent)
      expect(view.queryByRole("region", { name: "Settings" })).toBeNull()
      expect(await view.findByLabelText("Navigation")).toBeTruthy()
      await waitFor(() =>
        expect(document.activeElement?.getAttribute("data-settings-trigger")).toBe("true"),
      )

      view.unmount()
    }
  })
})
