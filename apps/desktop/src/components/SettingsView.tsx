import { Button } from "@astryxdesign/core/Button"
import { Divider } from "@astryxdesign/core/Divider"
import { Icon } from "@astryxdesign/core/Icon"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useRef } from "react"
import type { ProviderRosterEntry } from "../chat-session.ts"
import { escapeShortcutLabel, settingsShortcutLabel } from "../design-tokens.ts"
import type { Catalogs, LoadCatalog } from "../model-catalogs.ts"
import type { AliasValidationResult } from "../provider-aliases.ts"
import type { ProviderAuthSessionController } from "../provider-auth-session.ts"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type {
  DiscoveredModelCatalog,
  ProviderLoadStatus,
  SidecarStatus,
} from "../types/sidecar.ts"
import { PluginsPanel } from "./PluginsPanel.tsx"
import { SettingsModelsTab } from "./SettingsModelsTab.tsx"
import { SettingsSidecarTab } from "./SettingsSidecarTab.tsx"

export type SettingsTab = "models" | "plugins" | "sidecar"

interface SettingsViewProps {
  readonly activeTab: SettingsTab
  readonly onTabChange: (tab: SettingsTab) => void
  readonly selectedProviderId: string | undefined
  readonly hasManualProviderSelection?: boolean | undefined
  readonly hasAppliedConnectedDefault?: boolean | undefined
  readonly onMarkAppliedConnectedDefault?: (() => void) | undefined
  readonly onSelectProvider: (providerId: string | undefined, manual?: boolean) => void
  readonly roster: ReadonlyArray<ProviderRosterEntry>
  readonly hasLoadedProviders: boolean
  readonly providerLoadStatus?: ProviderLoadStatus | undefined
  readonly providerLoadError?: string | undefined
  readonly onRetryProviders?: (() => void) | undefined
  readonly onCommitAlias: (providerId: string, raw: string) => AliasValidationResult
  readonly aliasPersistenceWarning?: string | undefined
  readonly onDismissAliasPersistenceWarning?: (() => void) | undefined
  readonly client: SidecarClient
  readonly ipc: SidecarIpcBridge
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly clearCatalog: (providerId: string) => void
  readonly authSession: ProviderAuthSessionController
  readonly reloadProviders: () => Promise<void>
  readonly onPluginRegistryChange: (removedPluginId?: string) => Promise<void>
  readonly onModelsImported: (providerId: string, catalog: DiscoveredModelCatalog) => void
  readonly onUseModelInChat: (providerId: string, modelId: string) => void
  readonly sidecarStatus: SidecarStatus
  readonly isPreview: boolean
  readonly isRestarting: boolean
  readonly restartError: string | undefined
  readonly onRestartSidecar: () => Promise<void>
  readonly onClose: () => void
}

const SETTINGS_TABS: ReadonlyArray<{ readonly id: SettingsTab; readonly label: string }> = [
  { id: "models", label: "Models" },
  { id: "plugins", label: "Plugins" },
  { id: "sidecar", label: "Sidecar" },
]

export function SettingsView({
  activeTab,
  onTabChange,
  selectedProviderId,
  hasManualProviderSelection = false,
  hasAppliedConnectedDefault = false,
  onMarkAppliedConnectedDefault,
  onSelectProvider,
  roster,
  hasLoadedProviders,
  providerLoadStatus = "idle",
  providerLoadError,
  onRetryProviders,
  onCommitAlias,
  aliasPersistenceWarning,
  onDismissAliasPersistenceWarning,
  client,
  ipc,
  catalogs,
  loadCatalog,
  clearCatalog,
  authSession,
  reloadProviders,
  onPluginRegistryChange,
  onModelsImported,
  onUseModelInChat,
  sidecarStatus,
  isPreview,
  isRestarting,
  restartError,
  onRestartSidecar,
  onClose,
}: SettingsViewProps): React.JSX.Element {
  const isRuntimeReady = !isPreview && sidecarStatus.state === "running" && !isRestarting
  const shortcut = settingsShortcutLabel()
  const navRef = useRef<HTMLElement>(null)

  useEffect(() => {
    navRef.current?.querySelector<HTMLButtonElement>('[data-settings-back="true"]')?.focus()
  }, [])

  return (
    <Stack
      as="section"
      direction="horizontal"
      role="region"
      aria-label="Settings"
      width="100%"
      height="100dvh"
      className="overflow-hidden bg-canvas text-ink"
    >
      <Stack
        as="nav"
        ref={navRef}
        aria-label="Settings navigation"
        height="100%"
        justify="between"
        className="w-settings shrink-0 border-r border-line bg-pane"
      >
        <Stack gap={0}>
          <Stack
            direction="horizontal"
            align="center"
            justify="between"
            className="h-topbar shrink-0 border-b border-line px-3"
          >
            <Button
              data-settings-back="true"
              variant="ghost"
              size="sm"
              label="Back to Chat"
              icon={<Icon icon="chevronLeft" size="sm" />}
              onClick={onClose}
            />
            <Kbd keys={escapeShortcutLabel()} />
          </Stack>

          <Stack padding={3} gap={2}>
            <Stack paddingInline={2} paddingBlockStart={1}>
              <Text type="supporting" size="xsm" weight="medium" color="secondary">
                Settings
              </Text>
            </Stack>

            <Stack
              role="tablist"
              aria-label="Settings sections"
              gap={1}
              className="[&_button]:justify-start"
            >
              {SETTINGS_TABS.map((tab) => {
                const isSelected = activeTab === tab.id
                return (
                  <div
                    key={tab.id}
                    data-active-rule={isSelected ? "true" : "false"}
                    className={
                      isSelected
                        ? "border-l-2 border-signal pl-1"
                        : "border-l-2 border-transparent pl-1"
                    }
                  >
                    <Button
                      role="tab"
                      aria-selected={isSelected}
                      aria-controls={`${tab.id}-tab`}
                      aria-current={isSelected ? "page" : undefined}
                      variant="ghost"
                      size="sm"
                      width="100%"
                      label={tab.label}
                      onClick={() => onTabChange(tab.id)}
                    />
                  </div>
                )
              })}
            </Stack>
          </Stack>
        </Stack>

        <Stack gap={0}>
          <Divider />
          <Stack padding={3} direction="horizontal" align="center" justify="between" gap={2}>
            <Text type="supporting" size="xsm" color="secondary">
              Toggle
            </Text>
            <Kbd keys={shortcut} />
          </Stack>
        </Stack>
      </Stack>

      <Stack
        as="main"
        aria-label="Settings content"
        direction="horizontal"
        className="min-w-0 flex-1 overflow-hidden bg-canvas"
      >
        {activeTab === "models" && (
          <SettingsModelsTab
            roster={roster}
            hasLoadedProviders={hasLoadedProviders}
            providerLoadStatus={providerLoadStatus}
            providerLoadError={providerLoadError}
            onRetryProviders={onRetryProviders}
            selectedProviderId={selectedProviderId}
            hasManualProviderSelection={hasManualProviderSelection}
            hasAppliedConnectedDefault={hasAppliedConnectedDefault}
            {...(onMarkAppliedConnectedDefault
              ? { onMarkAppliedConnectedDefault }
              : {})}
            onSelectProvider={onSelectProvider}
            onCommitAlias={onCommitAlias}
            {...(aliasPersistenceWarning !== undefined
              ? { aliasPersistenceWarning }
              : {})}
            {...(onDismissAliasPersistenceWarning
              ? { onDismissAliasPersistenceWarning }
              : {})}
            client={client}
            ipc={ipc}
            catalogs={catalogs}
            loadCatalog={loadCatalog}
            clearCatalog={clearCatalog}
            authSession={authSession}
            reloadProviders={reloadProviders}
            onModelsImported={onModelsImported}
            onUseModelInChat={onUseModelInChat}
            isPreview={isPreview}
            isRuntimeReady={isRuntimeReady}
          />
        )}
        {activeTab === "plugins" && (
          <Stack className="min-w-0 flex-1 overflow-y-auto overscroll-contain">
            <PluginsPanel
              client={client}
              isPreview={isPreview}
              isReady={isRuntimeReady}
              onRegistryChange={onPluginRegistryChange}
            />
          </Stack>
        )}
        {activeTab === "sidecar" && (
          <SettingsSidecarTab
            sidecarStatus={sidecarStatus}
            isPreview={isPreview}
            isRestarting={isRestarting}
            restartError={restartError}
            onRestartSidecar={onRestartSidecar}
          />
        )}
      </Stack>
    </Stack>
  )
}
