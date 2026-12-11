/**
 * Geometry and palette authority for the OpenAgent desktop workbench.
 *
 * Values are transcribed from specs/008-desktop-brand-foundation/preview.html and are
 * governed by the reviewed decisions D1-D7 in
 * specs/008-desktop-brand-foundation/visual-review.md.
 */
export const WORKBENCH_LAYOUT = {
  /** Expanded sidebar. */
  sidebarWidth: 240,
  /** Intermediate sidebar, responsive below the breakpoint only (D2). */
  sidebarIntermediateWidth: 220,
  /** Collapsed icon rail. */
  sidebarCollapsedWidth: 52,
  /** Below this window width the expanded rail steps to 220px (D2). */
  sidebarBreakpoint: 1050,

  /** Content header height inside the panel. */
  contentHeaderHeight: 46,
  /** Panel inset on top, right and bottom; the left edge stays flush. */
  panelInset: 6,
  panelRadius: 12,

  /** Chat transcript and Settings container width (D1: 820px wins). */
  transcriptWidth: 820,
  settingsWidth: 820,
  /** Settings form maximum, not a fixed width (D1). */
  settingsFormMaxWidth: 640,
  /** Provider roster inside the Models tab. */
  providerRosterWidth: 220,

  /** Anchored composer. */
  composerMinHeight: 87,
  composerRadius: 16,
  composerMaxWidth: 820,
  /** Circular Send/Stop slot (D4). */
  actionSlotSize: 30,

  controlRadius: 7,
  fieldRadius: 8,
  actionRadius: 9,
  bubbleRadius: 10,
  navRowHeight: 30.5,

  /** Font stack prioritises fidelity to the reference preview (D6). */
  fontStack: 'Arial, Helvetica, "Helvetica Neue", sans-serif',
} as const

/**
 * Reference palette. Accent and focus colours are the reviewed AA substitutions (VDR-03/04).
 *
 * Contrast, recomputed:
 *  - `borderControlOnPanel` #93928e on #fdfdfd -> 3.06:1, on #ffffff -> 3.11:1
 *  - `borderControlOnRail`  #8d8c88 on #f5f4f2 -> 3.04:1
 *  - `muted`                #626260 on #eae9e7 -> 5.12:1, on #ffffff -> 6.18:1
 *  - `focusRing`            #7665aa on #ffffff -> 4.94:1
 */
export const REFERENCE_PALETTE = {
  rail: "#f5f4f2",
  railHover: "#eeedeb",
  selected: "#eae9e7",
  panel: "#fdfdfd",
  panelBorder: "#efeeec",
  headerRule: "#ededea",
  actionBorder: "#e9e8e6",
  ink: "#171717",
  muted: "#626260",
  borderControlOnPanel: "#93928e",
  borderControlOnRail: "#8d8c88",
  accent: "#6654a0",
  focusRing: "#7665aa",
  statusPillBg: "#f3f3f2",
  solidControl: "#252525",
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
