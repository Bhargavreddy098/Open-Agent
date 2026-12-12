import { Button } from "@astryxdesign/core/Button"
import { Icon } from "@astryxdesign/core/Icon"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Stack } from "@astryxdesign/core/Stack"
import { Tab, TabList } from "@astryxdesign/core/TabList"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useRef } from "react"
import {
  SettingsModelsTab,
  type AliasValidationResult,
  type Catalogs,
  type LoadCatalog,
  type ProviderAuthSessionController,
  type ProviderRosterEntry,
} from "../providers/index.ts"
import { settingsShortcutLabel } from "../../platform/index.ts"
import type { SidecarClient, SidecarIpcBridge } from "../../transport/index.ts"
import type {
  DiscoveredModelCatalog,
  ProviderLoadStatus,
  SidecarStatus,
} from "../../contracts/index.ts"
import { PluginsPanel } from "../plugins/index.ts"
import { SettingsSidecarTab } from "./SettingsSidecarTab.tsx"

export type SettingsTab = "models" | "plugins" | "sidecar"

export interface SettingsViewProps {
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
  /**
   * `page` is the full Settings surface with its own header and tabs.
   * `embedded` renders only the active tab's body, for the settings dialog,
   * which owns the navigation and the close control.
   */
  readonly variant?: "page" | "embedded" | undefined
}

const SETTINGS_TABS: ReadonlyArray<{ readonly id: SettingsTab; readonly label: string }> = [
  { id: "models", label: "Models" },
  { id: "plugins", label: "Plugins" },
  { id: "sidecar", label: "Sidecar" },
]

/**
 * Settings inside the main panel.
 *
 * Horizontal Models / Plugins / Sidecar tabs replace the old settings rail. The provider
 * choice lives in a dropdown at the top of the Models form, so the form keeps the full
 * content width instead of sharing it with a permanent provider column.
 *
 * Embedded in the settings dialog (`variant="embedded"`), the dialog's own navigation selects
 * the tab, so the header and tab list are omitted and only the body is rendered. Embedded
 * bodies fill the dialog's content pane; each panel caps its own readable column.
 */
export function SettingsView(props: SettingsViewProps): React.JSX.Element {
  const {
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
    variant = "page",
  } = props
  const isRuntimeReady = !isPreview && sidecarStatus.state === "running" && !isRestarting
  const shortcut = settingsShortcutLabel()
  const headerRef = useRef<HTMLElement>(null)
  const isEmbedded = variant === "embedded"

  useEffect(() => {
    if (isEmbedded) return
    headerRef.current?.querySelector<HTMLButtonElement>('[data-settings-back="true"]')?.focus()
  }, [isEmbedded])

  const body = (
    <>
      {activeTab === "models" && (
        <Stack
          className={
            isEmbedded
              ? "h-full min-h-0 w-full"
              : "mx-auto h-full min-h-0 w-full max-w-settings px-6 pt-4"
          }
        >
          <SettingsModelsTab
            roster={roster}
            hasLoadedProviders={hasLoadedProviders}
            providerLoadStatus={providerLoadStatus}
            providerLoadError={providerLoadError}
            onRetryProviders={onRetryProviders}
            selectedProviderId={selectedProviderId}
            hasManualProviderSelection={hasManualProviderSelection}
            hasAppliedConnectedDefault={hasAppliedConnectedDefault}
            {...(onMarkAppliedConnectedDefault ? { onMarkAppliedConnectedDefault } : {})}
            onSelectProvider={onSelectProvider}
            onCommitAlias={onCommitAlias}
            {...(aliasPersistenceWarning !== undefined ? { aliasPersistenceWarning } : {})}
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
        <Stack
          className={
            isEmbedded
              ? "h-full min-h-0 w-full overflow-y-auto overscroll-contain"
              : "mx-auto h-full min-h-0 w-full max-w-settings overflow-y-auto overscroll-contain"
          }
        >
          <PluginsPanel
            client={client}
            isPreview={isPreview}
            isReady={isRuntimeReady}
            onRegistryChange={onPluginRegistryChange}
          />
        </Stack>
      )}

      {activeTab === "sidecar" && (
        <Stack
          className={
            isEmbedded
              ? "h-full min-h-0 w-full overflow-y-auto overscroll-contain"
              : "mx-auto h-full min-h-0 w-full max-w-settings overflow-y-auto overscroll-contain"
          }
        >
          <SettingsSidecarTab
            sidecarStatus={sidecarStatus}
            isPreview={isPreview}
            isRestarting={isRestarting}
            restartError={restartError}
            onRestartSidecar={onRestartSidecar}
          />
        </Stack>
      )}
    </>
  )

  if (isEmbedded) {
    return (
      <Stack className="h-full min-h-0 w-full" data-settings-runtime-body>
        {body}
      </Stack>
    )
  }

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

      <Stack className="min-h-0 flex-1">{body}</Stack>
    </Stack>
  )
}
