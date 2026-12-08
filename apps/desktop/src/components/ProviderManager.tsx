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

const STATUS_BADGE_STYLES: Record<ProviderConnectionStatus, string> = {
  disconnected: "bg-[var(--color-surface)] text-[var(--color-ink-muted)] border-[var(--color-border)]",
  connecting: "bg-[var(--color-warning)]/20 text-[var(--color-warning)] border-[var(--color-warning)]/40",
  connected: "bg-[var(--color-success)]/20 text-[var(--color-success)] border-[var(--color-success)]/40",
  error: "bg-[var(--color-danger)]/20 text-[var(--color-danger)] border-[var(--color-danger)]/40",
  expired: "bg-[var(--color-warning)]/20 text-[var(--color-warning)] border-[var(--color-warning)]/40",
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
    <section className="space-y-4 rounded-[var(--radius-card)] border border-[var(--color-border)] bg-[var(--color-surface-elevated)] p-4">
      <div className="flex items-center justify-between">
        <h2 className="text-sm font-semibold">Provider Connections &amp; Plugins</h2>
        <span className="text-xs text-[var(--color-ink-muted)]">
          Plugins: {plugins.length}
        </span>
      </div>

      {uiError !== null ? (
        <div
          role="alert"
          className="rounded-md border border-[var(--color-danger)] bg-[var(--color-danger)]/10 px-3 py-2 text-xs text-[var(--color-danger)]"
        >
          {uiError}
        </div>
      ) : null}

      {activeDeviceFlow !== null ? (
        <div className="rounded-lg border border-[var(--color-accent)] bg-[var(--color-surface-muted)] p-3 text-xs">
          <div className="font-semibold">Device Authorization Pending ({activeDeviceFlow.providerId})</div>
          <p className="mt-1">
            Code: <strong className="font-[var(--font-mono)]">{activeDeviceFlow.userCode}</strong>
          </p>
          <div className="mt-2 flex items-center gap-2">
            <button
              type="button"
              onClick={() => {
                if (ipc.openExternalUrl) {
                  void ipc.openExternalUrl(
                    activeDeviceFlow.verificationUriComplete ?? activeDeviceFlow.verificationUri,
                  )
                }
              }}
              className="rounded bg-[var(--color-accent)] px-2.5 py-1 text-white"
            >
              Open Verification Page
            </button>
            <button
              type="button"
              aria-label="Cancel Device Auth"
              onClick={() => {
                void handleDeviceCancel()
              }}
              className="rounded border border-[var(--color-danger)] px-2.5 py-1 text-[var(--color-danger)]"
            >
              Cancel Device Auth
            </button>
          </div>
        </div>
      ) : null}

      <div className="space-y-3">
        {providers.map((provider) => (
          <div
            key={provider.providerId}
            className="rounded-lg border border-[var(--color-border)] bg-[var(--color-surface-muted)] p-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="text-sm font-medium">{provider.name}</span>
                <span
                  data-testid={`provider-status-${provider.providerId}`}
                  className={`rounded-full border px-2 py-0.5 text-[11px] uppercase ${STATUS_BADGE_STYLES[provider.status]}`}
                >
                  {provider.status}
                </span>
                <span className="text-[11px] text-[var(--color-ink-muted)]">{provider.source}</span>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  aria-label={`Refresh models for ${provider.name}`}
                  onClick={() => {
                    void handleRefreshModels(provider.providerId)
                  }}
                  className="rounded border border-[var(--color-border)] px-2 py-1 text-xs hover:border-[var(--color-accent)]"
                >
                  Refresh Models
                  {catalogCounts[provider.providerId] !== undefined
                    ? ` (${catalogCounts[provider.providerId]})`
                    : ""}
                </button>
                {provider.status === "connected" || provider.status === "expired" ? (
                  <button
                    type="button"
                    aria-label={`Disconnect ${provider.name}`}
                    onClick={() => {
                      void handleDisconnect(provider.providerId)
                    }}
                    className="rounded border border-[var(--color-danger)] px-2 py-1 text-xs text-[var(--color-danger)]"
                  >
                    Disconnect
                  </button>
                ) : null}
              </div>
            </div>

            {provider.lastError ? (
              <p className="mt-1 text-xs text-[var(--color-danger)]">{provider.lastError}</p>
            ) : null}
            {catalogWarnings[provider.providerId] ? (
              <p className="mt-1 text-xs text-[var(--color-warning)]">
                {catalogWarnings[provider.providerId]}
              </p>
            ) : null}

            <div className="mt-2 flex flex-wrap items-center gap-2">
              {provider.supportedAuthModes.includes("apiKey") ? (
                <>
                  <input
                    type="password"
                    aria-label={`API key for ${provider.name}`}
                    placeholder="Enter API key"
                    value={apiKeys[provider.providerId] ?? ""}
                    onChange={(e) => {
                      const val = e.target.value
                      setApiKeys((prev) => ({ ...prev, [provider.providerId]: val }))
                    }}
                    className="rounded border border-[var(--color-border)] bg-[var(--color-surface)] px-2 py-1 text-xs"
                  />
                  <input
                    type="text"
                    aria-label={`Base URL for ${provider.name}`}
                    placeholder={provider.baseURL ?? "Optional base URL"}
                    value={baseUrls[provider.providerId] ?? ""}
                    onChange={(e) => {
                      const val = e.target.value
                      setBaseUrls((prev) => ({ ...prev, [provider.providerId]: val }))
                    }}
                    className="rounded border border-[var(--color-border)] bg-[var(--color-surface)] px-2 py-1 text-xs"
                  />
                  <button
                    type="button"
                    disabled={isBusy}
                    aria-label={`Connect ${provider.name}`}
                    onClick={() => {
                      void handleApiKeyConnect(provider.providerId)
                    }}
                    className="rounded bg-[var(--color-accent)] px-2.5 py-1 text-xs font-medium text-white disabled:opacity-50"
                  >
                    Connect
                  </button>
                </>
              ) : null}

              {provider.supportedAuthModes.includes("oauthPkce") ? (
                <button
                  type="button"
                  disabled={isBusy}
                  aria-label={`OAuth PKCE for ${provider.name}`}
                  onClick={() => {
                    void handleOAuthStart(provider.providerId)
                  }}
                  className="rounded border border-[var(--color-border)] px-2.5 py-1 text-xs hover:border-[var(--color-accent)]"
                >
                  OAuth PKCE
                </button>
              ) : null}

              {provider.supportedAuthModes.includes("deviceCode") ? (
                <button
                  type="button"
                  disabled={isBusy}
                  aria-label={`Device Code for ${provider.name}`}
                  onClick={() => {
                    void handleDeviceStart(provider.providerId)
                  }}
                  className="rounded border border-[var(--color-border)] px-2.5 py-1 text-xs hover:border-[var(--color-accent)]"
                >
                  Device Code
                </button>
              ) : null}
            </div>
          </div>
        ))}
      </div>

      <form
        onSubmit={(e) => {
          void handleRegisterPlugin(e)
        }}
        className="flex flex-wrap items-center gap-2 border-t border-[var(--color-border)] pt-3"
      >
        <input
          type="text"
          aria-label="Plugin ID"
          placeholder="plugin-id"
          value={pluginId}
          onChange={(e) => setPluginId(e.target.value)}
          className="w-28 rounded border border-[var(--color-border)] bg-[var(--color-surface)] px-2 py-1 text-xs"
        />
        <input
          type="text"
          aria-label="Plugin Name"
          placeholder="Display Name"
          value={pluginName}
          onChange={(e) => setPluginName(e.target.value)}
          className="w-32 rounded border border-[var(--color-border)] bg-[var(--color-surface)] px-2 py-1 text-xs"
        />
        <select
          aria-label="Plugin Kind"
          value={pluginKind}
          onChange={(e) =>
            setPluginKind(e.target.value as "openai-compatible" | "anthropic-compatible")
          }
          className="rounded border border-[var(--color-border)] bg-[var(--color-surface)] px-2 py-1 text-xs"
        >
          <option value="openai-compatible">openai-compatible</option>
          <option value="anthropic-compatible">anthropic-compatible</option>
        </select>
        <input
          type="text"
          aria-label="Plugin Base URL"
          placeholder="https://gateway.example/v1"
          value={pluginBaseURL}
          onChange={(e) => setPluginBaseURL(e.target.value)}
          className="flex-1 rounded border border-[var(--color-border)] bg-[var(--color-surface)] px-2 py-1 text-xs"
        />
        <button
          type="submit"
          className="rounded bg-[var(--color-surface-muted)] border border-[var(--color-border)] px-2.5 py-1 text-xs hover:border-[var(--color-accent)]"
        >
          Add Plugin
        </button>
      </form>
    </section>
  )
}
