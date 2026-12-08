import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { CheckboxInput } from "@astryxdesign/core/CheckboxInput"
import { Collapsible } from "@astryxdesign/core/Collapsible"
import { Divider } from "@astryxdesign/core/Divider"
import { Heading } from "@astryxdesign/core/Heading"
import { Selector } from "@astryxdesign/core/Selector"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useEffect, useState } from "react"
import type { RegisterPluginInput, SidecarClient } from "../transport/sidecar-client.ts"
import type { PluginSummary } from "../types/sidecar.ts"

interface PluginsPanelProps {
  readonly client: SidecarClient
  readonly isReady: boolean
  readonly onRegistryChange: (pluginId?: string) => Promise<void>
}

export function PluginsPanel({
  client,
  isReady,
  onRegistryChange,
}: PluginsPanelProps): React.JSX.Element {
  const [plugins, setPlugins] = useState<ReadonlyArray<PluginSummary>>()
  const [error, setError] = useState<string>()
  const [isBusy, setIsBusy] = useState(false)
  const [isFormOpen, setIsFormOpen] = useState(false)
  const [id, setId] = useState("")
  const [name, setName] = useState("")
  const [kind, setKind] = useState<RegisterPluginInput["kind"]>("openai-compatible")
  const [baseURL, setBaseURL] = useState("")
  const [supportsDiscovery, setSupportsDiscovery] = useState(true)

  const reload = async (isCurrent = () => true): Promise<void> => {
    try {
      const next = await client.listPlugins()
      if (isCurrent()) {
        setPlugins(next)
        setError(undefined)
      }
    } catch (failure: unknown) {
      if (isCurrent()) {
        setError(failure instanceof Error ? failure.message : "Could not load plugins")
      }
    }
  }

  useEffect(() => {
    if (!isReady) return
    let active = true
    void reload(() => active)
    return () => {
      active = false
    }
  }, [client, isReady])

  const mutate = async (pluginId: string, operation: () => Promise<unknown>): Promise<void> => {
    setIsBusy(true)
    setError(undefined)
    try {
      await operation()
      await Promise.all([reload(), onRegistryChange(pluginId)])
    } catch (failure: unknown) {
      setError(failure instanceof Error ? failure.message : "Plugin request failed")
    } finally {
      setIsBusy(false)
    }
  }

  return (
    <Stack
      id="plugins-tab"
      role="tabpanel"
      aria-label="Plugins"
      padding={6}
      gap={5}
      className="w-full max-w-settings-form"
    >
      <Heading level={1}>Provider plugins</Heading>

      {error && (
        <Banner
          status="error"
          title="Plugin registry"
          description={error}
          endContent={
            !plugins ? (
              <Button size="sm" variant="secondary" label="Retry" onClick={() => void reload()} />
            ) : undefined
          }
        />
      )}

      {!isReady ? (
        <Banner
          status="info"
          title="Browser Preview"
          description="Tauri native runtime is unavailable. Plugin registration is disabled."
        />
      ) : (
        <>
          {plugins?.length === 0 && (
            <Text size="sm" color="secondary">
              No plugins registered
            </Text>
          )}
          <Stack>
            {plugins?.map((plugin) => (
              <Stack
                key={plugin.id}
                direction="horizontal"
                align="center"
                justify="between"
                gap={3}
                className="border-t border-line py-3"
              >
                <Stack gap={1}>
                  <Text size="sm" weight="semibold">
                    {plugin.name}
                  </Text>
                  <Text type="code" size="xsm" color="secondary">
                    {plugin.id} · {plugin.kind}
                  </Text>
                </Stack>
                <Stack direction="horizontal" align="center" gap={2}>
                  <StatusDot
                    variant={plugin.initialized ? "success" : "neutral"}
                    label={plugin.initialized ? "Loaded" : "Registered"}
                  />
                  <Text size="sm" color="secondary">
                    {plugin.initialized ? "Loaded" : "Registered"}
                  </Text>
                  <Button
                    size="sm"
                    variant="secondary"
                    label={"Remove " + plugin.name}
                    isDisabled={isBusy}
                    onClick={() => void mutate(plugin.id, () => client.unloadPlugin(plugin.id))}
                  >
                    Remove
                  </Button>
                </Stack>
              </Stack>
            ))}
          </Stack>

          <Divider />

          <Collapsible trigger="Register a plugin" isOpen={isFormOpen} onOpenChange={setIsFormOpen}>
            <form
              onSubmit={(event) => {
                event.preventDefault()
                if (isBusy || !id.trim() || !name.trim() || !baseURL.trim()) return
                void mutate(id.trim(), async () => {
                  await client.registerPlugin({
                    id: id.trim(),
                    name: name.trim(),
                    kind,
                    baseURL: baseURL.trim(),
                    supportsDiscovery,
                  })
                  setId("")
                  setName("")
                  setBaseURL("")
                  setIsFormOpen(false)
                })
              }}
            >
              <Stack gap={3} paddingBlock={2}>
                <Stack direction="horizontal" gap={3}>
                  <TextInput
                    label="Plugin ID"
                    size="sm"
                    width="100%"
                    value={id}
                    onChange={setId}
                    isRequired
                  />
                  <TextInput
                    label="Plugin name"
                    size="sm"
                    width="100%"
                    value={name}
                    onChange={setName}
                    isRequired
                  />
                </Stack>
                <Selector
                  label="API compatibility"
                  size="sm"
                  value={kind}
                  onChange={(value) => {
                    if (value === "openai-compatible" || value === "anthropic-compatible") {
                      setKind(value)
                    }
                  }}
                  options={[
                    { value: "openai-compatible", label: "OpenAI-compatible" },
                    { value: "anthropic-compatible", label: "Anthropic-compatible" },
                  ]}
                />
                <TextInput
                  type="url"
                  label="Plugin base URL"
                  size="sm"
                  width="100%"
                  placeholder="https://gateway.example/v1"
                  value={baseURL}
                  onChange={setBaseURL}
                  isRequired
                />
                <CheckboxInput
                  label="Discover models from this endpoint"
                  value={supportsDiscovery}
                  onChange={setSupportsDiscovery}
                />
                <Stack align="start">
                  <Button
                    type="submit"
                    label="Register plugin"
                    size="sm"
                    variant="primary"
                    isLoading={isBusy}
                  />
                </Stack>
              </Stack>
            </form>
          </Collapsible>
        </>
      )}
    </Stack>
  )
}
