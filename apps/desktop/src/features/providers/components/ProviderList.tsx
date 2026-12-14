import { Button } from "@astryxdesign/core/Button"
import { Icon } from "@astryxdesign/core/Icon"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useState } from "react"
import { PlusIcon, ProviderLogo } from "../../../components/index.ts"
import {
  supportsKey,
  type CatalogProvider,
  type Catalogs,
  type LoadCatalog,
} from "../providerHelpers.ts"
import { useProviderCatalog, type ConnectionControls } from "../useProviders.ts"
import { ProviderConnectionForm } from "./ProviderConnectionForm.tsx"
import { ProviderDetails } from "./ProviderDetails.tsx"
import { ProviderRow } from "./ProviderRow.tsx"

interface ProviderListProps {
  controls: ConnectionControls
  catalogs: Catalogs
  loadCatalog: LoadCatalog
  onSelectModel: (connectionId: string, modelId: string) => void
}

interface ActiveFormState {
  provider: CatalogProvider
  rotation?: string
}

const NEW_CUSTOM_PROVIDER: CatalogProvider = {
  id: "",
  displayName: "",
  kind: "custom",
  configured: false,
}

const SectionLabel = ({ label, count }: { label: string; count: number }) => (
  <div className="oa-list-section-label">
    <span>{label}</span>
    <span className="oa-count">{count}</span>
  </div>
)

export const ProviderList = ({
  controls,
  catalogs,
  loadCatalog,
  onSelectModel,
}: ProviderListProps) => {
  const catalog = useProviderCatalog(controls.client, true)
  const [searchQuery, setSearchQuery] = useState("")
  const [activeForm, setActiveForm] = useState<ActiveFormState>()
  const [selectedConnectionId, setSelectedConnectionId] = useState<string>()
  const [showAdditionalProviders, setShowAdditionalProviders] = useState(false)

  const normalizedSearch = searchQuery.trim().toLowerCase()
  const matchesQuery = (text: string) => text.toLowerCase().includes(normalizedSearch)

  const connectedConnections = controls.connections.filter((connection) =>
    matchesQuery(`${connection.displayName} ${connection.providerId}`),
  )

  const connectedProviderIds = new Set(
    controls.connections.map((connection) => connection.providerId),
  )

  const availableProviders = catalog.providers?.filter(
    (provider) =>
      matchesQuery(`${provider.displayName} ${provider.id}`) &&
      !connectedProviderIds.has(provider.id),
  )

  const supportedProviders = availableProviders?.filter(supportsKey) ?? []
  const additionalProviders = availableProviders?.filter((provider) => !supportsKey(provider)) ?? []

  const selectedConnection = activeForm
    ? undefined
    : controls.connections.find((connection) => connection.id === selectedConnectionId) ??
      controls.connections[0]

  const isAdditionalOpen = Boolean(normalizedSearch) || showAdditionalProviders

  const handleOpenProviderForm = (provider: CatalogProvider) => {
    setSelectedConnectionId(undefined)
    setActiveForm({ provider })
  }

  const handleSelectConnection = (connectionId: string) => {
    setActiveForm(undefined)
    setSelectedConnectionId(connectionId)
  }

  const handleStartRotation = () => {
    if (!selectedConnection) return
    setActiveForm({
      provider: {
        id: selectedConnection.providerId,
        displayName: selectedConnection.displayName,
        kind: selectedConnection.kind,
        configured: true,
      },
      rotation: selectedConnection.id,
    })
  }

  const renderAvailableProviders = () => {
    if (catalog.failed) {
      return (
        <Button
          label="Retry provider catalog"
          variant="ghost"
          size="sm"
          onClick={catalog.retry}
        />
      )
    }
    if (!availableProviders) {
      return (
        <Text role="status" color="secondary" size="sm">
          Loading providers…
        </Text>
      )
    }
    if (availableProviders.length === 0) {
      return (
        <Text color="secondary" size="sm">
          No matching providers
        </Text>
      )
    }
    return supportedProviders.map((provider) => (
      <ProviderRow
        key={provider.id}
        providerId={provider.id}
        name={provider.displayName}
        selected={activeForm?.provider.id === provider.id && !activeForm.rotation}
        disabled={controls.busy}
        onClick={() => handleOpenProviderForm(provider)}
      />
    ))
  }

  const renderDetailContent = () => {
    if (activeForm) {
      return (
        <ProviderConnectionForm
          key={
            activeForm.rotation
              ? `rotation-${activeForm.rotation}`
              : `provider-${activeForm.provider.id}`
          }
          provider={activeForm.provider}
          rotation={activeForm.rotation}
          controls={controls}
          onClose={() => setActiveForm(undefined)}
        />
      )
    }
    if (selectedConnection) {
      return (
        <ProviderDetails
          key={selectedConnection.id}
          connection={selectedConnection}
          catalog={catalogs[selectedConnection.id]}
          controls={controls}
          loadCatalog={loadCatalog}
          onSelectModel={onSelectModel}
          onRotate={handleStartRotation}
        />
      )
    }
    return (
      <Stack gap={4} align="center" justify="center" className="oa-provider-empty text-center">
        <div className="oa-logo-cluster" aria-hidden="true">
          <ProviderLogo providerId="anthropic" name="Anthropic" size="lg" />
          <ProviderLogo providerId="openai" name="OpenAI" size="lg" />
          <ProviderLogo providerId="gemini" name="Gemini" size="lg" />
        </div>
        <h2 className="oa-section-title">Select a provider</h2>
        <Text color="secondary" size="sm">
          Connect an AI provider using your own API key, then choose from its discovered models.
        </Text>
        <div className="oa-steps">
          <span>01 · Select</span>
          <span>02 · Connect</span>
          <span>03 · Choose model</span>
        </div>
      </Stack>
    )
  }

  return (
    <div className="oa-provider-layout grid min-h-0 min-w-0 flex-1 grid-cols-1 gap-4 @min-[650px]/providers:grid-cols-[220px_minmax(0,1fr)]">
      <aside aria-label="Providers" className="oa-provider-rail">
        <div className="oa-provider-rail-top">
          <TextInput
            label="Search providers"
            isLabelHidden
            placeholder="Search providers…"
            type="search"
            startIcon="search"
            size="sm"
            value={searchQuery}
            onChange={setSearchQuery}
          />
          <Button
            label="Add Custom Provider"
            variant="secondary"
            size="sm"
            width="100%"
            icon={<Icon icon={PlusIcon} size="sm" />}
            isDisabled={controls.busy}
            className="justify-start"
            onClick={() => handleOpenProviderForm(NEW_CUSTOM_PROVIDER)}
          />
        </div>

        <div className="oa-provider-list-scroll min-h-0 max-h-72 flex-1 overflow-y-auto overscroll-contain @min-[650px]/providers:max-h-none">
          <section className="flex flex-col gap-1">
            <SectionLabel label="Connected providers" count={connectedConnections.length} />

            {connectedConnections.length === 0 && (
              <div className="px-2 py-2">
                <Text size="sm" color="secondary">
                  {normalizedSearch ? "No matching connections" : "No connections yet."}
                </Text>
              </div>
            )}

            {connectedConnections.map((connection) => {
              const modelCount =
                catalogs[connection.id]?.catalog?.models.length ?? connection.modelIds.length
              const description =
                connection.status === "connected" ? `${modelCount} models` : connection.status

              const renderAvailableProviders = () => {
    if (catalog.failed) {
      return (
        <Button
          label="Retry provider catalog"
          variant="ghost"
          size="sm"
          onClick={catalog.retry}
        />
      )
    }
    if (!availableProviders) {
      return (
        <Text role="status" color="secondary" size="sm">
          Loading providers…
        </Text>
      )
    }
    if (availableProviders.length === 0) {
      return (
        <Text color="secondary" size="sm">
          No matching providers
        </Text>
      )
    }
    return supportedProviders.map((provider) => (
      <ProviderRow
        key={provider.id}
        providerId={provider.id}
        name={provider.displayName}
        selected={activeForm?.provider.id === provider.id && !activeForm.rotation}
        disabled={controls.busy}
        onClick={() => handleOpenProviderForm(provider)}
      />
    ))
  }

  const renderDetailContent = () => {
    if (activeForm) {
      return (
        <ProviderConnectionForm
          key={
            activeForm.rotation
              ? `rotation-${activeForm.rotation}`
              : `provider-${activeForm.provider.id}`
          }
          provider={activeForm.provider}
          rotation={activeForm.rotation}
          controls={controls}
          onClose={() => setActiveForm(undefined)}
        />
      )
    }
    if (selectedConnection) {
      return (
        <ProviderDetails
          key={selectedConnection.id}
          connection={selectedConnection}
          catalog={catalogs[selectedConnection.id]}
          controls={controls}
          loadCatalog={loadCatalog}
          onSelectModel={onSelectModel}
          onRotate={handleStartRotation}
        />
      )
    }
    return (
      <Stack gap={4} align="center" justify="center" className="oa-provider-empty text-center">
        <div className="oa-logo-cluster" aria-hidden="true">
          <ProviderLogo providerId="anthropic" name="Anthropic" size="lg" />
          <ProviderLogo providerId="openai" name="OpenAI" size="lg" />
          <ProviderLogo providerId="gemini" name="Gemini" size="lg" />
        </div>
        <h2 className="oa-section-title">Select a provider</h2>
        <Text color="secondary" size="sm">
          Connect an AI provider using your own API key, then choose from its discovered models.
        </Text>
        <div className="oa-steps">
          <span>01 · Select</span>
          <span>02 · Connect</span>
          <span>03 · Choose model</span>
        </div>
      </Stack>
    )
  }

  return (
                <ProviderRow
                  key={connection.id}
                  providerId={connection.providerId}
                  name={connection.displayName}
                  description={description}
                  connected={connection.status === "connected"}
                  selected={
                    selectedConnection?.id === connection.id ||
                    activeForm?.rotation === connection.id
                  }
                  disabled={controls.busy}
                  onClick={() => handleSelectConnection(connection.id)}
                />
              )
            })}
          </section>

          <section className="oa-provider-group flex flex-col gap-1">
            <SectionLabel label="Available providers" count={supportedProviders.length} />

            {renderAvailableProviders()}
          </section>

          {additionalProviders.length > 0 && (
            <section className="oa-provider-group flex flex-col gap-1">
              <Button
                label={`Additional setup required (${additionalProviders.length})`}
                variant="ghost"
                size="sm"
                aria-expanded={isAdditionalOpen}
                endContent={
                  <Icon icon={isAdditionalOpen ? "chevronDown" : "chevronRight"} size="sm" />
                }
                isDisabled={Boolean(normalizedSearch)}
                onClick={() => setShowAdditionalProviders((prev) => !prev)}
              />

              {isAdditionalOpen && (
                <>
                  <Text size="xsm" color="secondary">
                    These providers need authentication or setup not available in this build.
                  </Text>
                  {additionalProviders.map((provider) => (
                    <ProviderRow
                      key={provider.id}
                      providerId={provider.id}
                      name={provider.displayName}
                      disabled
                    />
                  ))}
                </>
              )}
            </section>
          )}
        </div>
      </aside>

      <section
        aria-label="Provider details"
        className="oa-provider-details min-h-0 min-w-0 overflow-y-auto overscroll-contain"
      >
        {controls.error && (
          <div role="alert" className="oa-inline-notice mb-4">
            {controls.error}
          </div>
        )}

        {renderDetailContent()}
      </section>
    </div>
  )
}
