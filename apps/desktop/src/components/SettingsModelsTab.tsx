import { AlertDialog } from "@astryxdesign/core/AlertDialog"
import { Badge } from "@astryxdesign/core/Badge"
import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Card } from "@astryxdesign/core/Card"
import { Divider } from "@astryxdesign/core/Divider"
import { Heading } from "@astryxdesign/core/Heading"
import { Icon } from "@astryxdesign/core/Icon"
import { IconButton } from "@astryxdesign/core/IconButton"
import { List, ListItem } from "@astryxdesign/core/List"
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useCallback, useEffect, useMemo, useState } from "react"
import { CATALOG_LABELS, type Catalogs, type LoadCatalog } from "../model-catalogs.ts"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type {
  DeviceFlowStartResult,
  DiscoveredModelCatalog,
  OAuthFlowStartResult,
  ProviderSummary,
} from "../types/sidecar.ts"
import { EyeIcon, EyeSlashIcon } from "./Icons.tsx"

export type AuthFlow =
  | { readonly mode: "oauthPkce"; readonly session: OAuthFlowStartResult }
  | { readonly mode: "deviceCode"; readonly session: DeviceFlowStartResult }

const AUTH_LABELS = {
  apiKey: "API Key",
  oauthPkce: "OAuth 2.0 PKCE",
  deviceCode: "Device Code",
} as const
type AuthMethod = keyof typeof AUTH_LABELS

const BUILTIN_PROVIDERS = [
  {
    id: "openai",
    name: "OpenAI",
    type: "OpenAI",
    baseURL: "https://api.openai.com/v1",
    supportedAuthModes: ["apiKey", "oauthPkce", "deviceCode"] as AuthMethod[],
  },
  {
    id: "anthropic",
    name: "Anthropic",
    type: "Anthropic",
    baseURL: "https://api.anthropic.com/v1",
    supportedAuthModes: ["apiKey", "oauthPkce"] as AuthMethod[],
  },
  {
    id: "google",
    name: "Google Gemini",
    type: "Google",
    baseURL: "https://generativelanguage.googleapis.com/v1beta",
    supportedAuthModes: ["apiKey"] as AuthMethod[],
  },
  {
    id: "openai-compatible",
    name: "OpenAI Compatible",
    type: "Custom",
    baseURL: "http://localhost:8080/v1",
    supportedAuthModes: ["apiKey"] as AuthMethod[],
  },
  {
    id: "anthropic-compatible",
    name: "Anthropic Compatible",
    type: "Custom",
    baseURL: "http://localhost:8080/v1",
    supportedAuthModes: ["apiKey"] as AuthMethod[],
  },
] as const

interface SettingsModelsTabProps {
  readonly client: SidecarClient
  readonly ipc: SidecarIpcBridge
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly clearCatalog: (providerId: string) => void
  readonly reloadProviders: () => Promise<void>
  readonly onModelsImported: (providerId: string, catalog: DiscoveredModelCatalog) => void
  readonly onUseModelInChat: (providerId: string, modelId: string) => void
}

export function SettingsModelsTab({
  client,
  ipc,
  providers,
  catalogs,
  loadCatalog,
  clearCatalog,
  reloadProviders,
  onModelsImported,
  onUseModelInChat,
}: SettingsModelsTabProps): React.JSX.Element {
  const [selectedProviderId, setSelectedProviderId] = useState<string>()
  const [method, setMethod] = useState<AuthMethod>()
  const [apiKey, setApiKey] = useState("")
  const [baseURL, setBaseURL] = useState("")
  const [providerName, setProviderName] = useState("")
  const [showApiKey, setShowApiKey] = useState(false)
  const [confirmDisconnect, setConfirmDisconnect] = useState(false)
  const [isBusy, setIsBusy] = useState(false)
  const [error, setError] = useState<string>()
  const [copiedCode, setCopiedCode] = useState<string>()
  const [flow, setFlow] = useState<AuthFlow>()

  const allProviders = useMemo(() => {
    const builtin = BUILTIN_PROVIDERS.map((p) => {
      const existing = providers.find((ex) => ex.providerId === p.id)
      const modes = existing?.supportedAuthModes.filter((m): m is AuthMethod => m !== "none")
      return {
        ...p,
        supportedAuthModes: modes && modes.length > 0 ? modes : p.supportedAuthModes,
        source: "builtin" as const,
        existingProvider: existing,
      }
    })
    const plugin = providers
      .filter((p) => p.source === "plugin")
      .map((p) => ({
        id: p.providerId,
        name: p.name,
        type: "Plugin",
        baseURL: p.baseURL ?? "",
        supportedAuthModes: p.supportedAuthModes.filter((m): m is AuthMethod => m !== "none"),
        source: "plugin" as const,
        existingProvider: p,
      }))
    return [...builtin, ...plugin]
  }, [providers])

  useEffect(() => {
    const exists = allProviders.some((p) => p.id === selectedProviderId)
    if (!exists && allProviders.length > 0) {
      const firstConnected = allProviders.find((p) => p.existingProvider?.status === "connected")
      setSelectedProviderId((firstConnected ?? allProviders[0])?.id)
    }
  }, [allProviders, selectedProviderId])

  const selectedProviderDef = allProviders.find((p) => p.id === selectedProviderId)
  const existingProvider = selectedProviderDef?.existingProvider
  const isConnected = existingProvider?.status === "connected"
  const options = selectedProviderDef?.supportedAuthModes ?? []
  const auth = method && options.includes(method) ? method : options[0]
  const hasCredential =
    existingProvider?.authMode !== "none" && existingProvider?.authMode !== undefined

  useEffect(() => {
    if (!selectedProviderDef) return
    setProviderName(selectedProviderDef.name)
    setBaseURL(existingProvider?.baseURL ?? selectedProviderDef.baseURL ?? "")
    setApiKey("")
    setMethod(undefined)
    setShowApiKey(false)
    setError(undefined)
  }, [selectedProviderDef?.id])

  useEffect(() => {
    if (!flow) return
    let active = true
    let timer: ReturnType<typeof setTimeout>
    const flowProviderId = flow.session.providerId

    const poll = async (): Promise<void> => {
      try {
        if (flow.mode === "deviceCode") {
          const res = await client.getDeviceStatus(flowProviderId, flow.session.flowId)
          if (!active) return
          if (res.status === "authorized") {
            setFlow(undefined)
            await reloadProviders()
            const catalog = await loadCatalog(flowProviderId, true)
            if (catalog) onModelsImported(flowProviderId, catalog)
            return
          }
          if (res.status !== "pending") {
            setFlow(undefined)
            setError(res.error ?? "Authorization did not complete")
            await reloadProviders()
            return
          }
          timer = setTimeout(() => void poll(), Math.max(50, Math.round(res.intervalSec * 1000)))
        } else {
          const res = await client.getOAuthStatus(flowProviderId, flow.session.flowId)
          if (!active) return
          if (res.status === "authorized") {
            setFlow(undefined)
            await reloadProviders()
            const catalog = await loadCatalog(flowProviderId, true)
            if (catalog) onModelsImported(flowProviderId, catalog)
            return
          }
          if (res.status !== "pending") {
            setFlow(undefined)
            setError(res.error ?? "Authorization did not complete")
            await reloadProviders()
            return
          }
          timer = setTimeout(() => void poll(), 400)
        }
      } catch (failure: unknown) {
        if (active) {
          setFlow(undefined)
          setError(failure instanceof Error ? failure.message : "Could not check authorization status")
        }
      }
    }

    timer = setTimeout(() => void poll(), 50)
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [client, flow, loadCatalog, onModelsImported, reloadProviders])

  const run = useCallback(async (operation: () => Promise<void>): Promise<void> => {
    setError(undefined)
    setIsBusy(true)
    try {
      await operation()
    } catch (failure: unknown) {
      setError(failure instanceof Error ? failure.message : "Provider request failed")
    } finally {
      setIsBusy(false)
    }
  }, [])

  const openUrl = useCallback(
    async (url: string): Promise<void> => {
      if (!ipc.openExternalUrl) throw new Error("Could not open an external browser")
      await ipc.openExternalUrl(url)
    },
    [ipc],
  )

  const connect = useCallback(
    async (event: React.FormEvent<HTMLFormElement>): Promise<void> => {
      event.preventDefault()
      if (!selectedProviderDef) return
      const trimmedKey = apiKey.trim()
      const override = baseURL.trim()
      const request = override ? { baseURL: override } : {}
      await run(async () => {
        if (auth === "apiKey") {
          if (!trimmedKey) throw new Error("Enter an API key")
          setApiKey("")
          setShowApiKey(false)
          await client.connectApiKey(selectedProviderDef.id, {
            ...request,
            authMode: "apiKey",
            apiKey: trimmedKey,
          })
          await reloadProviders()
          const catalog = await loadCatalog(selectedProviderDef.id, true)
          if (catalog) onModelsImported(selectedProviderDef.id, catalog)
        } else if (auth === "oauthPkce") {
          const session = await client.startOAuthPkce(selectedProviderDef.id, request)
          setFlow({ mode: auth, session })
          await reloadProviders()
          await openUrl(session.authorizeUrl)
        } else if (auth === "deviceCode") {
          const session = await client.startDeviceAuth(selectedProviderDef.id, request)
          setCopiedCode(undefined)
          setFlow({ mode: auth, session })
          await reloadProviders()
        }
      })
    },
    [
      apiKey,
      auth,
      baseURL,
      client,
      loadCatalog,
      onModelsImported,
      openUrl,
      reloadProviders,
      run,
      selectedProviderDef,
    ],
  )

  const disconnect = useCallback(async (): Promise<void> => {
    if (!selectedProviderDef) return
    await run(async () => {
      await client.disconnectProvider(selectedProviderDef.id)
      clearCatalog(selectedProviderDef.id)
      await reloadProviders()
    })
    setConfirmDisconnect(false)
  }, [clearCatalog, client, reloadProviders, run, selectedProviderDef])

  const cancelFlow = useCallback(async (): Promise<void> => {
    if (!flow) return
    const { providerId: id, flowId } = flow.session
    if (flow.mode === "deviceCode") await client.cancelDeviceAuth(id, flowId)
    else await client.disconnectProvider(id)
    setFlow(undefined)
    setError(undefined)
    await reloadProviders()
  }, [client, flow, reloadProviders])

  const entry = selectedProviderDef ? catalogs[selectedProviderDef.id] : undefined
  const catalog = entry?.catalog
  const modelCount = catalog?.models.length ?? 0
  const isLive = catalog?.source === "remote"
  const activeFlowForSelected = flow?.session.providerId === selectedProviderDef?.id ? flow : undefined

  return (
    <Stack direction="horizontal" width="100%" height="100%" className="min-w-0 flex-1 overflow-hidden">
      <Stack
        as="nav"
        aria-label="Providers"
        height="100%"
        padding={3}
        gap={2}
        className="w-providers shrink-0 overflow-y-auto border-r border-line bg-pane"
      >
        <Stack paddingInline={2} paddingBlockStart={1}>
          <Text type="supporting" size="xsm" weight="medium" color="secondary">
            Providers
          </Text>
        </Stack>

        <Stack gap={1} className="[&_button]:justify-start">
          {allProviders.map((provider) => {
            const existing = provider.existingProvider
            const count = existing ? catalogs[existing.providerId]?.catalog?.models.length ?? 0 : 0
            const isActive = selectedProviderId === provider.id
            const statusVariant =
              existing?.status === "connected"
                ? "success"
                : existing?.status === "connecting"
                  ? "warning"
                  : existing?.status === "error"
                    ? "error"
                    : "neutral"
            const statusLabel = existing?.status ?? "Not configured"

            return (
              <div
                key={provider.id}
                className={
                  isActive
                    ? "rounded-lg border border-line bg-tint transition-colors duration-150"
                    : "rounded-lg transition-colors duration-150"
                }
              >
                <Button
                  variant="ghost"
                  size="sm"
                  width="100%"
                  label={provider.name}
                  onClick={() => setSelectedProviderId(provider.id)}
                  icon={<StatusDot variant={statusVariant} label={statusLabel} />}
                  endContent={count > 0 ? <Badge variant="neutral" label={String(count)} /> : undefined}
                />
              </div>
            )
          })}
        </Stack>
      </Stack>

      <Stack className="min-w-0 flex-1 overflow-y-auto overscroll-contain bg-canvas">
        {selectedProviderDef && (
          <Stack padding={6} gap={5} className="w-full max-w-settings-form">
            <Stack direction="horizontal" justify="between" align="start" gap={4}>
              <Stack gap={1}>
                <Heading level={2}>{selectedProviderDef.name}</Heading>
                <Text type="code" size="xsm" color="secondary">
                  {selectedProviderDef.id} · {selectedProviderDef.type}
                </Text>
                <Stack direction="horizontal" align="center" gap={2} paddingBlockStart={1}>
                  <StatusDot
                    variant={
                      isConnected
                        ? "success"
                        : existingProvider?.status === "connecting"
                          ? "warning"
                          : "neutral"
                    }
                    label={existingProvider?.status ?? "Not configured"}
                  />
                  <Text size="sm" color="secondary">
                    {isConnected ? "Connected" : existingProvider?.status ?? "Not configured"}
                  </Text>
                </Stack>
              </Stack>
              {isConnected && !activeFlowForSelected && (
                <Button
                  variant="secondary"
                  size="sm"
                  label={"Disconnect " + selectedProviderDef.name}
                  isDisabled={isBusy}
                  onClick={() => setConfirmDisconnect(true)}
                >
                  Disconnect
                </Button>
              )}
            </Stack>

            {(error || existingProvider?.lastError) && (
              <Banner
                status="error"
                title="Provider connection"
                description={error || existingProvider?.lastError || ""}
              />
            )}

            <Divider />

            <Stack gap={4}>
              <Heading level={3}>Credentials & Endpoint</Heading>

              {activeFlowForSelected ? (
                activeFlowForSelected.mode === "deviceCode" ? (
                  <Card variant="muted" padding={3}>
                    <Stack gap={3}>
                      <Stack direction="horizontal" align="center" gap={2} role="status">
                        <StatusDot variant="warning" label="Pending" isPulsing />
                        <Text size="sm">Checking for authorization</Text>
                      </Stack>
                      <Stack direction="horizontal" justify="between" align="center" gap={2}>
                        <Text type="code" weight="semibold" hasTabularNumbers>
                          {activeFlowForSelected.session.userCode}
                        </Text>
                        <Button
                          size="sm"
                          variant="secondary"
                          icon={<Icon icon="copy" size="sm" />}
                          label={
                            copiedCode === activeFlowForSelected.session.userCode
                              ? "Copied"
                              : "Copy code"
                          }
                          onClick={() =>
                            void run(async () => {
                              await navigator.clipboard.writeText(
                                activeFlowForSelected.session.userCode,
                              )
                              setCopiedCode(activeFlowForSelected.session.userCode)
                            })
                          }
                        />
                      </Stack>
                      <Button
                        size="sm"
                        variant="ghost"
                        label="Open Verification Page"
                        icon={<Icon icon="externalLink" size="sm" />}
                        onClick={() =>
                          void run(() =>
                            openUrl(
                              activeFlowForSelected.session.verificationUriComplete ??
                                activeFlowForSelected.session.verificationUri,
                            ),
                          )
                        }
                      >
                        <Text type="code" size="xsm" maxLines={1}>
                          {activeFlowForSelected.session.verificationUri}
                        </Text>
                      </Button>
                      <Button
                        size="sm"
                        variant="secondary"
                        label="Cancel Device Auth"
                        isLoading={isBusy}
                        onClick={() => void run(cancelFlow)}
                      >
                        Cancel
                      </Button>
                    </Stack>
                  </Card>
                ) : (
                  <Banner
                    status="warning"
                    title="Waiting for OAuth callback"
                    description="Finish authorizing in your browser."
                    endContent={
                      <Stack direction="horizontal" gap={2}>
                        <Button
                          size="sm"
                          variant="ghost"
                          label="Open browser"
                          onClick={() =>
                            void run(() => openUrl(activeFlowForSelected.session.authorizeUrl))
                          }
                        />
                        <Button
                          size="sm"
                          variant="secondary"
                          label="Cancel OAuth"
                          isLoading={isBusy}
                          onClick={() => void run(cancelFlow)}
                        />
                      </Stack>
                    }
                  />
                )
              ) : auth ? (
                <form onSubmit={(event) => void connect(event)}>
                  <Stack gap={4}>
                    {hasCredential && (
                      <Stack direction="horizontal" align="center" gap={2}>
                        <StatusDot variant="success" label="Stored" />
                        <Text size="sm">Credentials stored in the system vault</Text>
                        <Text type="supporting" size="xsm" color="secondary">
                          {AUTH_LABELS[existingProvider?.authMode as AuthMethod] ?? "API Key"}
                        </Text>
                      </Stack>
                    )}

                    {options.length > 1 && (
                      <SegmentedControl
                        label="Auth method"
                        size="sm"
                        value={auth}
                        onChange={(value) => {
                          const selected = options.find((option) => option === value)
                          if (selected) {
                            setMethod(selected)
                            setShowApiKey(false)
                          }
                        }}
                      >
                        {options.map((value) => (
                          <SegmentedControlItem key={value} value={value} label={AUTH_LABELS[value]} />
                        ))}
                      </SegmentedControl>
                    )}

                    {auth === "apiKey" && (
                      <Stack direction="horizontal" gap={2} align="end">
                        <div className="min-w-0 flex-1">
                          <TextInput
                            type={showApiKey ? "text" : "password"}
                            placeholder={
                              hasCredential
                                ? "Enter new API key to replace"
                                : "Enter API key"
                            }
                            autoComplete="off"
                            hasSpellCheck={false}
                            size="sm"
                            width="100%"
                            isRequired={!hasCredential}
                            label={"API key for " + selectedProviderDef.name}
                            description="Stored in the OS credential vault."
                            value={apiKey}
                            onChange={setApiKey}
                          />
                        </div>
                        <IconButton
                          size="sm"
                          variant="secondary"
                          label={showApiKey ? "Hide API key" : "Show API key"}
                          onClick={() => setShowApiKey((show) => !show)}
                          icon={<Icon icon={showApiKey ? EyeSlashIcon : EyeIcon} size="sm" />}
                        />
                      </Stack>
                    )}

                    <TextInput
                      type="url"
                      placeholder={selectedProviderDef.baseURL}
                      value={baseURL}
                      onChange={setBaseURL}
                      size="sm"
                      width="100%"
                      controlClassName="font-mono"
                      label="Base URL"
                    />

                    <TextInput
                      value={providerName}
                      onChange={setProviderName}
                      size="sm"
                      width="100%"
                      isRequired
                      label="Provider Name"
                    />

                    <Stack align="start">
                      <Button
                        type="submit"
                        size="sm"
                        variant="primary"
                        label={"Save & Fetch Models for " + selectedProviderDef.name}
                        isLoading={isBusy}
                        icon={<Icon icon="arrowDown" size="sm" />}
                      >
                        Save &amp; Fetch Models
                      </Button>
                    </Stack>
                  </Stack>
                </form>
              ) : (
                <Text size="sm" color="secondary">
                  This provider has no credential setup
                </Text>
              )}
            </Stack>

            {catalog && (
              <>
                <Divider />
                <Stack gap={3}>
                  <Stack direction="horizontal" align="center" justify="between" gap={2} wrap="wrap">
                    <Stack direction="horizontal" align="center" gap={2}>
                      <Heading level={3}>Models</Heading>
                      <Text type="code" size="xsm" color="secondary" hasTabularNumbers>
                        {modelCount}
                      </Text>
                      <Badge
                        variant={isLive ? "success" : "warning"}
                        label={CATALOG_LABELS[catalog.source]}
                      />
                    </Stack>
                    <Button
                      size="sm"
                      variant="ghost"
                      label={"Refresh models for " + selectedProviderDef.name}
                      isLoading={entry?.isLoading ?? false}
                      onClick={() =>
                        void run(async () => {
                          const refreshed = await loadCatalog(selectedProviderDef.id, true)
                          if (refreshed) onModelsImported(selectedProviderDef.id, refreshed)
                        })
                      }
                      icon={<Icon icon="arrowsUpDown" size="sm" />}
                    >
                      Refresh
                    </Button>
                  </Stack>

                  {catalog.warning && <Banner status="warning" title={catalog.warning} />}

                  <List density="compact" edge="flush" hasDividers>
                    {catalog.models.map((model) => (
                      <ListItem
                        key={model.id}
                        itemKey={model.id}
                        label={
                          <Text type="code" size="sm">
                            {model.id}
                          </Text>
                        }
                        endContent={
                          <Stack direction="horizontal" align="center" gap={1}>
                            <Text type="supporting" size="xsm" color="secondary">
                              Use in Chat
                            </Text>
                            <Icon icon="chevronRight" size="xsm" color="secondary" />
                          </Stack>
                        }
                        onClick={() => onUseModelInChat(selectedProviderDef.id, model.id)}
                      />
                    ))}
                  </List>
                </Stack>
              </>
            )}

            {entry?.error && (
              <Banner status="error" title="Could not load models" description={entry.error} />
            )}
          </Stack>
        )}
      </Stack>

      <AlertDialog
        isOpen={confirmDisconnect}
        onOpenChange={setConfirmDisconnect}
        title={"Disconnect " + (selectedProviderDef?.name ?? "provider") + "?"}
        description="This removes stored credentials from the system vault for this provider."
        actionLabel="Disconnect"
        onAction={() => void disconnect()}
        isActionLoading={isBusy}
      />
    </Stack>
  )
}
