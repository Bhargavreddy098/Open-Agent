/**
 * @file settingsData.ts
 * @input The settings-surface icon map
 * @output Panel registry, search catalog, preference defaults, shortcut definitions
 * @position Pure data for SettingsDialog; no React, no transport, no browser access
 *
 * The registry is the one list both shells read. Groups are the navigation's
 * sections and the narrow tab strip's order, so a panel cannot drift out of one
 * by being added to the other.
 *
 * The "This app" group renders OpenAgent's real provider, plugin, and sidecar
 * settings. The remaining groups are the template's preference panels and keep
 * their own local state; they never call the sidecar.
 */

import type { ComponentType, SVGProps } from "react"
import {
  ClockIcon,
  CodeIcon,
  ComposeIcon,
  CreditCardIcon,
  DesktopIcon,
  DownloadIcon,
  GlobeIcon,
  HelpIcon,
  IntegrationIcon,
  KeyIcon,
  KeyboardIcon,
  LockIcon,
  MailIcon,
  MenuIcon,
  ModelsIcon,
  MoonIcon,
  NotificationIcon,
  PaintBrushIcon,
  PanelLeftIcon,
  PluginsIcon,
  SaveIcon,
  SearchIcon,
  ServerIcon,
  SettingsIcon,
  ShieldIcon,
  SunIcon,
  UserCircleIcon,
} from "./settingsIcons.tsx"

export type SettingsIconComponent = ComponentType<SVGProps<SVGSVGElement>>

export type PanelId =
  | "models"
  | "plugins"
  | "sidecar"
  | "profile"
  | "security"
  | "billing"
  | "appearance"
  | "notifications"
  | "shortcuts"
  | "language"
  | "privacy"
  | "integrations"
  | "developer"

/** The template's preference panels, i.e. every destination the runtime does not own. */
export type PreferencePanelId = Exclude<PanelId, "models" | "plugins" | "sidecar">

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
  {
    label: "Account",
    panels: [
      {
        id: "profile",
        label: "Profile",
        description: "How you appear to everyone else in the workspace.",
        icon: UserCircleIcon,
      },
      {
        id: "security",
        label: "Login & security",
        description: "Sign-in methods and the devices signed in right now.",
        icon: LockIcon,
      },
      {
        id: "billing",
        label: "Billing",
        description: "Your plan, seats, and where invoices are sent.",
        icon: CreditCardIcon,
      },
    ],
  },
  {
    label: "Workspace",
    panels: [
      {
        id: "appearance",
        label: "Appearance",
        description: "Theme and density for this window.",
        icon: PaintBrushIcon,
      },
      {
        id: "notifications",
        label: "Notifications",
        description: "What reaches you, and where it arrives.",
        icon: NotificationIcon,
      },
      {
        id: "shortcuts",
        label: "Keyboard shortcuts",
        description: "Rebind or switch off any shortcut on this surface.",
        icon: KeyboardIcon,
      },
      {
        id: "language",
        label: "Language & region",
        description: "Language, formats, and time zone.",
        icon: GlobeIcon,
      },
    ],
  },
  {
    label: "Advanced",
    panels: [
      {
        id: "privacy",
        label: "Privacy",
        description: "What you share, and what we keep.",
        icon: ShieldIcon,
      },
      {
        id: "integrations",
        label: "Connected apps",
        description: "Services with access to this workspace.",
        icon: IntegrationIcon,
      },
      {
        id: "developer",
        label: "Developer",
        description: "API access and pre-release features.",
        icon: CodeIcon,
      },
    ],
  },
  {
    // The app's own settings. The panels are the real provider, plugin, and
    // sidecar surfaces, so every control on this tab reaches the local runtime.
    label: "This app",
    panels: [
      {
        id: "models",
        label: "Models",
        description: "Providers, credentials, and the models they expose.",
        icon: ModelsIcon,
      },
      {
        id: "plugins",
        label: "Plugins",
        description: "Installed plugins and the tools they add.",
        icon: PluginsIcon,
      },
      {
        id: "sidecar",
        label: "Sidecar",
        description: "The local runtime that hosts providers and models.",
        icon: ServerIcon,
      },
    ],
  },
] as const

export const PANELS: ReadonlyArray<PanelConfig> = PANEL_GROUPS.flatMap((group) => group.panels)

/** Opens on the app's real settings, not on a preference panel. */
export const DEFAULT_PANEL: PanelId = "models"

export const RUNTIME_PANELS: ReadonlyArray<PanelId> = ["models", "plugins", "sidecar"]

export function isRuntimePanel(panel: PanelId): boolean {
  return RUNTIME_PANELS.includes(panel)
}

export function panelConfig(id: PanelId): PanelConfig {
  return PANELS.find((panel) => panel.id === id) ?? PANELS[0]!
}

export interface SearchableSetting {
  readonly title: string
  readonly description: string
  readonly panel: PanelId
  readonly icon: SettingsIconComponent
}

/**
 * The search catalog. A setting stays findable by the words people actually
 * reach for, which are rarely the words on its label.
 */
export const SEARCHABLE_SETTINGS: ReadonlyArray<SearchableSetting> = [
  {
    title: "Providers",
    description: "Connect a provider and import its models",
    panel: "models",
    icon: ModelsIcon,
  },
  {
    title: "API keys and OAuth",
    description: "Credentials stored in the system vault",
    panel: "models",
    icon: KeyIcon,
  },
  {
    title: "Plugins",
    description: "Enable or remove plugin-provided tools",
    panel: "plugins",
    icon: PluginsIcon,
  },
  {
    title: "Restart sidecar",
    description: "Restart the local runtime and reload providers",
    panel: "sidecar",
    icon: ServerIcon,
  },
  {
    title: "Display name",
    description: "The name shown on your posts and comments",
    panel: "profile",
    icon: UserCircleIcon,
  },
  {
    title: "Two-factor authentication",
    description: "Require a second step when signing in",
    panel: "security",
    icon: KeyIcon,
  },
  {
    title: "Active sessions",
    description: "Devices currently signed in to this account",
    panel: "security",
    icon: DesktopIcon,
  },
  {
    title: "Plan",
    description: "Your current subscription and seat count",
    panel: "billing",
    icon: CreditCardIcon,
  },
  {
    title: "Color theme",
    description: "Light, dark, or follow the system",
    panel: "appearance",
    icon: PaintBrushIcon,
  },
  {
    title: "Interface density",
    description: "How much breathing room rows and lists get",
    panel: "appearance",
    icon: MenuIcon,
  },
  {
    title: "Email notifications",
    description: "Mentions, comments, and the weekly digest",
    panel: "notifications",
    icon: MailIcon,
  },
  {
    title: "Quiet hours",
    description: "Hold desktop notifications until the morning",
    panel: "notifications",
    icon: ClockIcon,
  },
  {
    title: "Keyboard shortcuts",
    description: "Rebind a shortcut, or switch one off",
    panel: "shortcuts",
    icon: KeyboardIcon,
  },
  {
    title: "Time zone",
    description: "Used for scheduling and timestamps",
    panel: "language",
    icon: GlobeIcon,
  },
  {
    title: "Read receipts",
    description: "Let people see when you have read a message",
    panel: "privacy",
    icon: ShieldIcon,
  },
  {
    title: "Export my data",
    description: "Download everything this account holds",
    panel: "privacy",
    icon: DownloadIcon,
  },
  {
    title: "Connected apps",
    description: "Calendar, storage, and chat integrations",
    panel: "integrations",
    icon: IntegrationIcon,
  },
  {
    title: "API access",
    description: "Personal access tokens and webhooks",
    panel: "developer",
    icon: CodeIcon,
  },
]

export function settingMatchesSearch(
  setting: SearchableSetting,
  normalizedQuery: string,
): boolean {
  return (
    setting.title.toLowerCase().includes(normalizedQuery) ||
    setting.description.toLowerCase().includes(normalizedQuery) ||
    panelConfig(setting.panel).label.toLowerCase().includes(normalizedQuery)
  )
}

export interface SettingsState {
  displayName: string
  jobTitle: string
  pronouns: string
  showLocalTime: boolean
  presence: string
  twoFactor: boolean
  billingEmail: string
  emailInvoices: boolean
  theme: "light" | "dark" | "system"
  accent: string
  font: string
  density: string
  reduceMotion: boolean
  emailMentions: boolean
  emailComments: boolean
  weeklyDigest: boolean
  desktopAlerts: boolean
  notificationSounds: boolean
  quietHours: string
  language: string
  region: string
  timezone: string
  weekStart: string
  discoverable: boolean
  readReceipts: boolean
  activityStatus: boolean
  personalization: boolean
  apiAccess: boolean
  webhookUrl: string
  earlyAccess: boolean
  verboseLogging: boolean
}

export const INITIAL_SETTINGS: SettingsState = {
  displayName: "Alex Johnson",
  jobTitle: "Product designer",
  pronouns: "they",
  showLocalTime: true,
  presence: "available",
  twoFactor: true,
  billingEmail: "billing@example.com",
  emailInvoices: true,
  theme: "system",
  accent: "blue",
  font: "system",
  density: "comfortable",
  reduceMotion: false,
  emailMentions: true,
  emailComments: false,
  weeklyDigest: true,
  desktopAlerts: true,
  notificationSounds: false,
  quietHours: "none",
  language: "en-US",
  region: "US",
  timezone: "PT",
  weekStart: "sun",
  discoverable: true,
  readReceipts: true,
  activityStatus: false,
  personalization: true,
  apiAccess: false,
  webhookUrl: "",
  earlyAccess: false,
  verboseLogging: false,
}

export type UpdateSetting = <K extends keyof SettingsState>(
  key: K,
  value: SettingsState[K],
) => void

export interface PanelProps {
  readonly settings: SettingsState
  readonly update: UpdateSetting
}

/* ------------------------------------------------------------------ *
 * Keyboard shortcuts
 * ------------------------------------------------------------------ */

export interface Chord {
  /** The platform's command key: Cmd on a Mac, Ctrl elsewhere. `Kbd` decides. */
  readonly mod?: boolean
  readonly shift?: boolean
  readonly alt?: boolean
  readonly key: string
}

export interface ShortcutDef {
  readonly id: string
  readonly label: string
  readonly icon: SettingsIconComponent
  readonly binding: Chord
}

export const SHORTCUTS: ReadonlyArray<ShortcutDef> = [
  { id: "search", label: "Search everything", icon: SearchIcon, binding: { mod: true, key: "k" } },
  { id: "new", label: "New item", icon: ComposeIcon, binding: { mod: true, key: "n" } },
  { id: "save", label: "Save", icon: SaveIcon, binding: { mod: true, key: "s" } },
  {
    id: "settings",
    label: "Open settings",
    icon: SettingsIcon,
    binding: { mod: true, key: "," },
  },
  {
    id: "sidebar",
    label: "Toggle the sidebar",
    icon: PanelLeftIcon,
    binding: { mod: true, shift: true, key: "b" },
  },
  {
    id: "help",
    label: "Shortcut cheat sheet",
    icon: HelpIcon,
    binding: { shift: true, key: "?" },
  },
]

/**
 * `KeyboardEvent.key` names `Kbd` does not already understand.
 *
 * `Kbd` lowercases each part and falls back to `key.toUpperCase()`, so "k", "F2"
 * and "?" need no entry. The arrows have short names in `Kbd`'s map, and "+" is
 * the character it splits `keys` on, so a literal plus takes the "plus" escape.
 */
const KBD_KEY_NAMES: Readonly<Record<string, string>> = {
  ArrowUp: "up",
  ArrowDown: "down",
  ArrowLeft: "left",
  ArrowRight: "right",
  "+": "plus",
  " ": "space",
}

/** A chord as `Kbd`'s `keys` string, in modifier order. */
export function chordKeys(chord: Chord): string {
  const parts: string[] = []
  if (chord.mod) parts.push("mod")
  if (chord.shift) parts.push("shift")
  if (chord.alt) parts.push("alt")
  parts.push(KBD_KEY_NAMES[chord.key] ?? chord.key)
  return parts.join("+")
}

/** The chord as words, for the accessible name behind the keycaps. */
export function chordLabel(chord: Chord): string {
  const parts: string[] = []
  if (chord.mod) parts.push("Mod")
  if (chord.shift) parts.push("Shift")
  if (chord.alt) parts.push("Alt")
  parts.push(chord.key === " " ? "Space" : chord.key.toUpperCase())
  return parts.join(" + ")
}

export interface ThemeChoice {
  readonly value: SettingsState["theme"]
  readonly label: string
  readonly scheme: SettingsState["theme"]
  readonly icon: SettingsIconComponent
}

export const THEME_CHOICES: ReadonlyArray<ThemeChoice> = [
  { value: "light", label: "Light", scheme: "light", icon: SunIcon },
  { value: "dark", label: "Dark", scheme: "dark", icon: MoonIcon },
  { value: "system", label: "System", scheme: "system", icon: DesktopIcon },
]

export interface InterfaceFont {
  readonly value: string
  readonly label: string
  readonly stack: string
}

export const INTERFACE_FONTS: ReadonlyArray<InterfaceFont> = [
  { value: "system", label: "System", stack: "var(--font-family-body)" },
  { value: "serif", label: "Serif", stack: 'Georgia, "Times New Roman", serif' },
  { value: "mono", label: "Monospace", stack: "var(--font-family-code)" },
]

export function interfaceFont(value: string): InterfaceFont {
  return INTERFACE_FONTS.find((font) => font.value === value) ?? INTERFACE_FONTS[0]!
}
