import { AlertDialog } from "@astryxdesign/core/AlertDialog"
import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Card } from "@astryxdesign/core/Card"
import { Divider } from "@astryxdesign/core/Divider"
import { Heading } from "@astryxdesign/core/Heading"
import { Icon } from "@astryxdesign/core/Icon"
import { InputGroup } from "@astryxdesign/core/InputGroup"
import { List, ListItem } from "@astryxdesign/core/List"
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl"
import { Selector } from "@astryxdesign/core/Selector"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useCallback, useEffect, useState } from "react"
import type { ProviderRosterEntry } from "../chat-session.ts"
import { provenanceLabel, type Catalogs, type LoadCatalog } from "../model-catalogs.ts"
import type { AliasValidationResult } from "../provider-aliases.ts"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type {
  AuthMode,
  DeviceFlowStartResult,
  DiscoveredModelCatalog,
  OAuthFlowStartResult,
  ProviderConnectionStatus,
} from "../types/sidecar.ts"
import { EyeIcon, EyeSlashIcon } from "./Icons.tsx"

export type AuthFlow =
  | {
      readonly mode: "oauthPkce"
      readonly session: OAuthFlowStartResult
      readonly priorStatus: ProviderConnectionStatus
      readonly priorAuthMode: AuthMode
    }
  | {
      readonly mode: "deviceCode"
      readonly session: DeviceFlowStartResult
      readonly priorStatus: ProviderConnectionStatus
      readonly priorAuthMode: AuthMode
    }

const AUTH_LABELS = {
  apiKey: "API Key",
  oauthPkce: "OAuth 2.0 PKCE",
  deviceCode: "Device Code",
} as const
type InteractiveAuthMethod = keyof typeof AUTH_LABELS

const BUILTIN_BASE_URLS: Readonly<Record<string, string>> = {
  openai: "https://api.openai.com/v1",
  anthropic: "https://api.anthropic.com/v1",
  google: "https://generativelanguage.googleapis.com/v1beta",
  "openai-compatible": "http://localhost:8080/v1",
  "anthropic-compatible": "http://localhost:8080/v1",
}

function isValidHttpUrl(raw: string): boolean {
  try {
    const parsed = new URL(raw)
    return parsed.protocol === "http:" || parsed.protocol === "https:"
  } catch {
    return false
  }
}

interface SettingsModelsTabProps {
  readonly roster: ReadonlyArray<ProviderRosterEntry>
  readonly hasLoadedProviders: boolean
  readonly selectedProviderId: string | undefined
  readonly onSelectProvider: (providerId: string | undefined) => void
  readonly onCommitAlias: (providerId: string, raw: string) => AliasValidationResult
  readonly client: SidecarClient
  readonly ipc: SidecarIpcBridge
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly clearCatalog: (providerId: string) => void
  readonly reloadProviders: () => Promise<void>
  readonly onModelsImported: (providerId: string, catalog: DiscoveredModelCatalog) => void
  readonly onUseModelInChat: (providerId: string, modelId: string) => void
  readonly isPreview: boolean
  readonly isRuntimeReady: boolean
}

export function SettingsModelsTab({
  roster,
  hasLoadedProviders,
  selectedProviderId,
  onSelectProvider,
  onCommitAlias,
  client,
  ipc,
  catalogs,
  loadCatalog,
  clearCatalog,
  reloadProviders,
  onModelsImported,
  onUseModelInChat,
  isPreview,
  isRuntimeReady,
}: SettingsModelsTabProps): React.JSX.Element {
  const [methodOverride, setMethodOverride] = useState<InteractiveAuthMethod>()
  const [apiKey, setApiKey] = useState("")
  const [baseURL, setBaseURL] = useState("")
  const [providerName, setProviderName] = useState("")
  const [aliasError, setAliasError] = useState<string>()
  const [showApiKey, setShowApiKey] = useState(false)
  const [confirmDisconnect, setConfirmDisconnect] = useState(false)
  const [isBusy, setIsBusy] = useState(false)
  const [error, setError] = useState<string>()
  const [copiedCode, setCopiedCode] = useState<string>()
  const [flow, setFlow] = useState<AuthFlow>()
  const [hasUserSelected, setHasUserSelected] = useState(false)
  const [hasAppliedConnectedDefault, setHasAppliedConnectedDefault] = useState(false)

  useEffect(() => {
    const exists = selectedProviderId && roster.some((item) => item.providerId === selectedProviderId)
    if (!exists && roster.length > 0) {
      const firstConnected = roster.find((item) => item.status === "connected")
      onSelectProvider((firstConnected ?? roster[0])?.providerId)
      if (hasLoadedProviders) setHasAppliedConnectedDefault(true)
      return
    }
    if (hasLoadedProviders && !hasAppliedConnectedDefault && !hasUserSelected && roster.length > 0) {
      const firstConnected = roster.find((item) => item.status === "connected")
      if (firstConnected && firstConnected.providerId !== selectedProviderId) {
        onSelectProvider(firstConnected.providerId)
      }
      setHasAppliedConnectedDefault(true)
    }
  }, [
    hasAppliedConnectedDefault,
    hasLoadedProviders,
    hasUserSelected,
    onSelectProvider,
    roster,
    selectedProviderId,
  ])

  const selectedProvider = roster.find((item) => item.providerId === selectedProviderId)
  const isConnected = selectedProvider?.status === "connected"
  const supportsApiKey = selectedProvider?.supportedAuthModes.includes("apiKey") ?? false
  const options = selectedProvider?.supportedAuthModes ?? []
  const defaultMethod =
    selectedProvider &&
    selectedProvider.authMode !== "none" &&
    options.includes(selectedProvider.authMode)
      ? selectedProvider.authMode
      : options[0]
  const auth = methodOverride && options.includes(methodOverride) ? methodOverride : defaultMethod
  const hasCredential =
    selectedProvider?.authMode !== undefined && selectedProvider.authMode !== "none"

  // PS-02: Reset transient draft & flow state when selected provider changes
  useEffect(() => {
    if (!selectedProvider) return
    setProviderName(selectedProvider.displayName)
    setBaseURL(selectedProvider.baseURL ?? BUILTIN_BASE_URLS[selectedProvider.providerId] ?? "")
    setApiKey("")
    setMethodOverride(undefined)
    setShowApiKey(false)
    setError(undefined)
    setAliasError(undefined)
    setFlow(undefined)
    setCopiedCode(undefined)
    setConfirmDisconnect(false)
  }, [selectedProvider?.providerId])

  useEffect(() => {
    if (!selectedProvider) return
    setProviderName(selectedProvider.displayName)
  }, [selectedProvider?.displayName])

  useEffect(() => {
    if (!flow) return
    let active = true
    let completed = false
    let timer: ReturnType<typeof setTimeout>
    const flowProviderId = flow.session.providerId

    const poll = async (): Promise<void> => {
      if (!active || completed) return
      try {
        if (flow.mode === "deviceCode") {
          if (Date.now() >= flow.session.expiresAt) {
            completed = true
            setFlow(undefined)
            setError("Device authorization expired. Start again to get a new code.")
            await reloadProviders()
            return
          }
          const res = await client.getDeviceStatus(flowProviderId, flow.session.flowId)
          if (!active || completed) return
          if (res.status === "authorized") {
            completed = true
            setFlow(undefined)
            await reloadProviders()
            const catalog = await loadCatalog(flowProviderId, true)
            if (catalog) onModelsImported(flowProviderId, catalog)
            return
          }
          if (res.status !== "pending") {
            completed = true
            setFlow(undefined)
            setError(res.error ?? "Authorization did not complete")
            await reloadProviders()
            return
          }
          timer = setTimeout(
            () => void poll(),
            Math.max(1000, Math.round(res.intervalSec * 1000)),
          )
        } else {
          const res = await client.getOAuthStatus(flowProviderId, flow.session.flowId)
          if (!active || completed) return
          if (res.status === "authorized") {
            completed = true
            setFlow(undefined)
            await reloadProviders()
            const catalog = await loadCatalog(flowProviderId, true)
            if (catalog) onModelsImported(flowProviderId, catalog)
            return
          }
          if (res.status !== "pending") {
            completed = true
            setFlow(undefined)
            setError(res.error ?? "Authorization did not complete")
            await reloadProviders()
            return
          }
          timer = setTimeout(() => void poll(), 400)
        }
      } catch (failure: unknown) {
        if (active && !completed) {
          completed = true
          setFlow(undefined)
          setError(
            failure instanceof Error ? failure.message : "Could not check authorization status",
          )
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
      let parsed: URL
      try {
        parsed = new URL(url)
      } catch {
        throw new Error("Authorization URL is invalid")
      }
      if (parsed.protocol !== "https:") {
        throw new Error("Authorization URL must use https://")
      }
      if (!ipc.openExternalUrl) throw new Error("Could not open an external browser")
      await ipc.openExternalUrl(parsed.toString())
    },
    [ipc],
  )

  const commitAliasDraft = useCallback(
    (providerId: string, raw: string): boolean => {
      const value = raw.trim() === selectedProvider?.canonicalName ? "" : raw
      const result = onCommitAlias(providerId, value)
      if (!result.ok) {
        setAliasError(result.error)
        return false
      }
      setAliasError(undefined)
      return true
    },
    [onCommitAlias, selectedProvider?.canonicalName],
  )

  const connect = useCallback(
    async (event: React.FormEvent<HTMLFormElement>): Promise<void> => {
      event.preventDefault()
      if (!selectedProvider || isBusy || !isRuntimeReady) return
      if (!commitAliasDraft(selectedProvider.providerId, providerName)) return

      const trimmedUrl = baseURL.trim()
      if (trimmedUrl.length > 0 && !isValidHttpUrl(trimmedUrl)) {
        setError("Base URL must be a valid http:// or https:// URL")
        return
      }

      const initialDefault =
        selectedProvider.baseURL ?? BUILTIN_BASE_URLS[selectedProvider.providerId] ?? ""
      const baseChanged = trimmedUrl !== initialDefault
      const request =
        trimmedUrl.length > 0 && (trimmedUrl !== BUILTIN_BASE_URLS[selectedProvider.providerId] || baseChanged)
          ? { baseURL: trimmedUrl }
          : {}
      const trimmedKey = apiKey.trim()

      await run(async () => {
        if (auth === "apiKey") {
          if (!trimmedKey) {
            if (hasCredential && !baseChanged) {
              const catalog = await loadCatalog(selectedProvider.providerId, true)
              if (catalog) onModelsImported(selectedProvider.providerId, catalog)
              return
            }
            throw new Error(
              baseChanged && hasCredential
                ? "Enter an API key for the updated Base URL"
                : "Enter an API key to connect this provider",
            )
          }
          setApiKey("")
          setShowApiKey(false)
          await client.connectApiKey(selectedProvider.providerId, {
            ...request,
            authMode: "apiKey",
            apiKey: trimmedKey,
          })
          await reloadProviders()
          const catalog = await loadCatalog(selectedProvider.providerId, true)
          if (catalog) onModelsImported(selectedProvider.providerId, catalog)
        } else if (auth === "oauthPkce") {
          const session = await client.startOAuthPkce(selectedProvider.providerId, request)
          let parsed: URL
          try {
            parsed = new URL(session.authorizeUrl)
          } catch {
            if (selectedProvider.authMode === "none") {
              await client.disconnectProvider(selectedProvider.providerId)
            }
            await reloadProviders()
            throw new Error("Authorization URL is invalid")
          }
          if (parsed.protocol !== "https:") {
            if (selectedProvider.authMode === "none") {
              await client.disconnectProvider(selectedProvider.providerId)
            }
            await reloadProviders()
            throw new Error("Authorization URL must use https://")
          }
          setFlow({
            mode: "oauthPkce",
            session,
            priorStatus: selectedProvider.status,
            priorAuthMode: selectedProvider.authMode,
          })
          await reloadProviders()
          await openUrl(session.authorizeUrl)
        } else if (auth === "deviceCode") {
          const session = await client.startDeviceAuth(selectedProvider.providerId, request)
          setCopiedCode(undefined)
          setFlow({
            mode: "deviceCode",
            session,
            priorStatus: selectedProvider.status,
            priorAuthMode: selectedProvider.authMode,
          })
          await reloadProviders()
        }
      })
    },
    [
      apiKey,
      auth,
      baseURL,
      client,
      commitAliasDraft,
      hasCredential,
      isBusy,
      isRuntimeReady,
      loadCatalog,
      onModelsImported,
      openUrl,
      providerName,
      reloadProviders,
      run,
      selectedProvider,
    ],
  )

  const disconnect = useCallback(async (): Promise<void> => {
    if (!selectedProvider || !isRuntimeReady) return
    await run(async () => {
      await client.disconnectProvider(selectedProvider.providerId)
      clearCatalog(selectedProvider.providerId)
      await reloadProviders()
    })
    setConfirmDisconnect(false)
  }, [clearCatalog, client, isRuntimeReady, reloadProviders, run, selectedProvider])

  const cancelFlow = useCallback(async (): Promise<void> => {
    if (!flow) return
    const { providerId: id, flowId } = flow.session
    if (flow.mode === "deviceCode") {
      await client.cancelDeviceAuth(id, flowId)
    } else if (flow.priorAuthMode === "none") {
      await client.disconnectProvider(id)
    }
    setFlow(undefined)
    setError(undefined)
    await reloadProviders()
  }, [client, flow, reloadProviders])

  const entry = selectedProvider ? catalogs[selectedProvider.providerId] : undefined
  const catalog = entry?.catalog
  const modelCount = catalog?.models.length ?? 0
  const activeFlowForSelected =
    flow?.session.providerId === selectedProvider?.providerId ? flow : undefined

  const statusDotVariant = (
    status: ProviderConnectionStatus,
  ): "success" | "warning" | "error" | "neutral" =>
    status === "connected"
      ? "success"
      : status === "connecting" || status === "expired"
        ? "warning"
        : status === "error"
          ? "error"
          : "neutral"

  return (
    <Stack
      id="models-tab"
      role="tabpanel"
      aria-label="Models"
      className="min-w-0 flex-1 overflow-y-auto overscroll-contain bg-canvas"
    >
      <Stack padding={6} gap={5} className="w-full max-w-settings-form">
        <Heading level={1}>Models</Heading>

        {isPreview && (
          <Banner
            status="info"
            elevation="none"
            title="Browser preview"
            description="Provider credentials and live model discovery are disabled outside Tauri."
          />
        )}

        <Selector
          label="Provider"
          placeholder="Choose a provider"
          size="sm"
          width="100%"
          {...(selectedProvider ? { value: selectedProvider.providerId } : {})}
          onChange={(nextId) => {
            if (nextId) {
              setHasUserSelected(true)
              onSelectProvider(nextId)
            }
          }}
          options={roster.map((item) => ({
            value: item.providerId,
            label: item.displayName,
            description: `${item.statusLabel} · ${item.modelCount}`,
          }))}
          renderValue={(option) => {
            const item = roster.find((rosterItem) => rosterItem.providerId === option.value)
            if (!item) return option.label ?? option.value
            return (
              <Stack direction="horizontal" align="center" justify="between" gap={2} width="100%">
                <Stack direction="horizontal" align="center" gap={2} className="min-w-0">
                  <StatusDot variant={statusDotVariant(item.status)} label={item.statusLabel} />
                  <Text size="sm" weight="medium">
                    {item.displayName}
                  </Text>
                  <Text type="code" size="xsm" color="secondary">
                    {item.providerId}
                  </Text>
                </Stack>
                <Text type="supporting" size="xsm" color="secondary">
                  {item.statusLabel} · {item.modelCount}
                </Text>
              </Stack>
            )
          }}
          renderOption={(option) => {
            const item = roster.find((rosterItem) => rosterItem.providerId === option.value)
            if (!item) return option.label ?? option.value
            return (
              <Stack
                direction="horizontal"
                align="center"
                justify="between"
                gap={3}
                width="100%"
                data-provider-id={item.providerId}
              >
                <Stack direction="horizontal" align="center" gap={2} className="min-w-0">
                  <StatusDot variant={statusDotVariant(item.status)} label={item.statusLabel} />
                  <Text size="sm" weight="medium">
                    {item.displayName}
                  </Text>
                  <Text type="code" size="xsm" color="secondary">
                    {item.providerId}
                  </Text>
                </Stack>
                <Text type="supporting" size="xsm" color="secondary">
                  {item.statusLabel} · {item.modelCount}
                </Text>
              </Stack>
            )
          }}
        />

        {selectedProvider && (
          <Stack gap={5}>
            <Divider />

            <Stack direction="horizontal" justify="between" align="start" gap={4}>
              <Stack gap={1} className="min-w-0">
                <Heading level={2}>{selectedProvider.displayName}</Heading>
                <Stack direction="horizontal" align="center" gap={2} wrap="wrap">
                  <Text type="code" size="xsm" color="secondary" className="break-all">
                    {selectedProvider.providerId} · {selectedProvider.source}
                  </Text>
                  <StatusDot
                    variant={statusDotVariant(selectedProvider.status)}
                    label={selectedProvider.statusLabel}
                  />
                  <Text size="sm" color="secondary">
                    {selectedProvider.statusLabel}
                  </Text>
                </Stack>
              </Stack>

              {(isConnected || selectedProvider.status === "expired") && !activeFlowForSelected && (
                <Button
                  variant="destructive"
                  size="sm"
                  label={"Disconnect " + selectedProvider.displayName}
                  isDisabled={isBusy || !isRuntimeReady}
                  onClick={() => setConfirmDisconnect(true)}
                >
                  Disconnect
                </Button>
              )}
            </Stack>

            {(error || selectedProvider.lastError) && (
              <Banner
                status="error"
                elevation="none"
                title="Provider connection"
                description={error || selectedProvider.lastError || ""}
              />
            )}

            <Divider />

            <Stack gap={4}>
              <Heading level={3}>Credentials & Endpoint</Heading>

              {activeFlowForSelected && (
                activeFlowForSelected.mode === "deviceCode" ? (
                  <Card variant="muted" padding={3} elevation="none">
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
                        <Text type="code" size="xsm" className="break-all">
                          {activeFlowForSelected.session.verificationUri}
                        </Text>
                      </Button>
                      <Stack align="start">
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
                    </Stack>
                  </Card>
                ) : (
                  <Banner
                    status="warning"
                    elevation="none"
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
              )}

              {auth ? (
                <form onSubmit={(event) => void connect(event)}>
                  <Stack gap={4}>
                    {hasCredential && (
                      <Stack direction="horizontal" align="center" gap={2}>
                        <StatusDot variant="success" label="Stored" />
                        <Text size="sm">Stored in operating system vault</Text>
                        <Text type="supporting" size="xsm" color="secondary">
                          {AUTH_LABELS[selectedProvider.authMode as InteractiveAuthMethod] ??
                            "API Key"}
                        </Text>
                      </Stack>
                    )}

                    {options.length > 1 && (
                      <SegmentedControl
                        label="Auth method"
                        size="sm"
                        value={auth}
                        isDisabled={Boolean(activeFlowForSelected) || !isRuntimeReady}
                        onChange={(value) => {
                          const selected = options.find((option) => option === value)
                          if (selected) {
                            setMethodOverride(selected)
                            setShowApiKey(false)
                          }
                        }}
                      >
                        {options.map((value) => (
                          <SegmentedControlItem
                            key={value}
                            value={value}
                            label={AUTH_LABELS[value]}
                          />
                        ))}
                      </SegmentedControl>
                    )}

                    <TextInput
                      label="Provider Name"
                      placeholder={selectedProvider.canonicalName}
                      value={providerName}
                      onChange={(val) => {
                        setProviderName(val)
                        if (aliasError) setAliasError(undefined)
                      }}
                      onBlur={(event) => {
                        const target = event?.currentTarget as HTMLInputElement | undefined
                        commitAliasDraft(
                          selectedProvider.providerId,
                          target?.value ?? providerName,
                        )
                      }}
                      {...(aliasError ? { status: { type: "error" as const, message: aliasError } } : {})}
                      isDisabled={Boolean(activeFlowForSelected)}
                      size="sm"
                      width="100%"
                    />

                    <TextInput
                      type="url"
                      placeholder={BUILTIN_BASE_URLS[selectedProvider.providerId] ?? "https://"}
                      value={baseURL}
                      onChange={setBaseURL}
                      size="sm"
                      width="100%"
                      isDisabled={Boolean(activeFlowForSelected) || !isRuntimeReady}
                      controlClassName="font-mono"
                      label="Base URL"
                    />

                    {supportsApiKey && (
                      <InputGroup
                        size="sm"
                        label={"API key for " + selectedProvider.canonicalName}
                        description="Saved directly to the operating system keychain"
                        isDisabled={Boolean(activeFlowForSelected) || !isRuntimeReady}
                      >
                        <TextInput
                          type={showApiKey ? "text" : "password"}
                          placeholder={
                            auth !== "apiKey"
                              ? "Optional when using browser or device login"
                              : hasCredential
                                ? "Enter new API key to replace"
                                : "Enter API key"
                          }
                          autoComplete="off"
                          hasSpellCheck={false}
                          size="sm"
                          width="100%"
                          isLabelHidden
                          label="Secret value"
                          value={apiKey}
                          onChange={setApiKey}
                        />
                        <Button
                          size="sm"
                          variant="secondary"
                          isIconOnly
                          label={showApiKey ? "Hide API key" : "Show API key"}
                          onClick={() => setShowApiKey((show) => !show)}
                          icon={<Icon icon={showApiKey ? EyeSlashIcon : EyeIcon} size="sm" />}
                        />
                      </InputGroup>
                    )}

                    <Stack align="start">
                      <Button
                        type="submit"
                        size="sm"
                        variant="primary"
                        label={"Save & Fetch Models for " + selectedProvider.displayName}
                        isLoading={isBusy}
                        isDisabled={Boolean(activeFlowForSelected) || !isRuntimeReady}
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

            {isConnected && catalog && (
              <>
                <Divider />
                <Stack gap={3}>
                  <Stack direction="horizontal" align="center" justify="between" gap={2} wrap="wrap">
                    <Stack direction="horizontal" align="center" gap={2}>
                      <Heading level={3}>Models</Heading>
                      <Text type="code" size="xsm" color="secondary" hasTabularNumbers>
                        {modelCount}
                      </Text>
                      <Text type="supporting" size="xsm" color="secondary">
                        {provenanceLabel(catalog.source)}
                      </Text>
                    </Stack>
                    <Button
                      size="sm"
                      variant="ghost"
                      label={"Refresh models for " + selectedProvider.displayName}
                      isLoading={entry?.isLoading ?? false}
                      isDisabled={!isRuntimeReady}
                      onClick={() =>
                        void run(async () => {
                          const refreshed = await loadCatalog(selectedProvider.providerId, true)
                          if (refreshed) onModelsImported(selectedProvider.providerId, refreshed)
                        })
                      }
                      icon={<Icon icon="arrowsUpDown" size="sm" />}
                    >
                      Refresh
                    </Button>
                  </Stack>

                  {catalog.warning && (
                    <Banner status="warning" elevation="none" title={catalog.warning} />
                  )}

                  {catalog.models.length === 0 ? (
                    <Text size="sm" color="secondary">
                      No models were returned for this provider.
                    </Text>
                  ) : (
                    <List density="compact" edge="flush" hasDividers>
                      {catalog.models.map((model) => (
                        <ListItem
                          key={model.id}
                          itemKey={model.id}
                          label={
                            <Text type="code" size="sm" className="break-all">
                              {model.id}
                            </Text>
                          }
                          endContent={
                            <Button
                              size="sm"
                              variant="ghost"
                              label={"Use " + model.id + " in Chat"}
                              endContent={<Icon icon="chevronRight" size="xsm" />}
                              onClick={() =>
                                onUseModelInChat(selectedProvider.providerId, model.id)
                              }
                            >
                              Use in Chat
                            </Button>
                          }
                        />
                      ))}
                    </List>
                  )}
                </Stack>
              </>
            )}

            {entry?.error && (
              <Banner
                status="error"
                elevation="none"
                title="Could not load models"
                description={entry.error}
              />
            )}
          </Stack>
        )}
      </Stack>

      <AlertDialog
        isOpen={confirmDisconnect}
        onOpenChange={setConfirmDisconnect}
        actionVariant="destructive"
        title={"Disconnect " + (selectedProvider?.displayName ?? "provider") + "?"}
        description="This removes stored credentials from the system vault for this provider."
        actionLabel="Disconnect"
        onAction={() => void disconnect()}
        isActionLoading={isBusy}
      />
    </Stack>
  )
}
