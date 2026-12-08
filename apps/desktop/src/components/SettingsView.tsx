import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Card } from "@astryxdesign/core/Card"
import { Divider } from "@astryxdesign/core/Divider"
import { Heading } from "@astryxdesign/core/Heading"
import { Icon } from "@astryxdesign/core/Icon"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useState } from "react"
import type { Catalogs, LoadCatalog } from "../model-catalogs.ts"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { DiscoveredModelCatalog, ProviderSummary, SidecarStatus } from "../types/sidecar.ts"
import { PluginsPanel } from "./PluginsPanel.tsx"
import { SettingsModelsTab } from "./SettingsModelsTab.tsx"

export type SettingsTab = "models" | "plugins" | "sidecar"

interface SettingsViewProps {
  readonly client: SidecarClient
  readonly ipc: SidecarIpcBridge
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly clearCatalog: (providerId: string) => void
  readonly reloadProviders: () => Promise<void>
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
  client,
  ipc,
  providers,
  catalogs,
  loadCatalog,
  clearCatalog,
  reloadProviders,
  onModelsImported,
  onUseModelInChat,
  sidecarStatus,
  isPreview,
  isRestarting,
  restartError,
  onRestartSidecar,
  onClose,
}: SettingsViewProps): React.JSX.Element {
  const [activeTab, setActiveTab] = useState<SettingsTab>("models")
  const isMac =
    typeof navigator !== "undefined" && navigator.platform.toUpperCase().indexOf("MAC") >= 0

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === "Escape") {
        event.preventDefault()
        onClose()
      }
    }
    window.addEventListener("keydown", onKeyDown)
    return () => window.removeEventListener("keydown", onKeyDown)
  }, [onClose])

  return (
    <Stack
      as="section"
      direction="horizontal"
      role="dialog"
      aria-modal="true"
      aria-label="Settings"
      width="100%"
      height="100dvh"
      className="overflow-hidden bg-canvas text-ink"
    >
      <Stack
        as="nav"
        aria-label="Settings navigation"
        height="100%"
        justify="between"
        className="w-settings shrink-0 border-r border-line bg-pane"
      >
        <Stack gap={0}>
          <Stack
            direction="horizontal"
            align="center"
            className="h-12 shrink-0 border-b border-line px-3 [&_button]:justify-start"
          >
            <Button
              variant="ghost"
              size="sm"
              width="100%"
              label="Back to Chat"
              icon={<Icon icon="chevronLeft" size="sm" />}
              onClick={onClose}
            />
          </Stack>

          <Stack padding={3} gap={2}>
            <Stack paddingInline={2} paddingBlockStart={1}>
              <Text type="supporting" size="xsm" weight="medium" color="secondary">
                Settings
              </Text>
            </Stack>

            <Stack role="tablist" aria-label="Settings sections" gap={1} className="[&_button]:justify-start">
              {SETTINGS_TABS.map((tab) => {
                const isSelected = activeTab === tab.id
                return (
                  <div
                    key={tab.id}
                    className={
                      isSelected
                        ? "rounded-lg border border-line bg-tint transition-colors duration-150"
                        : "rounded-lg transition-colors duration-150"
                    }
                  >
                    <Button
                      role="tab"
                      aria-selected={isSelected}
                      variant="ghost"
                      size="sm"
                      width="100%"
                      label={tab.label}
                      onClick={() => setActiveTab(tab.id)}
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
              Close
            </Text>
            <Stack direction="horizontal" align="center" gap={1.5}>
              <Kbd keys={isMac ? "⌘," : "Ctrl+,"} />
              <Text type="supporting" size="xsm" color="secondary">
                /
              </Text>
              <Kbd keys="Esc" />
            </Stack>
          </Stack>
        </Stack>
      </Stack>

      <Stack direction="horizontal" className="min-w-0 flex-1 overflow-hidden bg-canvas">
        {activeTab === "models" && (
          <SettingsModelsTab
            client={client}
            ipc={ipc}
            providers={providers}
            catalogs={catalogs}
            loadCatalog={loadCatalog}
            clearCatalog={clearCatalog}
            reloadProviders={reloadProviders}
            onModelsImported={onModelsImported}
            onUseModelInChat={onUseModelInChat}
          />
        )}
        {activeTab === "plugins" && (
          <Stack className="min-w-0 flex-1 overflow-y-auto overscroll-contain">
            <PluginsPanel client={client} isReady={!isPreview} onRegistryChange={reloadProviders} />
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

function SettingsSidecarTab({
  sidecarStatus,
  isPreview,
  isRestarting,
  restartError,
  onRestartSidecar,
}: {
  readonly sidecarStatus: SidecarStatus
  readonly isPreview: boolean
  readonly isRestarting: boolean
  readonly restartError: string | undefined
  readonly onRestartSidecar: () => Promise<void>
}): React.JSX.Element {
  return (
    <Stack className="min-w-0 flex-1 overflow-y-auto overscroll-contain">
      <Stack padding={6} gap={5} className="w-full max-w-settings-form">
        <Heading level={1}>Sidecar</Heading>

        {isPreview ? (
          <Banner
            status="info"
            title="Browser Preview"
            description="Tauri native runtime is unavailable. Provider management and sidecar controls are disabled."
          />
        ) : (
          <Card padding={4}>
            <Stack gap={4}>
              <Stack direction="horizontal" align="center" justify="between" gap={3}>
                <Stack gap={1}>
                  <Text type="label" weight="semibold">
                    Runtime Status
                  </Text>
                  <Text type="supporting" size="sm" color="secondary">
                    Local HTTP/SSE process bound to 127.0.0.1
                  </Text>
                </Stack>
                <Stack direction="horizontal" align="center" gap={2}>
                  <StatusDot
                    variant={
                      sidecarStatus.state === "running"
                        ? "success"
                        : sidecarStatus.state === "error"
                          ? "error"
                          : "warning"
                    }
                    label={
                      sidecarStatus.state === "running"
                        ? "Running"
                        : sidecarStatus.state === "error"
                          ? "Error"
                          : sidecarStatus.state
                    }
                    isPulsing={
                      sidecarStatus.state === "starting" || sidecarStatus.state === "restarting"
                    }
                  />
                  <Text size="sm" weight="medium">
                    {sidecarStatus.state === "running"
                      ? "Running"
                      : sidecarStatus.state === "error"
                        ? "Error"
                        : sidecarStatus.state}
                  </Text>
                </Stack>
              </Stack>

              {sidecarStatus.port != null && (
                <>
                  <Divider />
                  <Stack direction="horizontal" align="center" justify="between" gap={2}>
                    <Text type="code" size="sm" hasTabularNumbers>
                      127.0.0.1:{sidecarStatus.port}
                    </Text>
                    <Text type="supporting" size="sm" color="secondary" hasTabularNumbers>
                      Restarts: {sidecarStatus.restartCount}
                    </Text>
                  </Stack>
                </>
              )}

              {(restartError || sidecarStatus.lastError) && (
                <Banner
                  status="error"
                  title={restartError ? "Restart failed" : "Sidecar error"}
                  description={restartError || sidecarStatus.lastError || ""}
                />
              )}

              <Stack align="start">
                <Button
                  size="sm"
                  variant="secondary"
                  label="Restart Sidecar"
                  isLoading={isRestarting}
                  onClick={() => void onRestartSidecar()}
                />
              </Stack>
            </Stack>
          </Card>
        )}
      </Stack>
    </Stack>
  )
}
