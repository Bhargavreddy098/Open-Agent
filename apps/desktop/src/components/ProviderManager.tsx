import { Badge } from "@astryxdesign/core/Badge"
import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Card } from "@astryxdesign/core/Card"
import { Divider } from "@astryxdesign/core/Divider"
import { Heading } from "@astryxdesign/core/Heading"
import { Selector } from "@astryxdesign/core/Selector"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useEffect, useRef, useState } from "react"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type {
  DeviceFlowStartResult,
  DiscoveredModelCatalog,
  PluginSummary,
  ProviderConnectionStatus,
  ProviderSummary,
} from "../types/sidecar.ts"

export interface ProviderManagerProps {
  readonly client: SidecarClient
  readonly ipc: SidecarIpcBridge
  readonly onProvidersUpdated?: (providers: ReadonlyArray<ProviderSummary>) => void
  readonly onCatalogUpdated?: (catalog: DiscoveredModelCatalog) => void
}

const STATUS_BADGE_VARIANTS: Record<
  ProviderConnectionStatus,
  "neutral" | "warning" | "success" | "error"
> = {
  disconnected: "neutral",
  connecting: "warning",
  connected: "success",
  error: "error",
  expired: "warning",
}

/**
 * Manages provider connections (API key, OAuth PKCE, Device Code), plugins, and dynamic model catalogs.
 */
export function ProviderManager({
  client,
  ipc,
  onProvidersUpdated,
  onCatalogUpdated,
}: ProviderManagerProps): React.JSX.Element {
  const [providers, setProviders] = useState<ReadonlyArray<ProviderSummary>>([])
  const [plugins, setPlugins] = useState<ReadonlyArray<PluginSummary>>([])
  const [apiKeys, setApiKeys] = useState<Record<string, string>>({})
  const [baseUrls, setBaseUrls] = useState<Record<string, string>>({})
  const [catalogWarnings, setCatalogWarnings] = useState<Record<string, string>>({})
  const [catalogCounts, setCatalogCounts] = useState<Record<string, number>>({})
  const [activeDeviceFlow, setActiveDeviceFlow] = useState<DeviceFlowStartResult | null>(null)
  const [uiError, setUiError] = useState<string | null>(null)
  const [isBusy, setIsBusy] = useState(false)

  const [pluginId, setPluginId] = useState("")
  const [pluginName, setPluginName] = useState("")
  const [pluginKind, setPluginKind] = useState<"openai-compatible" | "anthropic-compatible">(
    "openai-compatible",
  )
  const [pluginBaseURL, setPluginBaseURL] = useState("")

  const pollTimersRef = useRef<Set<ReturnType<typeof setTimeout>>>(new Set())
  const unmountedRef = useRef(false)

  useEffect(() => {
    unmountedRef.current = false
    const timers = pollTimersRef.current
    return () => {
      unmountedRef.current = true
      for (const timer of timers) {
        clearTimeout(timer)
      }
      timers.clear()
    }
  }, [])

  const reloadAll = async (): Promise<void> => {
    try {
      const [nextProviders, nextPlugins] = await Promise.all([
        client.listProviders(),
        client.listPlugins(),
      ])
      if (!unmountedRef.current) {
        setProviders(nextProviders)
        setPlugins(nextPlugins)
        onProvidersUpdated?.(nextProviders)
      }
    } catch (error: unknown) {
      if (!unmountedRef.current) {
        setUiError(error instanceof Error ? error.message : "Failed to load providers")
      }
    }
  }

  useEffect(() => {
    void reloadAll()
  }, [])

  const schedulePoll = (fn: () => Promise<void>, delayMs: number): void => {
    if (unmountedRef.current) {
      return
    }
    const timer = setTimeout(() => {
      pollTimersRef.current.delete(timer)
      if (!unmountedRef.current) {
        void fn()
      }
    }, delayMs)
    pollTimersRef.current.add(timer)
  }

  const handleApiKeyConnect = async (providerId: string): Promise<void> => {
    const key = apiKeys[providerId]?.trim() ?? ""
    if (!key) {
      return
    }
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
      const pollOAuth = async (): Promise<void> => {
        try {
          const statusRes = await client.getOAuthStatus(providerId, started.flowId)
          if (unmountedRef.current) {
            return
          }
          if (statusRes.status === "authorized") {
            await reloadAll()
            return
          }
          if (statusRes.status === "failed" || statusRes.status === "expired") {
            setUiError(statusRes.error ?? "OAuth authorization failed")
            await reloadAll()
            return
          }
          if (statusRes.status === "pending") {
            schedulePoll(pollOAuth, 400)
          }
        } catch (error: unknown) {
          if (!unmountedRef.current) {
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

  const handleDeviceStart = async (providerId: string): Promise<void> => {
    setIsBusy(true)
    setUiError(null)
    try {
      const started = await client.startDeviceAuth(providerId)
      setActiveDeviceFlow(started)
      const pollDevice = async (): Promise<void> => {
        try {
          const statusRes = await client.getDeviceStatus(providerId, started.flowId)
          if (unmountedRef.current) {
            return
          }
          if (statusRes.status === "authorized") {
            setActiveDeviceFlow(null)
            await reloadAll()
            return
          }
          if (
            statusRes.status === "cancelled" ||
            statusRes.status === "failed" ||
            statusRes.status === "expired"
          ) {
            setActiveDeviceFlow(null)
            if (statusRes.error) {
              setUiError(statusRes.error)
            }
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
    if (!activeDeviceFlow) {
      return
    }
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
      if (catalog.warning) {
        setCatalogWarnings((prev) => ({ ...prev, [providerId]: catalog.warning! }))
      } else {
        setCatalogWarnings((prev) => {
          const next = { ...prev }
          delete next[providerId]
          return next
        })
      }
      onCatalogUpdated?.(catalog)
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

  const handleRegisterPlugin = async (event: React.FormEvent<HTMLFormElement>): Promise<void> => {
    event.preventDefault()
    if (!pluginId.trim() || !pluginName.trim() || !pluginBaseURL.trim()) {
      return
    }
    setUiError(null)
    try {
      await client.registerPlugin({
        id: pluginId.trim(),
        name: pluginName.trim(),
        kind: pluginKind,
        baseURL: pluginBaseURL.trim(),
      })
      setPluginId("")
      setPluginName("")
      setPluginBaseURL("")
      await reloadAll()
    } catch (error: unknown) {
      setUiError(error instanceof Error ? error.message : "Failed registering plugin")
    }
  }

  return (
    <Card padding={4} variant="muted">
      <div className="space-y-4">
        <div className="flex items-center justify-between">
          <Heading level={2}>Provider Connections &amp; Plugins</Heading>
          <Text type="supporting" size="xsm" color="secondary">
            Plugins: {plugins.length}
          </Text>
        </div>

        {uiError !== null ? (
          <div role="alert">
            <Banner status="error" title={uiError} />
          </div>
        ) : null}

        {activeDeviceFlow !== null ? (
          <Banner
            status="info"
            title={`Device Authorization Pending (${activeDeviceFlow.providerId})`}
            description={`Code: ${activeDeviceFlow.userCode}`}
            endContent={
              <div className="flex items-center gap-2">
                <Button
                  variant="primary"
                  size="sm"
                  label="Open Verification Page"
                  onClick={() => {
                    if (ipc.openExternalUrl) {
                      void ipc.openExternalUrl(
                        activeDeviceFlow.verificationUriComplete ?? activeDeviceFlow.verificationUri,
                      )
                    }
                  }}
                />
                <Button
                  variant="destructive"
                  size="sm"
                  label="Cancel Device Auth"
                  onClick={() => {
                    void handleDeviceCancel()
                  }}
                />
              </div>
            }
          />
        ) : null}

        <div className="space-y-3">
          {providers.map((provider) => (
            <Card key={provider.providerId} padding={3}>
              <div className="space-y-2">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <Text weight="medium">{provider.name}</Text>
                    <span data-testid={`provider-status-${provider.providerId}`}>
                      <Badge
                        variant={STATUS_BADGE_VARIANTS[provider.status]}
                        label={provider.status}
                      />
                    </span>
                    <Text type="supporting" size="xsm" color="secondary">
                      {provider.source}
                    </Text>
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    <Button
                      variant="secondary"
                      size="sm"
                      label={`Refresh models for ${provider.name}`}
                      onClick={() => {
                        void handleRefreshModels(provider.providerId)
                      }}
                    >
                      Refresh Models
                      {catalogCounts[provider.providerId] !== undefined
                        ? ` (${catalogCounts[provider.providerId]})`
                        : ""}
                    </Button>
                    {provider.status === "connected" || provider.status === "expired" ? (
                      <Button
                        variant="destructive"
                        size="sm"
                        label={`Disconnect ${provider.name}`}
                        onClick={() => {
                          void handleDisconnect(provider.providerId)
                        }}
                      >
                        Disconnect
                      </Button>
                    ) : null}
                  </div>
                </div>

                {provider.lastError ? <Banner status="error" title={provider.lastError} /> : null}
                {catalogWarnings[provider.providerId] ? (
                  <Banner status="warning" title={catalogWarnings[provider.providerId]!} />
                ) : null}

                <div className="flex flex-wrap items-center gap-2 pt-1">
                  {provider.supportedAuthModes.includes("apiKey") ? (
                    <>
                      <TextInput
                        type="password"
                        label={`API key for ${provider.name}`}
                        isLabelHidden
                        size="sm"
                        placeholder="Enter API key"
                        value={apiKeys[provider.providerId] ?? ""}
                        onChange={(val) => {
                          setApiKeys((prev) => ({ ...prev, [provider.providerId]: val }))
                        }}
                      />
                      <TextInput
                        type="text"
                        label={`Base URL for ${provider.name}`}
                        isLabelHidden
                        size="sm"
                        placeholder={provider.baseURL ?? "Optional base URL"}
                        value={baseUrls[provider.providerId] ?? ""}
                        onChange={(val) => {
                          setBaseUrls((prev) => ({ ...prev, [provider.providerId]: val }))
                        }}
                      />
                      <Button
                        variant="primary"
                        size="sm"
                        isDisabled={isBusy}
                        label={`Connect ${provider.name}`}
                        onClick={() => {
                          void handleApiKeyConnect(provider.providerId)
                        }}
                      >
                        Connect
                      </Button>
                    </>
                  ) : null}

                  {provider.supportedAuthModes.includes("oauthPkce") ? (
                    <Button
                      variant="secondary"
                      size="sm"
                      isDisabled={isBusy}
                      label={`OAuth PKCE for ${provider.name}`}
                      onClick={() => {
                        void handleOAuthStart(provider.providerId)
                      }}
                    >
                      OAuth PKCE
                    </Button>
                  ) : null}

                  {provider.supportedAuthModes.includes("deviceCode") ? (
                    <Button
                      variant="secondary"
                      size="sm"
                      isDisabled={isBusy}
                      label={`Device Code for ${provider.name}`}
                      onClick={() => {
                        void handleDeviceStart(provider.providerId)
                      }}
                    >
                      Device Code
                    </Button>
                  ) : null}
                </div>
              </div>
            </Card>
          ))}
        </div>

        <Divider />

        <form
          onSubmit={(e) => {
            void handleRegisterPlugin(e)
          }}
          className="flex flex-wrap items-center gap-2"
        >
          <TextInput
            label="Plugin ID"
            isLabelHidden
            size="sm"
            width={112}
            placeholder="plugin-id"
            value={pluginId}
            onChange={setPluginId}
          />
          <TextInput
            label="Plugin Name"
            isLabelHidden
            size="sm"
            width={128}
            placeholder="Display Name"
            value={pluginName}
            onChange={setPluginName}
          />
          <Selector
            label="Plugin Kind"
            isLabelHidden
            size="sm"
            value={pluginKind}
            options={[
              { value: "openai-compatible", label: "openai-compatible" },
              { value: "anthropic-compatible", label: "anthropic-compatible" },
            ]}
            onChange={(val) => {
              if (val === "openai-compatible" || val === "anthropic-compatible") {
                setPluginKind(val)
              }
            }}
          />
          <div className="flex-1 min-w-[160px]">
            <TextInput
              label="Plugin Base URL"
              isLabelHidden
              size="sm"
              width="100%"
              placeholder="https://gateway.example/v1"
              value={pluginBaseURL}
              onChange={setPluginBaseURL}
            />
          </div>
          <Button type="submit" variant="secondary" size="sm" label="Add Plugin" />
        </form>
      </div>
    </Card>
  )
}
