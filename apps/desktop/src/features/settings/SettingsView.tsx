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
  type ConnectionControls,
  type LoadCatalog,
  type ProviderRosterEntry,
} from "../providers/index.ts"
import { settingsShortcutLabel } from "../../platform/index.ts"
import type { ProviderLoadStatus, SidecarStatus } from "../../contracts/index.ts"
import { SettingsSidecarTab } from "./SettingsSidecarTab.tsx"

export type SettingsTab = "models" | "sidecar"

export interface SettingsViewProps {
  controls?: ConnectionControls
  activeTab: SettingsTab
  onTabChange: (tab: SettingsTab) => void
  roster: ReadonlyArray<ProviderRosterEntry>
  hasLoadedProviders: boolean
  providerLoadStatus?: ProviderLoadStatus | undefined
  providerLoadError?: string | undefined
  onRetryProviders?: (() => void) | undefined
  onCommitAlias: (providerId: string, raw: string) => AliasValidationResult
  aliasPersistenceWarning?: string | undefined
  onDismissAliasPersistenceWarning?: (() => void) | undefined
  catalogs: Catalogs
  loadCatalog: LoadCatalog
  onUseModelInChat: (providerId: string, modelId: string) => void
  sidecarStatus: SidecarStatus
  isPreview: boolean
  isRestarting: boolean
  restartError: string | undefined
  onRestartSidecar: () => Promise<void>
  onClose: () => void
  variant?: "page" | "embedded" | undefined
}

const SETTINGS_TABS: ReadonlyArray<{ id: SettingsTab; label: string }> = [
  { id: "models", label: "Models & Providers" },
  { id: "sidecar", label: "Sidecar" },
]

export const SettingsView = ({
  controls,
  activeTab,
  onTabChange,
  providerLoadStatus = "idle",
  providerLoadError,
  onRetryProviders,
  catalogs,
  loadCatalog,
  onUseModelInChat,
  sidecarStatus,
  isPreview,
  isRestarting,
  restartError,
  onRestartSidecar,
  onClose,
  variant = "page",
}: SettingsViewProps) => {
  const headerRef = useRef<HTMLElement>(null)
  const isEmbedded = variant === "embedded"
  const isRuntimeReady = !isPreview && sidecarStatus.state === "running" && !isRestarting
  const shortcut = settingsShortcutLabel()

  useEffect(() => {
    if (isEmbedded) return
    headerRef.current?.querySelector<HTMLButtonElement>('[data-settings-back="true"]')?.focus()
  }, [isEmbedded])

  const handleTabChange = (value: string) => {
    const nextTab = SETTINGS_TABS.find((tab) => tab.id === value)
    if (nextTab) {
      onTabChange(nextTab.id)
    }
  }

  const content = (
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
            controls={controls}
            providerLoadStatus={providerLoadStatus}
            providerLoadError={providerLoadError}
            onRetryProviders={onRetryProviders}
            catalogs={catalogs}
            loadCatalog={loadCatalog}
            onUseModelInChat={onUseModelInChat}
            isPreview={isPreview}
            isRuntimeReady={isRuntimeReady}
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
        {content}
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
        <TabList value={activeTab} role="tablist" onChange={handleTabChange} size="sm">
          {SETTINGS_TABS.map((tab) => (
            <Tab key={tab.id} value={tab.id} label={tab.label} panelId={`${tab.id}-tab`} />
          ))}
        </TabList>
      </Stack>

      <Stack className="min-h-0 flex-1">{content}</Stack>
    </Stack>
  )
}
