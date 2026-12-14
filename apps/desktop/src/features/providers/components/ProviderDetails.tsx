import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useState } from "react"
import { ProviderLogo } from "../../../components/index.ts"
import type { Catalogs, LoadCatalog, ProviderConnection } from "../providerHelpers.ts"
import type { ConnectionControls } from "../useProviders.ts"

interface ProviderDetailsProps {
  connection: ProviderConnection
  catalog: Catalogs[string]
  controls: ConnectionControls
  loadCatalog: LoadCatalog
  onSelectModel: (connectionId: string, modelId: string) => void
  onRotate: () => void
}

export const ProviderDetails = ({
  connection,
  catalog,
  controls,
  loadCatalog,
  onSelectModel,
  onRotate,
}: ProviderDetailsProps) => {
  const [isModelsExpanded, setIsModelsExpanded] = useState(false)
  const [modelQuery, setModelQuery] = useState("")
  const [isConfirmingDisconnect, setIsConfirmingDisconnect] = useState(false)

  const models = catalog?.catalog?.models ?? []
  const isConnected = connection.status === "connected"
  const isStale = Boolean(catalog?.error || catalog?.catalog?.stale || connection.stale)
  const isLoadingModels = Boolean(catalog?.isLoading)

  const normalizedQuery = modelQuery.trim().toLowerCase()
  const visibleModels = models.filter((model) => model.id.toLowerCase().includes(normalizedQuery))

  const handleRefreshModels = () => {
    void loadCatalog(connection.id, true)
  }

  const handleConnectionAction = (action: "disconnect" | "recover") => {
    setIsConfirmingDisconnect(false)
    void controls.mutate(() => controls.client.changeConnection(connection.id, action))
  }

  let catalogStatusLabel = "Discovered for this connection"
  if (isLoadingModels) {
    catalogStatusLabel = "Refreshing catalog…"
  } else if (isStale) {
    catalogStatusLabel = "Catalog needs a refresh"
  }

  let emptyModelsMessage = "No models returned."
  if (isLoadingModels) {
    emptyModelsMessage = "Loading models…"
  } else if (models.length > 0) {
    emptyModelsMessage = "No matching models"
  }

  return (
    <Stack gap={5}>
      <header className="oa-detail-header">
        <ProviderLogo
          providerId={connection.providerId}
          name={connection.displayName}
          size="lg"
        />
        <div className="min-w-0 flex-1">
          <h2 className="oa-section-title break-words">{connection.displayName}</h2>
          <div className="flex flex-wrap items-center gap-2">
            <Text size="xsm" color="secondary">
              {connection.providerId}
            </Text>
            <StatusDot
              variant={isConnected ? "success" : "warning"}
              label={connection.status}
            />
            <Text size="xsm" color="secondary">
              {isConnected ? "Connected" : connection.status}
            </Text>
          </div>
        </div>
      </header>

      {isConnected && (
        <>
          <div className="oa-model-summary">
            <Stack gap={1}>
              <Text size="sm" color="secondary">
                Available models
              </Text>
              <span className="oa-stat-number">{models.length}</span>
              <Text size="xsm" color="secondary">
                {catalogStatusLabel}
              </Text>
            </Stack>
            <Button
              label="Refresh models"
              size="sm"
              variant="secondary"
              isLoading={isLoadingModels}
              isDisabled={controls.busy}
              onClick={handleRefreshModels}
            />
          </div>

          {isStale && (
            <div role="alert" className="oa-inline-notice">
              Model list is stale. Refresh before selecting a model.
            </div>
          )}

          <Stack gap={3}>
            <div className="flex items-center justify-between gap-2">
              <Text type="label" weight="medium">
                Model catalog
              </Text>
              <Button
                label={isModelsExpanded ? "Hide models" : "Show models"}
                variant="ghost"
                size="sm"
                aria-expanded={isModelsExpanded}
                onClick={() => setIsModelsExpanded((prev) => !prev)}
              />
            </div>

            {isModelsExpanded && (
              <Stack gap={2}>
                <TextInput
                  label="Search provider models"
                  isLabelHidden
                  placeholder="Search models…"
                  type="search"
                  size="sm"
                  value={modelQuery}
                  onChange={setModelQuery}
                />

                <div className="oa-model-list">
                  {visibleModels.length === 0 && (
                    <div className="p-3">
                      <Text size="sm" color="secondary">
                        {emptyModelsMessage}
                      </Text>
                    </div>
                  )}

                  {visibleModels.map((model) => (
                    <Button
                      key={model.id}
                      label={model.id}
                      variant="ghost"
                      size="sm"
                      isDisabled={isStale || isLoadingModels || controls.busy}
                      className="oa-model-row w-full min-w-0"
                      onClick={() => onSelectModel(connection.id, model.id)}
                    >
                      <span className="block w-full break-all text-left text-sm">{model.id}</span>
                    </Button>
                  ))}
                </div>
              </Stack>
            )}
          </Stack>

          <Stack gap={3} className="border-t border-line pt-4">
            <Text type="label" weight="medium">
              Connection management
            </Text>
            <Text size="sm" color="secondary">
              Replace credentials or remove access to this connection.
            </Text>

            <Stack direction="horizontal" gap={2} className="flex-wrap">
              {!connection.cleanupPending && (
                <Button
                  label="Rotate key"
                  variant="secondary"
                  size="sm"
                  isDisabled={controls.busy}
                  onClick={onRotate}
                />
              )}
              <Button
                label="Disconnect"
                variant="ghost"
                size="sm"
                isDisabled={controls.busy}
                onClick={() => setIsConfirmingDisconnect(true)}
              />
            </Stack>

            {isConfirmingDisconnect && (
              <Stack gap={3} className="oa-inline-notice">
                <Text weight="medium">Disconnect provider?</Text>
                <Text size="sm">Revoke this connection’s keys and remove its models?</Text>
                <Stack direction="horizontal" gap={2} className="flex-wrap">
                  <Button
                    label="Confirm disconnect"
                    isDisabled={controls.busy}
                    onClick={() => handleConnectionAction("disconnect")}
                  />
                  <Button
                    label="Cancel"
                    variant="ghost"
                    onClick={() => setIsConfirmingDisconnect(false)}
                  />
                </Stack>
              </Stack>
            )}
          </Stack>
        </>
      )}

      {(!isConnected || connection.cleanupPending) && (
        <Stack gap={2}>
          <Text size="sm" color="secondary">
            This connection needs attention before its credentials can be used safely.
          </Text>
          <Button
            label="Retry credential cleanup"
            isLoading={controls.busy}
            onClick={() => handleConnectionAction("recover")}
          />
        </Stack>
      )}
    </Stack>
  )
}
