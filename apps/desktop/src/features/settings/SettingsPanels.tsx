import { Button } from "@astryxdesign/core/Button"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { isMacPlatform, settingsShortcutLabel, useAppearance, type AppearanceMode } from "../../platform/index.ts"
import type { PreferencePanelId } from "./settingsData.ts"

const MODES: ReadonlyArray<{ readonly id: AppearanceMode; readonly title: string; readonly description: string }> = [
  { id: "light", title: "Light", description: "A clean, bright workspace" },
  { id: "dark", title: "Dark", description: "A low-light workspace" },
  { id: "system", title: "System", description: "Follow your device" },
]

/** Real theme preference applied at the Astryx root; no simulated settings. */
function AppearancePanel(): React.JSX.Element {
  const appearance = useAppearance()
  return <Stack gap={4}>
    <Text type="label" weight="medium">Color theme</Text>
    <div className="oa-theme-grid">
      {MODES.map(mode => {
        const isSelected = appearance?.mode === mode.id
        return (
          <div className="oa-theme-choice" data-selected={isSelected ? "true" : undefined} key={mode.id}>
            <div className={`oa-theme-preview oa-theme-preview--${mode.id}`} aria-hidden="true">
              <span /><div><i /><i /><i /></div>
            </div>
            <Button
              label={mode.title}
              size="sm"
              variant={isSelected ? "primary" : "secondary"}
              aria-pressed={isSelected}
              isDisabled={!appearance}
              onClick={() => appearance?.setMode(mode.id)}
            />
            <Text size="xsm" color="secondary">{mode.description}</Text>
          </div>
        )
      })}
    </div>
    {appearance?.persistenceWarning && <Text role="alert" color="secondary">Theme changed for this session, but could not be saved.</Text>}
    {!appearance && <Text color="secondary">Theme preferences are available in the application root.</Text>}
  </Stack>
}

/** Only actual implemented keybindings; no fake remapping controls. */
function ShortcutsPanel(): React.JSX.Element {
  const rows = [
    { label: "Open or close Settings", keys: settingsShortcutLabel() },
    { label: "Open model picker", keys: isMacPlatform() ? "⌘+/" : "Ctrl+/" },
    { label: "Send prompt", keys: "Enter" },
    { label: "Insert new line", keys: "Shift+Enter" },
    { label: "Stop active response", keys: "Esc" },
  ]
  return <Stack gap={3}>
    <div className="oa-diagnostics-card">
      {rows.map(row => <div className="oa-diagnostics-row" key={row.label}>
        <Text weight="medium">{row.label}</Text><Kbd keys={row.keys} />
      </div>)}
    </div>
    <Text size="sm" color="secondary">Model selection requires an active desktop runtime. Stop interrupts the current response.</Text>
  </Stack>
}

export function SettingsPanelBody({ panel }: { readonly panel: PreferencePanelId }): React.JSX.Element {
  return panel === "appearance" ? <AppearancePanel /> : <ShortcutsPanel />
}
