import { Button } from "@astryxdesign/core/Button"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import {
  isMacPlatform,
  settingsShortcutLabel,
  useAppearance,
  type AppearanceMode,
} from "../../platform/index.ts"
import type { PreferencePanelId } from "./settingsData.ts"

const APPEARANCE_MODES: ReadonlyArray<{
  id: AppearanceMode
  title: string
  description: string
}> = [
  { id: "light", title: "Light", description: "A clean, bright workspace" },
  { id: "dark", title: "Dark", description: "A low-light workspace" },
  { id: "system", title: "System", description: "Follow your device" },
]

const AppearancePanel = () => {
  const appearance = useAppearance()

  const handleSelectMode = (mode: AppearanceMode) => {
    appearance?.setMode(mode)
  }

  return (
    <Stack gap={4}>
      <Text type="label" weight="medium">
        Color theme
      </Text>

      <div className="oa-theme-grid">
        {APPEARANCE_MODES.map((mode) => {
          const isSelected = appearance?.mode === mode.id
          return (
            <div
              key={mode.id}
              className="oa-theme-choice"
              data-selected={isSelected ? "true" : undefined}
            >
              <div className={`oa-theme-preview oa-theme-preview--${mode.id}`} aria-hidden="true">
                <span />
                <div>
                  <i />
                  <i />
                  <i />
                </div>
              </div>
              <Button
                label={mode.title}
                size="sm"
                variant={isSelected ? "primary" : "secondary"}
                aria-pressed={isSelected}
                isDisabled={!appearance}
                onClick={() => handleSelectMode(mode.id)}
              />
              <Text size="xsm" color="secondary">
                {mode.description}
              </Text>
            </div>
          )
        })}
      </div>

      {appearance?.persistenceWarning && (
        <Text role="alert" color="secondary">
          Theme changed for this session, but could not be saved.
        </Text>
      )}

      {!appearance && (
        <Text color="secondary">Theme preferences are available in the application root.</Text>
      )}
    </Stack>
  )
}

const ShortcutsPanel = () => {
  const shortcutRows = [
    { label: "Open or close Settings", keys: settingsShortcutLabel() },
    { label: "Open model picker", keys: isMacPlatform() ? "⌘+/" : "Ctrl+/" },
    { label: "Send prompt", keys: "Enter" },
    { label: "Insert new line", keys: "Shift+Enter" },
    { label: "Stop active response", keys: "Esc" },
  ]

  return (
    <Stack gap={3}>
      <div className="oa-diagnostics-card">
        {shortcutRows.map((row) => (
          <div className="oa-diagnostics-row" key={row.label}>
            <Text weight="medium">{row.label}</Text>
            <Kbd keys={row.keys} />
          </div>
        ))}
      </div>

      <Text size="sm" color="secondary">
        Model selection requires an active desktop runtime. Stop interrupts the current response.
      </Text>
    </Stack>
  )
}

export const SettingsPanelBody = ({ panel }: { panel: PreferencePanelId }) => {
  return panel === "appearance" ? <AppearancePanel /> : <ShortcutsPanel />
}
