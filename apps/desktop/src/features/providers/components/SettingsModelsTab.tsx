import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import type { ProviderLoadStatus } from "../../../contracts/index.ts"
import type { Catalogs, LoadCatalog } from "../providerHelpers.ts"
import type { ConnectionControls } from "../useProviders.ts"
import { ProviderList } from "./ProviderList.tsx"

interface SettingsModelsTabProps {
  controls?: ConnectionControls | undefined
  providerLoadStatus?: ProviderLoadStatus | undefined
  providerLoadError?: string | undefined
  onRetryProviders?: (() => void) | undefined
  catalogs: Catalogs
  loadCatalog: LoadCatalog
  onUseModelInChat: (providerId: string, modelId: string) => void
  isPreview: boolean
  isRuntimeReady: boolean
}

export const SettingsModelsTab = ({
  controls,
  providerLoadStatus = "idle",
  providerLoadError,
  onRetryProviders,
  catalogs,
  loadCatalog,
  onUseModelInChat,
  isPreview,
  isRuntimeReady,
}: SettingsModelsTabProps) => {
  const renderTabBody = () => {
    if (isPreview) {
      return (
        <Stack gap={2}>
          <Text>Browser preview</Text>
          <Text color="secondary">Open the desktop app to manage connections securely.</Text>
        </Stack>
      )
    }
    if (providerLoadStatus === "error") {
      return (
        <Stack role="alert" gap={3}>
          <Text weight="medium">Could not load providers</Text>
          <Text color="secondary">{providerLoadError}</Text>
          {onRetryProviders && <Button label="Retry" onClick={onRetryProviders} />}
        </Stack>
      )
    }
    if (isRuntimeReady && controls) {
      return (
        <ProviderList
          controls={controls}
          catalogs={catalogs}
          loadCatalog={loadCatalog}
          onSelectModel={onUseModelInChat}
        />
      )
    }
    return (
      <Text role="status" color="secondary">
        Waiting for the desktop runtime…
      </Text>
    )
  }

  return (
    <Stack
      id="models-tab"
      role="tabpanel"
      aria-label="Models & Providers"
      className="@container/providers h-full min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain bg-panel @min-[650px]/providers:overflow-hidden oa-settings-models"
    >
      <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-5 p-5 oa-settings-models-inner">
        <header className="shrink-0 pr-10">
          <Stack gap={1}>
            <h1 className="oa-page-title">Models &amp; Providers</h1>
            <Text size="sm" color="secondary">
              Manage your AI providers, credentials and available models.
            </Text>
          </Stack>
        </header>

        {renderTabBody()}
      </div>
    </Stack>
  )
}
