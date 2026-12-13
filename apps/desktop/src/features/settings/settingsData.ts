/** Settings destinations contain only implemented local capabilities. */
import type { ComponentType, SVGProps } from "react"
import { KeyboardIcon, ModelsIcon, PaintBrushIcon, ServerIcon } from "./settingsIcons.tsx"

export type SettingsIconComponent = ComponentType<SVGProps<SVGSVGElement>>
export type PanelId = "models" | "sidecar" | "appearance" | "shortcuts"
export type PreferencePanelId = Exclude<PanelId, "models" | "sidecar">

export interface PanelConfig {
  readonly id: PanelId
  readonly label: string
  readonly description: string
  readonly icon: SettingsIconComponent
}
export interface PanelGroup {
  readonly label: string
  readonly panels: ReadonlyArray<PanelConfig>
}
export const PANEL_GROUPS: ReadonlyArray<PanelGroup> = [
  { label: "AI workspace", panels: [
    { id: "models", label: "Models & Providers", description: "Connect providers and choose models.", icon: ModelsIcon },
    { id: "sidecar", label: "Sidecar", description: "Local runtime status and diagnostics.", icon: ServerIcon },
  ] },
  { label: "Preferences", panels: [
    { id: "appearance", label: "Appearance", description: "Choose a light, dark or system theme.", icon: PaintBrushIcon },
    { id: "shortcuts", label: "Keyboard shortcuts", description: "Discover the keyboard commands available in OpenAgent.", icon: KeyboardIcon },
  ] },
]
export const PANELS: ReadonlyArray<PanelConfig> = PANEL_GROUPS.flatMap(group => group.panels)
export const DEFAULT_PANEL: PanelId = "models"
export function isRuntimePanel(panel: PanelId): boolean {
  return panel === "models" || panel === "sidecar"
}
export function panelConfig(id: PanelId): PanelConfig {
  return PANELS.find(panel => panel.id === id) ?? PANELS[0]!
}
export interface SearchableSetting {
  readonly title: string
  readonly description: string
  readonly panel: PanelId
  readonly icon: SettingsIconComponent
}
export const SEARCHABLE_SETTINGS: ReadonlyArray<SearchableSetting> = PANELS.map(panel => ({
  title: panel.label, description: panel.description, panel: panel.id, icon: panel.icon,
}))
export function settingMatchesSearch(setting: SearchableSetting, normalizedQuery: string): boolean {
  return `${setting.title} ${setting.description}`.toLowerCase().includes(normalizedQuery)
}
