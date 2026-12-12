import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"

import { useState } from "react"

import type { CatalogProvider } from "../contracts.ts"
import type { ConnectionControls } from "../useProviderConnections.ts"

import { useProviderCatalog } from "../useProviderCatalog.ts"
import { supportsKey } from "../schemas.ts"

import type { Catalogs, LoadCatalog } from "../catalogs.ts"

import { ProviderConnectionForm } from "./ProviderConnectionForm.tsx"
import { ProviderRow } from "./ProviderRow.tsx"

interface ProviderListProps {
  readonly controls: ConnectionControls
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly select: (id: string, model: string) => void
}

interface ActiveForm {
  readonly provider: CatalogProvider
  readonly rotation?: string
}

export function ProviderList({
  controls,
  catalogs,
  loadCatalog,
  select,
}: ProviderListProps): React.JSX.Element {
  const catalog = useProviderCatalog(
    controls.client,
    true,
  )

  const [query, setQuery] = useState("")
  const [form, setForm] = useState<ActiveForm>()
  const [selectedId, setSelectedId] = useState<string>()
  const [expanded, setExpanded] = useState<string>()
  const [confirm, setConfirm] = useState<string>()

  const normalizedQuery = query.trim().toLowerCase()

  const matches = (name: string): boolean =>
    name.toLowerCase().includes(normalizedQuery)

  const connectedProviders = controls.connections.filter(
    connection =>
      matches(
        `${connection.displayName} ${connection.providerId}`,
      ),
  )

  const availableProviders =
    catalog.providers?.filter(
      provider =>
        matches(`${provider.displayName} ${provider.id}`) &&
        !controls.connections.some(
          connection => connection.providerId === provider.id,
        ),
    )

  const supportedProviders =
    availableProviders?.filter(supportsKey) ?? []

  const additionalProviders =
    availableProviders?.filter(
      provider => !supportsKey(provider),
    ) ?? []

  const selectedConnection = form
    ? undefined
    : controls.connections.find(
      connection => connection.id === selectedId,
    ) ?? controls.connections[0]

  const selectedCatalog = selectedConnection
    ? catalogs[selectedConnection.id]
    : undefined

  const selectedModels =
    selectedCatalog?.catalog?.models ?? []

  const stale =
    !!selectedCatalog?.error ||
    !!selectedCatalog?.catalog?.stale

  const active =
    selectedConnection?.status === "connected"

  const openProvider = (
    provider: CatalogProvider,
  ): void => {
    setSelectedId(undefined)
    setExpanded(undefined)
    setConfirm(undefined)
    setForm({ provider })
  }

  const openConnection = (
    id: string,
  ): void => {
    setForm(undefined)
    setSelectedId(id)
    setExpanded(undefined)
    setConfirm(undefined)
  }

  const change = (
    id: string,
    action: "disconnect" | "recover",
  ): void => {
    setConfirm(undefined)

    void controls.mutate(() =>
      controls.client.changeConnection(id, action),
    )
  }

  return (
    <div
      className="
        grid min-h-0 min-w-0 flex-1
        grid-cols-1 gap-4
        @min-[650px]/providers:grid-cols-[220px_minmax(0,1fr)]
      "
    >
      {/* Provider navigation */}

      <aside
        aria-label="Providers"
        className="
          flex min-h-0 min-w-0 flex-col
          overflow-hidden rounded-panel
          border border-line bg-pane
        "
      >
        <div className="flex shrink-0 flex-col gap-3 p-3">
          <TextInput
            label="Search providers"
            placeholder="Search providers..."
            type="search"
            size="sm"
            value={query}
            onChange={setQuery}
          />

          <Button
            label="+ Add Custom Provider"
            variant="secondary"
            size="sm"
            isDisabled={controls.busy}
            onClick={() =>
              openProvider({
                id: "",
                displayName: "",
                kind: "custom",
                configured: false,
              })
            }
          />
        </div>

        <div
          className="
            min-h-0 max-h-72 flex-1
            overflow-y-auto overscroll-contain
            px-2 pb-3
            @min-[650px]/providers:max-h-none
          "
        >
          <section className="flex flex-col gap-1">
            <div className="flex items-center justify-between px-2 py-2">
              <Text
                type="label"
                size="xsm"
                color="secondary"
              >
                Connected providers
              </Text>

              <Text size="xsm" color="secondary">
                {connectedProviders.length}
              </Text>
            </div>

            {!connectedProviders.length && (
              <div className="px-2 py-2">
                <Text size="sm" color="secondary">
                  {normalizedQuery
                    ? "No matching connections"
                    : "No connections yet."}
                </Text>
              </div>
            )}

            {connectedProviders.map(connection => (
              <ProviderRow
                key={connection.id}
                name={connection.displayName}
                description={
                  connection.status === "connected"
                    ? `${catalogs[connection.id]
                      ?.catalog?.models.length ?? 0
                    } models`
                    : connection.status
                }
                connected={
                  connection.status === "connected"
                }
                selected={
                  selectedConnection?.id === connection.id
                }
                disabled={controls.busy}
                onClick={() =>
                  openConnection(connection.id)
                }
              />
            ))}
          </section>

          <div className="my-3 border-t border-line" />

          <section className="flex flex-col gap-1">
            <div className="flex items-center justify-between px-2 py-2">
              <Text
                type="label"
                size="xsm"
                color="secondary"
              >
                Available providers
              </Text>

              <Text size="xsm" color="secondary">
                {supportedProviders.length}
              </Text>
            </div>

            {catalog.failed ? (
              <Button
                label="Retry provider catalog"
                size="sm"
                variant="ghost"
                onClick={catalog.retry}
              />
            ) : !availableProviders ? (
              <Text role="status" color="secondary">
                Loading providers…
              </Text>
            ) : !availableProviders.length ? (
              <Text color="secondary" size="sm">
                No matching providers
              </Text>
            ) : (
              supportedProviders.map(provider => (
                <ProviderRow
                  key={provider.id}
                  name={provider.displayName}
                  selected={
                    form?.provider.id === provider.id &&
                    !form.rotation
                  }
                  disabled={controls.busy}
                  onClick={() =>
                    openProvider(provider)
                  }
                />
              ))
            )}
          </section>

          {additionalProviders.length > 0 && (
            <>
              <div className="my-3 border-t border-line" />

              <details
                open={normalizedQuery ? true : undefined}
                className="px-1"
              >
                <summary
                  className="
                    cursor-pointer rounded-control
                    px-2 py-2 text-xs
                    font-medium text-secondary
                    hover:bg-hover
                  "
                >
                  Additional setup required
                  {" "}
                  ({additionalProviders.length})
                </summary>

                <div className="mt-1 flex flex-col gap-1">
                  {additionalProviders.map(provider => (
                    <ProviderRow
                      key={provider.id}
                      name={provider.displayName}
                      disabled
                      onClick={() => { }}
                    />
                  ))}
                </div>
              </details>
            </>
          )}
        </div>
      </aside>

      {/* Provider configuration and models */}

      <section
        aria-label="Provider details"
        className="
          min-h-0 min-w-0
          overflow-y-auto overscroll-contain
          rounded-panel border border-line
          bg-card p-5
        "
      >
        {controls.error && (
          <div
            role="alert"
            className="
              mb-4 rounded-control
              border border-error-line
              p-3 text-sm text-error
            "
          >
            {controls.error}
          </div>
        )}

        {form ? (
          <ProviderConnectionForm
            key={
              form.rotation
                ? `rotation-${form.rotation}`
                : `provider-${form.provider.id}`
            }
            provider={form.provider}
            controls={controls}
            rotation={form.rotation}
            close={() => setForm(undefined)}
          />
        ) : selectedConnection ? (
          <Stack gap={4}>
            <Stack gap={1}>
              <Text as="h2" weight="medium">
                {selectedConnection.displayName}
              </Text>

              <Text color="secondary" size="sm">
                {selectedConnection.providerId}
                {" · "}
                {selectedConnection.status}
              </Text>
            </Stack>

            {active && (
              <>
                <div className="rounded-panel border border-line p-4">
                  <Stack gap={2}>
                    <Text
                      size="sm"
                      color="secondary"
                    >
                      Available models
                    </Text>

                    <span className="text-3xl font-semibold">
                      {selectedModels.length}
                    </span>

                    <Text
                      size="xsm"
                      color="secondary"
                    >
                      Models discovered for this connection
                    </Text>
                  </Stack>
                </div>

                {stale && (
                  <Text role="alert">
                    Model list is stale. Refresh before
                    selecting a model.
                  </Text>
                )}

                <Stack
                  direction="horizontal"
                  gap={2}
                  className="flex-wrap"
                >
                  <Button
                    label="Refresh models"
                    variant="secondary"
                    size="sm"
                    isLoading={!!selectedCatalog?.isLoading}
                    isDisabled={controls.busy}
                    onClick={() =>
                      void loadCatalog(
                        selectedConnection.id,
                        true,
                      )
                    }
                  />

                  <Button
                    label={
                      expanded === selectedConnection.id
                        ? "Hide models"
                        : "Show models"
                    }
                    variant="ghost"
                    size="sm"
                    aria-expanded={
                      expanded === selectedConnection.id
                    }
                    onClick={() =>
                      setExpanded(
                        expanded === selectedConnection.id
                          ? undefined
                          : selectedConnection.id,
                      )
                    }
                  />
                </Stack>

                {expanded === selectedConnection.id && (
                  <div className="max-h-64 overflow-y-auto rounded-control border border-line">
                    {!selectedModels.length && (
                      <div className="p-3">
                        <Text color="secondary" size="sm">
                          No models returned.
                        </Text>
                      </div>
                    )}

                    {selectedModels.map(model => (
                      <Button
                        key={model.id}
                        label={model.id}
                        variant="ghost"
                        size="sm"
                        isDisabled={
                          stale ||
                          !!selectedCatalog?.isLoading ||
                          controls.busy
                        }
                        className="w-full min-w-0 border-b border-line"
                        onClick={() =>
                          select(
                            selectedConnection.id,
                            model.id,
                          )
                        }
                      >
                        <span className="block w-full break-all text-left text-sm">
                          {model.id}
                        </span>
                      </Button>
                    ))}
                  </div>
                )}

                <div className="border-t border-line pt-4">
                  <Stack gap={3}>
                    <Text
                      type="label"
                      weight="medium"
                    >
                      Connection management
                    </Text>

                    <Stack
                      direction="horizontal"
                      gap={2}
                      className="flex-wrap"
                    >
                      {!selectedConnection.cleanupPending && (
                        <Button
                          label="Rotate key"
                          variant="secondary"
                          size="sm"
                          isDisabled={controls.busy}
                          onClick={() =>
                            setForm({
                              provider: {
                                ...selectedConnection,
                                id: selectedConnection.providerId,
                                configured: true,
                              },
                              rotation: selectedConnection.id,
                            })
                          }
                        />
                      )}

                      <Button
                        label="Disconnect"
                        variant="ghost"
                        size="sm"
                        isDisabled={controls.busy}
                        onClick={() =>
                          setConfirm(selectedConnection.id)
                        }
                      />
                    </Stack>
                  </Stack>
                </div>

                {confirm === selectedConnection.id && (
                  <div className="rounded-control border border-line p-3">
                    <Stack gap={3}>
                      <Text weight="medium">
                        Disconnect provider?
                      </Text>

                      <Text color="secondary" size="sm">
                        Revoke this connection’s keys and
                        remove its models?
                      </Text>

                      <Stack
                        direction="horizontal"
                        gap={2}
                      >
                        <Button
                          label="Confirm disconnect"
                          isDisabled={controls.busy}
                          onClick={() =>
                            change(
                              selectedConnection.id,
                              "disconnect",
                            )
                          }
                        />

                        <Button
                          label="Cancel"
                          variant="ghost"
                          onClick={() =>
                            setConfirm(undefined)
                          }
                        />
                      </Stack>
                    </Stack>
                  </div>
                )}
              </>
            )}

            {(!active ||
              selectedConnection.cleanupPending) && (
                <Button
                  label="Retry credential cleanup"
                  isLoading={controls.busy}
                  onClick={() =>
                    change(
                      selectedConnection.id,
                      "recover",
                    )
                  }
                />
              )}
          </Stack>
        ) : (
          <div
            className="
              flex min-h-64 flex-col
              items-center justify-center
              gap-3 px-6 py-12 text-center
            "
          >
            <div
              aria-hidden="true"
              className="
                flex size-12 items-center
                justify-center rounded-panel
                border border-line bg-tint
                text-xl
              "
            >
              AI
            </div>

            <Text as="h2" weight="medium">
              Select a provider
            </Text>

            <Text color="secondary" size="sm">
              Choose an available provider to configure
              your API key and discover models.
            </Text>

            <Button
              label="Add custom provider"
              variant="secondary"
              size="sm"
              isDisabled={controls.busy}
              onClick={() =>
                openProvider({
                  id: "",
                  displayName: "",
                  kind: "custom",
                  configured: false,
                })
              }
            />
          </div>
        )}
      </section>
    </div>
  )
}