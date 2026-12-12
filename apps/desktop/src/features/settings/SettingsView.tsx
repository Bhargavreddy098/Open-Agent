import { Button } from "@astryxdesign/core/Button"
import { Icon } from "@astryxdesign/core/Icon"
import { Kbd } from "@astryxdesign/core/Kbd"
import { List, ListItem } from "@astryxdesign/core/List"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Tab, TabList } from "@astryxdesign/core/TabList"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useRef } from "react"
import type { ProviderRosterEntry } from "../chat-session.ts"
import { settingsShortcutLabel } from "../design-tokens.ts"
import type { Catalogs, LoadCatalog } from "../model-catalogs.ts"
import type { AliasValidationResult } from "../provider-aliases.ts"
import type { ProviderAuthSessionController } from "../provider-auth-session.ts"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type {
  DiscoveredModelCatalog,
  ProviderConnectionStatus,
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

function providerDotVariant(
  status: ProviderConnectionStatus,
): "success" | "warning" | "error" | "neutral" {
  if (status === "connected") return "success"
  if (status === "connecting" || status === "expired") return "warning"
  if (status === "error") return "error"
  return "neutral"
}

/**
 * Settings inside the main panel.
 *
 * Horizontal Models / Plugins / Sidecar tabs replace the old settings rail. Models is the only
 * tab with the 220px provider roster beside a form that caps at 640px inside the 820px Settings
 * container (D1).
 */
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
  const headerRef = useRef<HTMLElement>(null)

  useEffect(() => {
    headerRef.current?.querySelector<HTMLButtonElement>('[data-settings-back="true"]')?.focus()
  }, [])

  return (
    <Stack as="section" aria-label="Settings" height="100%" className="min-h-0 bg-panel">
      <Stack
        as="header"
        ref={headerRef}
        direction="horizontal"
        align="center"
        justify="between"
        gap={2}
        className="h-topbar shrink-0 border-b border-header-rule px-6"
      >
        <Text type="label" weight="medium">
          Settings
        </Text>
        <Stack direction="horizontal" align="center" gap={2} className="shrink-0">
          <Text type="supporting" size="xsm" color="secondary">
            Toggle
          </Text>
          <Kbd keys={shortcut} />
          <Button
            data-settings-back="true"
            variant="ghost"
            size="sm"
            isIconOnly
            label="Close settings"
            icon={<Icon icon="close" size="sm" />}
            onClick={onClose}
          />
        </Stack>
      </Stack>

      <Stack className="shrink-0 px-6 pt-4">
        <TabList
          value={activeTab}
          role="tablist"
          onChange={(value) => {
            const next = SETTINGS_TABS.find((tab) => tab.id === value)
            if (next) onTabChange(next.id)
          }}
          size="sm"
        >
          {SETTINGS_TABS.map((tab) => (
            <Tab key={tab.id} value={tab.id} label={tab.label} panelId={`${tab.id}-tab`} />
          ))}
        </TabList>
      </Stack>

      <Stack className="min-h-0 flex-1">
        {activeTab === "models" && (
          <Stack
            direction="horizontal"
            className="mx-auto h-full min-h-0 w-full max-w-settings gap-6 px-6 pt-4"
          >
            <Stack as="nav" aria-label="Providers" className="w-providers shrink-0 pt-1">
              <Text type="supporting" size="xsm" color="secondary" className="px-2 pb-2">
                Providers
              </Text>
              {providerLoadStatus === "error" ? (
                <Text type="supporting" size="xsm" color="secondary" className="px-2">
                  {providerLoadError ?? "Providers could not be loaded."}
                </Text>
              ) : roster.length === 0 ? (
                <Text type="supporting" size="xsm" color="secondary" className="px-2">
                  {hasLoadedProviders ? "No providers available." : "Loading providersâ€¦"}
                </Text>
              ) : (
                <List density="compact" edge="flush">
                  {roster.map((item) => (
                    <ListItem
                      key={item.providerId}
                      itemKey={item.providerId}
                      isSelected={item.providerId === selectedProviderId}
                      onClick={() => onSelectProvider(item.providerId, true)}
                      label={
                        <Stack direction="horizontal" align="center" gap={2} className="min-w-0">
                          <StatusDot
                            variant={providerDotVariant(item.status)}
                            label={item.statusLabel}
                          />
                          <Text size="sm" weight="medium" className="truncate">
                            {item.displayName}
                          </Text>
                        </Stack>
                      }
                      endContent={
                        <Text type="supporting" size="xsm" color="secondary">
                          {item.modelCount}
                        </Text>
                      }
                    />
                  ))}
                </List>
              )}
              {providerLoadStatus === "error" && onRetryProviders && (
                <Stack className="px-2 pt-2">
                  <Button
                    size="sm"
                    variant="secondary"
                    label="Retry loading providers"
                    onClick={onRetryProviders}
                  />
                </Stack>
              )}
            </Stack>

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
          </Stack>
        )}

        {activeTab === "plugins" && (
          <Stack className="mx-auto h-full min-h-0 w-full max-w-settings overflow-y-auto overscroll-contain">
            <PluginsPanel
              client={client}
              isPreview={isPreview}
              isReady={isRuntimeReady}
              onRegistryChange={onPluginRegistryChange}
            />
          </Stack>
        )}

        {activeTab === "sidecar" && (
          <Stack className="mx-auto h-full min-h-0 w-full max-w-settings overflow-y-auto overscroll-contain">
            <SettingsSidecarTab
              sidecarStatus={sidecarStatus}
              isPreview={isPreview}
              isRestarting={isRestarting}
              restartError={restartError}
              onRestartSidecar={onRestartSidecar}
            />
          </Stack>
        )}
      </Stack>
    </Stack>
  )
}
