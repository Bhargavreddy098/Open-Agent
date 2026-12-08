export const WORKBENCH_LAYOUT = {
  chatSidebarWidth: 232,
  topBarHeight: 48,
  settingsRailWidth: 220,
  providerRosterWidth: 220,
  transcriptWidth: 768,
  settingsFormWidth: 640,
  spacingUnit: 4,
  spacingStep: 8,
  minRadius: 0,
  maxRadius: 2,
  shadows: "none",
} as const

export const SWISS_PALETTE = {
  canvas: "#FFFFFF",
  pane: "#F6F6F6",
  hairline: "#E4E4E7",
  ink: "#09090B",
  secondary: "#52525B",
  metadata: "#71717A",
  signal: "#D92D20",
} as const

export const VIEWPORT_PRESETS = {
  compact: { width: 1280, height: 720, label: "1280×720" },
  standard: { width: 1440, height: 900, label: "1440×900" },
} as const

export type PlatformKind = "mac" | "other"

let platformOverride: PlatformKind | undefined

/**
 * Allows tests to force macOS vs Windows/Linux keyboard shortcut presentation deterministically.
 */
export function setPlatformOverride(next: PlatformKind | undefined): void {
  platformOverride = next
}

export function detectPlatform(): PlatformKind {
  if (platformOverride !== undefined) return platformOverride
  if (typeof navigator !== "undefined" && navigator.platform.toUpperCase().includes("MAC")) {
    return "mac"
  }
  return "other"
}

export function isMacPlatform(): boolean {
  return detectPlatform() === "mac"
}

export function settingsShortcutLabel(): "⌘," | "Ctrl+," {
  return isMacPlatform() ? "⌘," : "Ctrl+,"
}

export function escapeShortcutLabel(): "Esc" {
  return "Esc"
}
