import {
  KeyboardIcon,
  ModelsIcon,
  PaintBrushIcon,
  ServerIcon,
  type SvgIconComponent,
} from "../../components/Icons.tsx"

export type SettingsIconComponent = SvgIconComponent
export type PanelId = "models" | "sidecar" | "appearance" | "shortcuts"
export type PreferencePanelId = Exclude<PanelId, "models" | "sidecar">

export interface PanelConfig {
  id: PanelId
  label: string
  description: string
  icon: SettingsIconComponent
}

export interface PanelGroup {
  label: string
  panels: ReadonlyArray<PanelConfig>
}

export const PANEL_GROUPS: ReadonlyArray<PanelGroup> = [
  {
    label: "AI workspace",
    panels: [
      {
        id: "models",
        label: "Models & Providers",
        description: "Connect providers and choose models.",
        icon: ModelsIcon,
      },
      {
        id: "sidecar",
        label: "Sidecar",
        description: "Local runtime status and diagnostics.",
        icon: ServerIcon,
      },
    ],
  },
  {
    label: "Preferences",
    panels: [
      {
        id: "appearance",
        label: "Appearance",
        description: "Choose a light, dark or system theme.",
        icon: PaintBrushIcon,
      },
      {
        id: "shortcuts",
        label: "Keyboard shortcuts",
        description: "Discover the keyboard commands available in OpenAgent.",
        icon: KeyboardIcon,
      },
    ],
  },
]

export const PANELS: ReadonlyArray<PanelConfig> = PANEL_GROUPS.flatMap((group) => group.panels)
export const DEFAULT_PANEL: PanelId = "models"

export const isRuntimePanel = (panel: PanelId): boolean => {
  return panel === "models" || panel === "sidecar"
}

export const panelConfig = (id: PanelId): PanelConfig => {
  return PANELS.find((panel) => panel.id === id) ?? PANELS[0]!
}

export interface SearchableSetting {
  title: string
  description: string
  panel: PanelId
  icon: SettingsIconComponent
}

export const SEARCHABLE_SETTINGS: ReadonlyArray<SearchableSetting> = PANELS.map((panel) => ({
  title: panel.label,
  description: panel.description,
  panel: panel.id,
  icon: panel.icon,
}))

export const settingMatchesSearch = (
  setting: SearchableSetting,
  normalizedQuery: string,
): boolean => {
  return `${setting.title} ${setting.description}`.toLowerCase().includes(normalizedQuery)
}
