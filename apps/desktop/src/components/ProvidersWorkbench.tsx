import { Badge } from "@astryxdesign/core/Badge"
import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Card } from "@astryxdesign/core/Card"
import { CheckboxInput } from "@astryxdesign/core/CheckboxInput"
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog"
import { Divider } from "@astryxdesign/core/Divider"
import { Heading } from "@astryxdesign/core/Heading"
import { Kbd } from "@astryxdesign/core/Kbd"
import { List, ListItem } from "@astryxdesign/core/List"
import { Selector } from "@astryxdesign/core/Selector"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Tab, TabList } from "@astryxdesign/core/TabList"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useEffect, useRef, useState } from "react"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type {
  AuthMode,
  DeviceFlowStartResult,
  PluginSummary,
  ProviderSummary,
} from "../types/sidecar.ts"

interface ProvidersWorkbenchProps {
  readonly client: SidecarClient
  readonly ipc: SidecarIpcBridge
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly plugins: ReadonlyArray<PluginSummary>
  readonly onProvidersUpdated: (providers: ReadonlyArray<ProviderSummary>) => void
  readonly onPluginsUpdated: (plugins: ReadonlyArray<PluginSummary>) => void
  readonly isOpen: boolean
  readonly onClose: () => void
  readonly initialProviderId?: string | undefined
}

const STATUS_DOT_VARIANTS: Record<
  ProviderSummary["status"],
  "neutral" | "warning" | "success" | "error"
> = {
  disconnected: "neutral",
  connecting: "warning",
  connected: "success",
  error: "error",
  expired: "warning",
}

const STATUS_BADGE_VARIANTS: Record<
  ProviderSummary["status"],
  "neutral" | "warning" | "success" | "error"
> = {
  disconnected: "neutral",
  connecting: "warning",
  connected: "success",
  error: "error",
  expired: "warning",
}

const STATUS_LABELS: Record<ProviderSummary["status"], string> = {
  disconnected: "Disconnected",
  connecting: "Connecting",
  connected: "Connected",
  error: "Error",
  expired: "Expired",
}

export function ProvidersWorkbench({
  client,
  ipc,
  providers,
  plugins,
  onProvidersUpdated,
  onPluginsUpdated,
  isOpen,
  onClose,
  initialProviderId,
}: ProvidersWorkbenchProps): React.JSX.Element {
  const [activeTab, setActiveTab] = useState<"providers" | "plugins">("providers")
  const [selectedProviderId, setSelectedProviderId] = useState<string | null>(initialProviderId ?? null)
  const [apiKeys, setApiKeys] = useState<Record<string, string>>({})
  const [baseUrls, setBaseUrls] = useState<Record<string, string>>({})
  const [catalogWarnings, setCatalogWarnings] = useState<Record<string, string>>({})
  const [catalogCounts, setCatalogCounts] = useState<Record<string, number>>({})
  const [catalogSources, setCatalogSources] = useState<Record<string, "remote" | "cache" | "static-fallback">>({})
  const [activeDeviceFlow, setActiveDeviceFlow] = useState<DeviceFlowStartResult | null>(null)
  const [uiError, setUiError] = useState<string | null>(null)
  const [isBusy, setIsBusy] = useState(false)
  const [showAdvanced, setShowAdvanced] = useState<Record<string, boolean>>({})
  const [oauthWaiting, setOauthWaiting] = useState<{ providerId: string; flowId: string } | null>(null)

  const [pluginId, setPluginId] = useState("")
  const [pluginName, setPluginName] = useState("")
  const [pluginKind, setPluginKind] = useState<"openai-compatible" | "anthropic-compatible">("openai-compatible")
  const [pluginBaseURL, setPluginBaseURL] = useState("")
  const [pluginAuthModes, setPluginAuthModes] = useState<AuthMode[]>(["apiKey"])
  const [pluginSupportsDiscovery, setPluginSupportsDiscovery] = useState(true)

  const pollTimersRef = useRef<Set<ReturnType<typeof setTimeout>>>(new Set())
  const unmountedRef = useRef(false)

  useEffect(() => {
    unmountedRef.current = false
    if (isOpen && initialProviderId) {
      setSelectedProviderId(initialProviderId)
    }
    const timers = pollTimersRef.current
    return () => {
      unmountedRef.current = true
      for (const timer of timers) {
        clearTimeout(timer)
      }
      timers.clear()
    }
  }, [isOpen, initialProviderId])

  useEffect(() => {
    if (selectedProviderId === null && providers.length > 0) {
      setSelectedProviderId(providers[0]?.providerId ?? null)
    }
  }, [providers, selectedProviderId])

  const schedulePoll = (fn: () => Promise<void>, delayMs: number): void => {
    if (unmountedRef.current) return
    const timer = setTimeout(() => {
      pollTimersRef.current.delete(timer)
      if (!unmountedRef.current) {
        void fn()
      }
    }, delayMs)
    pollTimersRef.current.add(timer)
  }

  const reloadAll = async (): Promise<void> => {
    try {
      const [nextProviders, nextPlugins] = await Promise.all([
        client.listProviders(),
        client.listPlugins(),
      ])
      if (!unmountedRef.current) {
        onProvidersUpdated(nextProviders)
        onPluginsUpdated(nextPlugins)
        setUiError(null)
      }
    } catch (error: unknown) {
      if (!unmountedRef.current) {
        setUiError(error instanceof Error ? error.message : "Failed to load data")
      }
    }
  }

  useEffect(() => {
    if (isOpen) {
      void reloadAll()
    }
  }, [isOpen])

  const handleApiKeyConnect = async (providerId: string): Promise<void> => {
    const key = apiKeys[providerId]?.trim() ?? ""
    if (!key) return
    setIsBusy(true)
    setUiError(null)
    const baseURL = baseUrls[providerId]?.trim()
    setApiKeys((prev) => ({ ...prev, [providerId]: "" }))

    try {
      await client.connectApiKey(providerId, {
        authMode: "apiKey",
        apiKey: key,
        ...(baseURL ? { baseURL } : {}),
      })
      await reloadAll()
    } catch (error: unknown) {
      setUiError(error instanceof Error ? error.message : "Failed connecting provider")
    } finally {
      setIsBusy(false)
    }
  }

  const handleOAuthStart = async (providerId: string): Promise<void> => {
    setIsBusy(true)
    setUiError(null)
    try {
      const started = await client.startOAuthPkce(providerId)
      if (ipc.openExternalUrl) {
        await ipc.openExternalUrl(started.authorizeUrl)
      }
      setOauthWaiting({ providerId, flowId: started.flowId })

      const pollOAuth = async (): Promise<void> => {
        try {
          const statusRes = await client.getOAuthStatus(providerId, started.flowId)
          if (unmountedRef.current) return
          if (statusRes.status === "authorized") {
            setOauthWaiting(null)
            await reloadAll()
            return
          }
          if (statusRes.status === "failed" || statusRes.status === "expired") {
            setOauthWaiting(null)
            setUiError(statusRes.error ?? "OAuth authorization failed")
            await reloadAll()
            return
          }
          if (statusRes.status === "pending") {
            schedulePoll(pollOAuth, 400)
          }
        } catch (error: unknown) {
          if (!unmountedRef.current) {
            setOauthWaiting(null)
            setUiError(error instanceof Error ? error.message : "OAuth polling failed")
          }
        }
      }
      await pollOAuth()
    } catch (error: unknown) {
      setUiError(error instanceof Error ? error.message : "Failed starting OAuth workflow")
    } finally {
      setIsBusy(false)
    }
  }

  const handleOAuthCancel = async (): Promise<void> => {
    if (!oauthWaiting) return
    setOauthWaiting(null)
    setUiError("OAuth authorization cancelled")
    await reloadAll()
  }

  const handleDeviceStart = async (providerId: string): Promise<void> => {
    setIsBusy(true)
    setUiError(null)
    try {
      const started = await client.startDeviceAuth(providerId)
      setActiveDeviceFlow(started)

      const pollDevice = async (): Promise<void> => {
        try {
          const statusRes = await client.getDeviceStatus(providerId, started.flowId)
          if (unmountedRef.current) return
          if (statusRes.status === "authorized") {
            setActiveDeviceFlow(null)
            await reloadAll()
            return
          }
          if (statusRes.status === "cancelled" || statusRes.status === "failed" || statusRes.status === "expired") {
            setActiveDeviceFlow(null)
            if (statusRes.error) setUiError(statusRes.error)
            await reloadAll()
            return
          }
          schedulePoll(pollDevice, Math.max(50, Math.round(statusRes.intervalSec * 1000)))
        } catch (error: unknown) {
          if (!unmountedRef.current) {
            setActiveDeviceFlow(null)
            setUiError(error instanceof Error ? error.message : "Device polling failed")
          }
        }
      }
      schedulePoll(pollDevice, Math.max(50, Math.round(started.intervalSec * 1000)))
    } catch (error: unknown) {
      setUiError(error instanceof Error ? error.message : "Failed starting Device Code flow")
    } finally {
      setIsBusy(false)
    }
  }

  const handleDeviceCancel = async (): Promise<void> => {
    if (!activeDeviceFlow) return
    const flow = activeDeviceFlow
    setActiveDeviceFlow(null)
    try {
      await client.cancelDeviceAuth(flow.providerId, flow.flowId)
      await reloadAll()
    } catch (error: unknown) {
      setUiError(error instanceof Error ? error.message : "Failed cancelling Device Code flow")
    }
  }

  const handleRefreshModels = async (providerId: string): Promise<void> => {
    setUiError(null)
    try {
      const catalog = await client.listProviderModels(providerId, true)
      setCatalogCounts((prev) => ({ ...prev, [providerId]: catalog.models.length }))
      setCatalogSources((prev) => ({ ...prev, [providerId]: catalog.source }))
      if (catalog.warning) {
        setCatalogWarnings((prev) => ({ ...prev, [providerId]: catalog.warning! }))
      } else {
        setCatalogWarnings((prev) => {
          const next = { ...prev }
          delete next[providerId]
          return next
        })
      }
    } catch (error: unknown) {
      setUiError(error instanceof Error ? error.message : "Failed refreshing models")
    }
  }

  const handleDisconnect = async (providerId: string): Promise<void> => {
    setUiError(null)
    try {
      await client.disconnectProvider(providerId)
      await reloadAll()
    } catch (error: unknown) {
      setUiError(error instanceof Error ? error.message : "Failed disconnecting provider")
    }
  }

  const handleRegisterPlugin = async (e: React.FormEvent<HTMLFormElement>): Promise<void> => {
    e.preventDefault()
    if (!pluginId.trim() || !pluginName.trim() || !pluginBaseURL.trim()) return
    setUiError(null)
    try {
      await client.registerPlugin({
        id: pluginId.trim(),
        name: pluginName.trim(),
        kind: pluginKind,
        baseURL: pluginBaseURL.trim(),
        supportedAuthModes: pluginAuthModes,
        supportsDiscovery: pluginSupportsDiscovery,
      })
      setPluginId("")
      setPluginName("")
      setPluginBaseURL("")
      setPluginAuthModes(["apiKey"])
      setPluginSupportsDiscovery(true)
      await reloadAll()
    } catch (error: unknown) {
      setUiError(error instanceof Error ? error.message : "Failed registering plugin")
    }
  }

  const handleUnloadPlugin = async (id: string): Promise<void> => {
    setUiError(null)
    try {
      await client.unloadPlugin(id)
      await reloadAll()
    } catch (error: unknown) {
      setUiError(error instanceof Error ? error.message : "Failed removing plugin")
    }
  }

  const selectedProvider = providers.find((p) => p.providerId === selectedProviderId)

  return (
    <Dialog
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      width={860}
      maxHeight="90vh"
    >
      <div data-testid="providers-workbench" className="flex flex-col max-h-[80vh]">
        <DialogHeader
          title="Providers & Plugins"
          endContent={<Kbd keys="Esc" />}
          onOpenChange={(open) => {
            if (!open) onClose()
          }}
        />

        <div className="pt-2 shrink-0">
          <TabList
            value={activeTab}
            onChange={(val) => {
              if (val === "providers" || val === "plugins") {
                setActiveTab(val)
              }
            }}
            hasDivider
          >
            <Tab
              value="providers"
              label="Providers"
              endContent={<Badge variant="neutral" label={String(providers.length)} />}
            />
            <Tab
              value="plugins"
              label="Plugins"
              endContent={<Badge variant="neutral" label={String(plugins.length)} />}
            />
          </TabList>
        </div>

        {uiError && (
          <div role="alert" className="pt-3 shrink-0">
            <Banner
              status="error"
              title={uiError}
              isDismissable
              dismissLabel="Dismiss error"
              onDismiss={() => setUiError(null)}
            />
          </div>
        )}

        {activeDeviceFlow && activeTab === "providers" && (
          <div className="pt-3 shrink-0">
            <Banner
              status="info"
              title="Device Authorization Pending"
              description={`Enter code ${activeDeviceFlow.userCode} for ${activeDeviceFlow.providerId}`}
              endContent={
                <div className="flex items-center gap-2">
                  <Button
                    variant="secondary"
                    size="sm"
                    label="Copy code"
                    onClick={() => {
                      void navigator.clipboard.writeText(activeDeviceFlow.userCode)
                    }}
                  >
                    Copy
                  </Button>
                  {ipc.openExternalUrl && (
                    <Button
                      variant="primary"
                      size="sm"
                      label="Open Verification Page"
                      onClick={() => {
                        void ipc.openExternalUrl?.(
                          activeDeviceFlow.verificationUriComplete ?? activeDeviceFlow.verificationUri,
                        )
                      }}
                    />
                  )}
                  <Button
                    variant="destructive"
                    size="sm"
                    label="Cancel Device Auth"
                    onClick={() => {
                      void handleDeviceCancel()
                    }}
                  >
                    Cancel
                  </Button>
                </div>
              }
            />
          </div>
        )}

        {oauthWaiting && activeTab === "providers" && (
          <div className="pt-3 shrink-0">
            <Banner
              status="warning"
              title={`Waiting for OAuth Callback (${oauthWaiting.providerId})`}
              description="Complete authorization in your browser. This window will update automatically."
              endContent={
                <Button
                  variant="destructive"
                  size="sm"
                  label="Cancel OAuth"
                  onClick={() => {
                    void handleOAuthCancel()
                  }}
                >
                  Cancel
                </Button>
              }
            />
          </div>
        )}

        <div className="flex-1 overflow-hidden pt-3">
          {activeTab === "providers" && (
            <div className="flex h-full overflow-hidden gap-4">
              <div className="w-60 overflow-y-auto shrink-0 pr-3 border-r border-[var(--color-border)]">
                {providers.length === 0 ? (
                  <div className="text-center py-6">
                    <Text type="supporting" size="sm" color="secondary">
                      No providers available
                    </Text>
                  </div>
                ) : (
                  <List density="compact" edge="flush">
                    {providers.map((provider) => (
                      <ListItem
                        key={provider.providerId}
                        itemKey={provider.providerId}
                        label={provider.name}
                        isSelected={selectedProviderId === provider.providerId}
                        onClick={() => setSelectedProviderId(provider.providerId)}
                        startContent={
                          <StatusDot
                            variant={STATUS_DOT_VARIANTS[provider.status]}
                            label={STATUS_LABELS[provider.status]}
                            isPulsing={provider.status === "connecting"}
                          />
                        }
                        endContent={
                          <Text type="supporting" size="xsm" color="secondary">
                            {provider.source}
                          </Text>
                        }
                      />
                    ))}
                  </List>
                )}
              </div>

              <div className="flex-1 overflow-y-auto min-w-0 pr-1">
                {selectedProvider ? (
                  <ProviderDetail
                    provider={selectedProvider}
                    apiKey={apiKeys[selectedProvider.providerId] ?? ""}
                    onApiKeyChange={(val) => setApiKeys((prev) => ({ ...prev, [selectedProvider.providerId]: val }))}
                    baseURL={baseUrls[selectedProvider.providerId] ?? ""}
                    onBaseURLChange={(val) => setBaseUrls((prev) => ({ ...prev, [selectedProvider.providerId]: val }))}
                    onConnect={(id) => {
                      void handleApiKeyConnect(id)
                    }}
                    onOAuthStart={(id) => {
                      void handleOAuthStart(id)
                    }}
                    onDeviceStart={(id) => {
                      void handleDeviceStart(id)
                    }}
                    onDisconnect={(id) => {
                      void handleDisconnect(id)
                    }}
                    onRefreshModels={(id) => {
                      void handleRefreshModels(id)
                    }}
                    catalogCount={catalogCounts[selectedProvider.providerId]}
                    catalogWarning={catalogWarnings[selectedProvider.providerId]}
                    catalogSource={catalogSources[selectedProvider.providerId]}
                    isBusy={isBusy}
                    showAdvanced={showAdvanced[selectedProvider.providerId] ?? false}
                    onToggleAdvanced={() =>
                      setShowAdvanced((prev) => ({
                        ...prev,
                        [selectedProvider.providerId]: !prev[selectedProvider.providerId],
                      }))
                    }
                  />
                ) : (
                  <div className="flex h-full items-center justify-center text-center">
                    <Text type="supporting" size="sm" color="secondary">
                      Select a provider from the list
                    </Text>
                  </div>
                )}
              </div>
            </div>
          )}

          {activeTab === "plugins" && (
            <div className="h-full overflow-y-auto space-y-6 pr-1">
              <div>
                <div className="mb-3">
                  <Heading level={3}>Registered Plugins</Heading>
                </div>
                {plugins.length === 0 ? (
                  <Text type="supporting" size="sm" color="secondary">
                    No plugins registered
                  </Text>
                ) : (
                  <div className="space-y-2">
                    {plugins.map((plugin) => (
                      <Card key={plugin.id} padding={3} variant="muted">
                        <div className="flex items-center justify-between gap-3">
                          <div className="flex flex-wrap items-center gap-2">
                            <Text weight="medium">{plugin.name}</Text>
                            <Text type="code" size="xsm" color="secondary">
                              ({plugin.id})
                            </Text>
                            <Text type="code" size="xsm" color="secondary">
                              {plugin.kind}
                            </Text>
                            <Text type="supporting" size="xsm" color="secondary">
                              Auth: {plugin.supportedAuthModes.join(", ") || "none"}
                            </Text>
                            <Badge
                              variant={plugin.initialized ? "success" : "warning"}
                              label={plugin.initialized ? "Ready" : "Initializing"}
                            />
                          </div>
                          <Button
                            variant="destructive"
                            size="sm"
                            label={`Remove ${plugin.id}`}
                            onClick={() => {
                              void handleUnloadPlugin(plugin.id)
                            }}
                          >
                            Remove
                          </Button>
                        </div>
                      </Card>
                    ))}
                  </div>
                )}
              </div>

              <Card padding={4} variant="muted">
                <form
                  onSubmit={(e) => {
                    void handleRegisterPlugin(e)
                  }}
                  className="space-y-3"
                >
                  <Heading level={3}>Register New Provider Plugin</Heading>
                  <div className="grid grid-cols-2 gap-3">
                    <div className="col-span-2">
                      <TextInput
                        label="Plugin ID"
                        placeholder="plugin-id"
                        value={pluginId}
                        onChange={setPluginId}
                        width="100%"
                      />
                    </div>
                    <div className="col-span-2">
                      <TextInput
                        label="Plugin Name"
                        placeholder="Display Name"
                        value={pluginName}
                        onChange={setPluginName}
                        width="100%"
                      />
                    </div>
                    <Selector
                      label="Plugin Kind"
                      value={pluginKind}
                      options={[
                        { value: "openai-compatible", label: "OpenAI Compatible" },
                        { value: "anthropic-compatible", label: "Anthropic Compatible" },
                      ]}
                      onChange={(val) => {
                        if (val === "openai-compatible" || val === "anthropic-compatible") {
                          setPluginKind(val)
                        }
                      }}
                      width="100%"
                    />
                    <div className="col-span-2">
                      <TextInput
                        label="Plugin Base URL"
                        placeholder="https://gateway.example/v1"
                        value={pluginBaseURL}
                        onChange={setPluginBaseURL}
                        width="100%"
                      />
                    </div>
                    <div className="col-span-2 flex flex-wrap gap-4 pt-1">
                      <CheckboxInput
                        label="API Key"
                        value={pluginAuthModes.includes("apiKey")}
                        onChange={(checked) =>
                          setPluginAuthModes((prev) =>
                            checked
                              ? prev.includes("apiKey")
                                ? prev
                                : [...prev, "apiKey"]
                              : prev.filter((m) => m !== "apiKey"),
                          )
                        }
                      />
                      <CheckboxInput
                        label="OAuth PKCE"
                        value={pluginAuthModes.includes("oauthPkce")}
                        onChange={(checked) =>
                          setPluginAuthModes((prev) =>
                            checked
                              ? prev.includes("oauthPkce")
                                ? prev
                                : [...prev, "oauthPkce"]
                              : prev.filter((m) => m !== "oauthPkce"),
                          )
                        }
                      />
                      <CheckboxInput
                        label="Device Code"
                        value={pluginAuthModes.includes("deviceCode")}
                        onChange={(checked) =>
                          setPluginAuthModes((prev) =>
                            checked
                              ? prev.includes("deviceCode")
                                ? prev
                                : [...prev, "deviceCode"]
                              : prev.filter((m) => m !== "deviceCode"),
                          )
                        }
                      />
                      <CheckboxInput
                        label="Supports Model Discovery"
                        value={pluginSupportsDiscovery}
                        onChange={setPluginSupportsDiscovery}
                      />
                    </div>
                  </div>
                  <Button
                    type="submit"
                    variant="primary"
                    label="Add Plugin"
                    isDisabled={isBusy || !pluginId.trim() || !pluginName.trim() || !pluginBaseURL.trim()}
                  />
                </form>
              </Card>
            </div>
          )}
        </div>
      </div>
    </Dialog>
  )
}

interface ProviderDetailProps {
  readonly provider: ProviderSummary
  readonly apiKey: string
  readonly onApiKeyChange: (val: string) => void
  readonly baseURL: string
  readonly onBaseURLChange: (val: string) => void
  readonly onConnect: (providerId: string) => void
  readonly onOAuthStart: (providerId: string) => void
  readonly onDeviceStart: (providerId: string) => void
  readonly onDisconnect: (providerId: string) => void
  readonly onRefreshModels: (providerId: string) => void
  readonly catalogCount: number | undefined
  readonly catalogWarning: string | undefined
  readonly catalogSource: "remote" | "cache" | "static-fallback" | undefined
  readonly isBusy: boolean
  readonly showAdvanced: boolean
  readonly onToggleAdvanced: () => void
}

function ProviderDetail({
  provider,
  apiKey,
  onApiKeyChange,
  baseURL,
  onBaseURLChange,
  onConnect,
  onOAuthStart,
  onDeviceStart,
  onDisconnect,
  onRefreshModels,
  catalogCount,
  catalogWarning,
  catalogSource,
  isBusy,
  showAdvanced,
  onToggleAdvanced,
}: ProviderDetailProps): React.JSX.Element {
  const [showApiKey, setShowApiKey] = useState(false)

  return (
    <div className="space-y-4 max-w-xl">
      <div className="flex items-center justify-between">
        <div>
          <Heading level={3}>{provider.name}</Heading>
          <div className="flex items-center gap-2 mt-1">
            <span data-testid={`provider-status-${provider.providerId}`}>
              <Badge
                variant={STATUS_BADGE_VARIANTS[provider.status]}
                label={STATUS_LABELS[provider.status]}
              />
            </span>
            <Text type="supporting" size="xsm" color="secondary">
              {provider.source}
            </Text>
          </div>
        </div>
        {(provider.status === "connected" || provider.status === "expired") && (
          <Button
            variant="destructive"
            size="sm"
            label={`Disconnect ${provider.name}`}
            isDisabled={isBusy}
            onClick={() => onDisconnect(provider.providerId)}
          >
            Disconnect
          </Button>
        )}
      </div>

      {provider.lastError && <Banner status="error" title={provider.lastError} />}

      <div className="space-y-3">
        <Heading level={4} color="secondary">
          Authentication
        </Heading>

        {provider.supportedAuthModes.includes("apiKey") && (
          <Card padding={3} variant="muted">
            <div className="space-y-2">
              <div className="flex items-center gap-2">
                <Text weight="medium">API Key</Text>
                {provider.authMode === "apiKey" && <Badge variant="success" label="Active" />}
              </div>
              <div className="flex items-center gap-2">
                <div className="flex-1 min-w-0">
                  <TextInput
                    label={`API key for ${provider.name}`}
                    isLabelHidden
                    type={showApiKey ? "text" : "password"}
                    placeholder="Enter API key"
                    value={apiKey}
                    onChange={onApiKeyChange}
                    width="100%"
                  />
                </div>
                <Button
                  variant="secondary"
                  size="sm"
                  label={showApiKey ? "Hide API key" : "Show API key"}
                  onClick={() => setShowApiKey(!showApiKey)}
                >
                  {showApiKey ? "Hide" : "Show"}
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  label={`Connect ${provider.name}`}
                  isDisabled={isBusy || !apiKey.trim()}
                  onClick={() => onConnect(provider.providerId)}
                >
                  Connect
                </Button>
              </div>
            </div>
          </Card>
        )}

        {provider.supportedAuthModes.includes("oauthPkce") && (
          <Button
            variant={provider.authMode === "oauthPkce" ? "primary" : "secondary"}
            width="100%"
            isDisabled={isBusy}
            label={`OAuth PKCE for ${provider.name}`}
            onClick={() => onOAuthStart(provider.providerId)}
          >
            {provider.authMode === "oauthPkce" ? "OAuth PKCE Connected" : "Connect with OAuth PKCE"}
          </Button>
        )}

        {provider.supportedAuthModes.includes("deviceCode") && (
          <Button
            variant={provider.authMode === "deviceCode" ? "primary" : "secondary"}
            width="100%"
            isDisabled={isBusy}
            label={`Device Code for ${provider.name}`}
            onClick={() => onDeviceStart(provider.providerId)}
          >
            {provider.authMode === "deviceCode" ? "Device Code Connected" : "Connect with Device Code"}
          </Button>
        )}
      </div>

      <Button
        variant="ghost"
        size="sm"
        width="100%"
        label="Advanced"
        onClick={onToggleAdvanced}
      >
        {showAdvanced ? "Hide Advanced" : "Advanced"}
      </Button>

      {showAdvanced && (
        <div className="space-y-2">
          <Divider />
          <TextInput
            label={`Base URL for ${provider.name}`}
            placeholder={provider.baseURL ?? "Optional base URL override"}
            value={baseURL}
            onChange={onBaseURLChange}
            width="100%"
          />
        </div>
      )}

      <Divider />

      <div className="space-y-2">
        <div className="flex items-center justify-between">
          <Heading level={4} color="secondary">
            Discovered Models
          </Heading>
          <Button
            variant="secondary"
            size="sm"
            label={`Refresh models for ${provider.name}`}
            isDisabled={isBusy}
            onClick={() => onRefreshModels(provider.providerId)}
          >
            Refresh
          </Button>
        </div>

        <div className="flex items-center gap-2">
          {catalogCount !== undefined && (
            <Text type="code" size="xsm">
              {catalogCount} models
            </Text>
          )}
          {catalogSource && (
            <Badge
              variant={catalogSource === "remote" ? "success" : "warning"}
              label={
                catalogSource === "remote"
                  ? "Live"
                  : catalogSource === "cache"
                    ? "Cached"
                    : "Static Fallback"
              }
            />
          )}
        </div>

        {catalogWarning && <Banner status="warning" title={catalogWarning} />}
      </div>
    </div>
  )
}
