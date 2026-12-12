import { AlertDialog } from "@astryxdesign/core/AlertDialog"
import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { CheckboxInput } from "@astryxdesign/core/CheckboxInput"
import { Collapsible } from "@astryxdesign/core/Collapsible"
import { Divider } from "@astryxdesign/core/Divider"
import { Heading } from "@astryxdesign/core/Heading"
import { Selector } from "@astryxdesign/core/Selector"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Table, type TableColumn } from "@astryxdesign/core/Table"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useEffect, useState } from "react"
import type { RegisterPluginInput, SidecarClient } from "../../transport/index.ts"
import type { PluginSummary } from "../../contracts/index.ts"

const PLUGIN_ID_PATTERN = /^[a-z0-9][a-z0-9-]*$/
const MAX_PLUGIN_ID_LENGTH = 48
const MAX_PLUGIN_NAME_LENGTH = 80

const AUTH_MODE_LABELS: Readonly<Record<string, string>> = {
  apiKey: "API key",
  oauthPkce: "OAuth PKCE",
  deviceCode: "Device code",
  none: "None",
}

function isValidHttpUrl(raw: string): boolean {
  try {
    const parsed = new URL(raw)
    return parsed.protocol === "http:" || parsed.protocol === "https:"
  } catch {
    return false
  }
}

type PluginRow = {
  readonly id: string
  readonly plugin: PluginSummary
}

interface PluginsPanelProps {
  readonly client: SidecarClient
  readonly isPreview: boolean
  readonly isReady: boolean
  readonly onRegistryChange: (removedPluginId?: string) => Promise<void>
}

export function PluginsPanel({
  client,
  isPreview,
  isReady,
  onRegistryChange,
}: PluginsPanelProps): React.JSX.Element {
  const [plugins, setPlugins] = useState<ReadonlyArray<PluginSummary>>([])
  const [hasLoaded, setHasLoaded] = useState(false)
  const [error, setError] = useState<string>()
  const [isBusy, setIsBusy] = useState(false)
  const [isFormOpen, setIsFormOpen] = useState(false)
  const [id, setId] = useState("")
  const [name, setName] = useState("")
  const [kind, setKind] = useState<RegisterPluginInput["kind"]>("openai-compatible")
  const [baseURL, setBaseURL] = useState("")
  const [supportsDiscovery, setSupportsDiscovery] = useState(true)
  const [confirmRemovePlugin, setConfirmRemovePlugin] = useState<PluginSummary>()

  const reload = async (isCurrent = () => true): Promise<void> => {
    try {
      const next = await client.listPlugins()
      if (isCurrent()) {
        setPlugins(next)
        setHasLoaded(true)
        setError(undefined)
      }
    } catch (failure: unknown) {
      if (isCurrent()) {
        setHasLoaded(true)
        setError(failure instanceof Error ? failure.message : "Could not load plugins")
      }
    }
  }

  useEffect(() => {
    if (isPreview || !isReady) return
    let active = true
    void reload(() => active)
    return () => {
      active = false
    }
  }, [client, isPreview, isReady])

  const mutate = async (
    removedPluginId: string | undefined,
    operation: () => Promise<unknown>,
  ): Promise<void> => {
    setIsBusy(true)
    setError(undefined)
    try {
      await operation()
      await Promise.all([reload(), onRegistryChange(removedPluginId)])
    } catch (failure: unknown) {
      setError(failure instanceof Error ? failure.message : "Plugin request failed")
    } finally {
      setIsBusy(false)
    }
  }

  const handleSubmit = (event: React.FormEvent<HTMLFormElement>): void => {
    event.preventDefault()
    if (isBusy || !isReady || isPreview) return

    const trimmedId = id.trim()
    const trimmedName = name.trim()
    const trimmedUrl = baseURL.trim()

    if (!trimmedId || !trimmedName || !trimmedUrl) {
      setError("Plugin ID, name, and base URL are required.")
      return
    }
    if (trimmedId.length > MAX_PLUGIN_ID_LENGTH || !PLUGIN_ID_PATTERN.test(trimmedId)) {
      setError(
        `Plugin ID must match ^[a-z0-9][a-z0-9-]*$ and be at most ${MAX_PLUGIN_ID_LENGTH} characters.`,
      )
      return
    }
    if (plugins.some((existing) => existing.id === trimmedId)) {
      setError(`Plugin "${trimmedId}" is already registered.`)
      return
    }
    if (trimmedName.length > MAX_PLUGIN_NAME_LENGTH) {
      setError(`Plugin name must be ${MAX_PLUGIN_NAME_LENGTH} characters or fewer.`)
      return
    }
    if (!isValidHttpUrl(trimmedUrl)) {
      setError("Plugin base URL must be an absolute http:// or https:// URL.")
      return
    }

    void mutate(undefined, async () => {
      await client.registerPlugin({
        id: trimmedId,
        name: trimmedName,
        kind,
        baseURL: trimmedUrl,
        supportsDiscovery,
      })
      setId("")
      setName("")
      setBaseURL("")
      setIsFormOpen(false)
    })
  }

  const pluginRows: Array<PluginRow> = plugins.map((plugin) => ({
    id: plugin.id,
    plugin,
  }))

  const columns: ReadonlyArray<TableColumn<PluginRow>> = [
    {
      key: "name",
      header: "Name",
      renderCell: (row) => (
        <Text size="sm" weight="medium">
          {row.plugin.name}
        </Text>
      ),
    },
    {
      key: "id",
      header: "Identifier",
      renderCell: (row) => (
        <Text type="code" size="xsm">
          {row.plugin.id}
        </Text>
      ),
    },
    {
      key: "kind",
      header: "Kind",
      renderCell: (row) => (
        <Text type="code" size="xsm" color="secondary">
          {row.plugin.kind}
        </Text>
      ),
    },
    {
      key: "auth",
      header: "Auth",
      renderCell: (row) => (
        <Text size="sm" color="secondary">
          {row.plugin.supportedAuthModes.length > 0
            ? row.plugin.supportedAuthModes.map((m) => AUTH_MODE_LABELS[m] ?? m).join(", ")
            : "None"}
        </Text>
      ),
    },
    {
      key: "discovery",
      header: "Discovery",
      renderCell: (row) => (
        <Text size="sm" color="secondary">
          {row.plugin.supportsDiscovery ? "Yes" : "No"}
        </Text>
      ),
    },
    {
      key: "state",
      header: "State",
      renderCell: (row) => (
        <Stack direction="horizontal" align="center" gap={2}>
          <StatusDot
            variant={row.plugin.initialized ? "success" : "neutral"}
            label={row.plugin.initialized ? "Loaded" : "Registered"}
          />
          <Text size="sm" color="secondary">
            {row.plugin.initialized ? "Loaded" : "Registered"}
          </Text>
        </Stack>
      ),
    },
    {
      key: "actions",
      header: "Actions",
      align: "end",
      renderCell: (row) => (
        <Button
          size="sm"
          variant="destructive"
          label={"Remove " + row.plugin.name}
          isDisabled={isBusy || !isReady || isPreview}
          onClick={() => setConfirmRemovePlugin(row.plugin)}
        >
          Remove
        </Button>
      ),
    },
  ]

  const registrationForm = (
    <form noValidate onSubmit={handleSubmit}>
      <Stack gap={4} paddingBlock={2} className="w-full max-w-settings-form">
        <TextInput
          label="Plugin ID"
          description="Lowercase letters, digits, and hyphens. Used as the provider ID, for example my-gateway."
          placeholder="my-gateway"
          size="sm"
          width="100%"
          value={id}
          onChange={setId}
          isDisabled={isBusy || !isReady || isPreview}
          controlClassName="font-mono"
          isRequired
        />
        <TextInput
          label="Plugin name"
          description="Shown in the provider dropdown and the chat model picker."
          placeholder="My Gateway"
          size="sm"
          width="100%"
          value={name}
          onChange={setName}
          isDisabled={isBusy || !isReady || isPreview}
          isRequired
        />
        <Selector
          label="API compatibility"
          description="The request and response format this endpoint speaks."
          size="sm"
          width="100%"
          value={kind}
          isDisabled={isBusy || !isReady || isPreview}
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
          description="Base URL of the endpoint, including the API version path."
          size="sm"
          width="100%"
          placeholder="https://gateway.example/v1"
          value={baseURL}
          onChange={setBaseURL}
          isDisabled={isBusy || !isReady || isPreview}
          controlClassName="font-mono"
          isRequired
        />
        <CheckboxInput
          label="Discover models from this endpoint"
          value={supportsDiscovery}
          isDisabled={isBusy || !isReady || isPreview}
          onChange={setSupportsDiscovery}
        />
        <Stack align="start">
          <Button
            type="submit"
            label="Register plugin"
            size="sm"
            variant="primary"
            isLoading={isBusy}
            isDisabled={!isReady || isPreview}
          />
        </Stack>
      </Stack>
    </form>
  )

  return (
    <Stack
      id="plugins-tab"
      role="tabpanel"
      aria-label="Plugins"
      padding={6}
      gap={5}
      className="w-full"
    >
      <Stack gap={1}>
        <Heading level={1}>Provider plugins</Heading>
        <Text size="sm" color="secondary">
          Register a compatible HTTP endpoint as an additional provider, or remove a plugin you no
          longer use. Registered plugins appear in the provider dropdown under Models.
        </Text>
      </Stack>

      {error && (
        <Banner
          status="error"
          elevation="none"
          title="Plugin registry"
          description={error}
          endContent={
            !hasLoaded && !isPreview && isReady ? (
              <Button size="sm" variant="secondary" label="Retry" onClick={() => void reload()} />
            ) : undefined
          }
        />
      )}

      {isPreview ? (
        <Banner
          status="info"
          elevation="none"
          title="Browser preview"
          description="Tauri native runtime is unavailable. Plugin registration and removal are disabled."
        />
      ) : (
        <>
          {plugins.length === 0 ? (
            <Stack gap={4}>
              <Text size="sm" color="secondary">
                No plugins registered. Register a compatible HTTP provider endpoint below.
              </Text>
              <Divider />
              <Heading level={2}>Register a plugin</Heading>
              {registrationForm}
            </Stack>
          ) : (
            <Stack gap={4}>
              <Heading level={2}>Registered plugins</Heading>
              <Table
                data={pluginRows}
                columns={[...columns]}
                idKey="id"
                density="compact"
                dividers="rows"
                textOverflow="wrap"
              />
              <Divider />
              <Collapsible trigger="Register a plugin" isOpen={isFormOpen} onOpenChange={setIsFormOpen}>
                {registrationForm}
              </Collapsible>
            </Stack>
          )}
        </>
      )}

      <AlertDialog
        isOpen={Boolean(confirmRemovePlugin)}
        onOpenChange={(open) => {
          if (!open) setConfirmRemovePlugin(undefined)
        }}
        actionVariant="destructive"
        title={"Remove " + (confirmRemovePlugin?.name ?? "plugin") + "?"}
        description="This unloads the plugin and removes it from available chat providers."
        actionLabel="Remove plugin"
        onAction={() => {
          if (!confirmRemovePlugin) return
          const target = confirmRemovePlugin
          void mutate(target.id, async () => {
            await client.unloadPlugin(target.id)
            setConfirmRemovePlugin(undefined)
          })
        }}
        isActionLoading={isBusy}
      />
    </Stack>
  )
}
