import { describe, expect, test } from "bun:test"
import { renderToStaticMarkup } from "react-dom/server"
import { ProviderLogo } from "../src/components/index.ts"
import { parseAppearanceMode } from "../src/platform/appearance-contract.ts"
import { PANELS, PANEL_GROUPS, SEARCHABLE_SETTINGS, settingMatchesSearch } from "../src/features/settings/settingsData.ts"

describe("Premium presentation contracts", () => {
  test("uses a local brand logo for a known provider independent of display alias", () => {
    const html = renderToStaticMarkup(<ProviderLogo providerId="openai" name="My private connection" />)
    expect(html).toContain("<img")
    expect(html).toContain('aria-hidden="true"')
    expect(html).not.toContain("https://")
  })
  test("uses initials rather than loading arbitrary URLs for custom providers", () => {
    const html = renderToStaticMarkup(<ProviderLogo providerId="https://example.com/logo.svg" name="My Router" />)
    expect(html).toContain("MR")
    expect(html).not.toContain("<img")
    expect(html).not.toContain("https://example.com")
    expect(renderToStaticMarkup(<ProviderLogo providerId="__proto__" name="Custom" />)).not.toContain("<img")
  })
  test("normalizes persisted theme values without trusting arbitrary storage data", () => {
    expect(parseAppearanceMode("light")).toBe("light")
    expect(parseAppearanceMode("dark")).toBe("dark")
    expect(parseAppearanceMode("system")).toBe("system")
    expect(parseAppearanceMode("unexpected")).toBe("system")
    expect(parseAppearanceMode(null)).toBe("system")
  })
  test("settings registry exposes only real runtime and local preference panels", () => {
    expect(PANELS.map(panel => panel.id)).toEqual(["models", "sidecar", "appearance", "shortcuts"])
    expect(
      PANEL_GROUPS.flatMap(group => group.panels),
    ).toEqual([...PANELS])
    expect(SEARCHABLE_SETTINGS.filter(setting => settingMatchesSearch(setting, "billing"))).toHaveLength(0)
    expect(SEARCHABLE_SETTINGS.filter(setting => settingMatchesSearch(setting, "provider")).map(s => s.panel)).toContain("models")
  })
})
