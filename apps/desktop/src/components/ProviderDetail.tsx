import { AlertDialog } from "@astryxdesign/core/AlertDialog"
import { Badge } from "@astryxdesign/core/Badge"
import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Card } from "@astryxdesign/core/Card"
import { Collapsible } from "@astryxdesign/core/Collapsible"
import { Heading } from "@astryxdesign/core/Heading"
import { Icon } from "@astryxdesign/core/Icon"
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useRef, useState } from "react"
import { CATALOG_LABELS, type Catalogs } from "../model-catalogs.ts"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { DeviceFlowStartResult, OAuthFlowStartResult, ProviderSummary } from "../types/sidecar.ts"
import { PROVIDER_STATUS } from "./LeftRail.tsx"

export type AuthFlow =
  | { readonly mode: "oauthPkce"; readonly session: OAuthFlowStartResult }
  | { readonly mode: "deviceCode"; readonly session: DeviceFlowStartResult }

const AUTH_LABELS = { apiKey: "API key", oauthPkce: "OAuth 2.0 PKCE", deviceCode: "Device Code" } as const
type AuthMethod = keyof typeof AUTH_LABELS

interface ProviderDetailProps {
  readonly client: SidecarClient
  readonly ipc: SidecarIpcBridge
  readonly provider: ProviderSummary
  readonly entry: Catalogs[string]
  readonly onRefresh: () => Promise<void>
  readonly onCredentialsChanged: () => Promise<void>
  readonly flow: AuthFlow | undefined
  readonly pendingProvider: string | undefined
  readonly onSelectProvider: (id: string) => void
  readonly onFlowStart: (flow: AuthFlow) => void
  readonly onFlowCancel: () => Promise<void>
  readonly authError: string | undefined
}

export function ProviderDetail({
  client, ipc, provider, entry, onRefresh, onCredentialsChanged, flow, pendingProvider, onSelectProvider,
  onFlowStart, onFlowCancel, authError,
}: ProviderDetailProps): React.JSX.Element {
  const [method, setMethod] = useState<AuthMethod>()
  const [baseURL, setBaseURL] = useState("")
  const [showApiKey, setShowApiKey] = useState(false)
  const apiKeyInput = useRef<HTMLInputElement>(null)
  const [confirmDisconnect, setConfirmDisconnect] = useState(false)
  const [isBusy, setIsBusy] = useState(false)
  const [error, setError] = useState<string>()
  const [copiedCode, setCopiedCode] = useState<string>()
  const id = provider.providerId
  const options = provider.supportedAuthModes.filter((mode): mode is AuthMethod => mode !== "none")
  const auth = method ?? options[0]
  const hasCredential = provider.authMode !== "none"
  const { catalog } = entry ?? {}
  const status = PROVIDER_STATUS[provider.status]

  const run = async (operation: () => Promise<void>): Promise<void> => {
    setError(undefined)
    setIsBusy(true)
    try {
      await operation()
    } catch (failure: unknown) {
      setError(failure instanceof Error ? failure.message : "Provider request failed")
    } finally {
      setIsBusy(false)
    }
  }

  const openUrl = async (url: string): Promise<void> => {
    if (!ipc.openExternalUrl) throw new Error("Could not open an external browser")
    await ipc.openExternalUrl(url)
  }

  const connect = async (event: React.FormEvent<HTMLFormElement>): Promise<void> => {
    event.preventDefault()
    const apiKey = apiKeyInput.current?.value.trim() ?? ""
    if (apiKeyInput.current) apiKeyInput.current.value = ""
    setShowApiKey(false)
    const override = baseURL.trim()
    const request = override ? { baseURL: override } : {}
    await run(async () => {
      if (auth === "apiKey") {
        if (!apiKey) throw new Error("Enter an API key")
        await client.connectApiKey(id, { ...request, authMode: "apiKey", apiKey })
        await onCredentialsChanged()
      } else if (auth === "oauthPkce") {
        const session = await client.startOAuthPkce(id, request)
        onFlowStart({ mode: auth, session })
        await openUrl(session.authorizeUrl)
      } else if (auth === "deviceCode") {
        const session = await client.startDeviceAuth(id, request)
        setCopiedCode(undefined)
        onFlowStart({ mode: auth, session })
      }
    })
  }

  return (
    <Stack gap={5}>
      <Stack direction="horizontal" justify="between" align="start" gap={3}>
        <Stack gap={1}>
          <Heading level={2}>{provider.name}</Heading>
          <Text type="code" size="xsm" color="secondary">{id} · {provider.source === "builtin" ? "Built-in" : "Plugin"}</Text>
          <Stack direction="horizontal" align="center" gap={2} data-testid={"provider-status-" + id}>
            <StatusDot {...status} />
            <Text size="sm">{status.label}</Text>
          </Stack>
        </Stack>
        {hasCredential && !flow && (
          <Button variant="secondary" size="sm" label={"Disconnect " + provider.name} isDisabled={isBusy}
            onClick={() => setConfirmDisconnect(true)}>Disconnect</Button>
        )}
      </Stack>
      {(error ?? authError ?? provider.lastError) && (
        <Banner status="error" title="Provider connection" description={error ?? authError ?? provider.lastError ?? ""} />
      )}
      <Stack gap={3} className="border-t border-line pt-4">
        <Heading level={3}>Authentication</Heading>
        {flow ? (
          flow.mode === "deviceCode" ? (
            <Card variant="muted" padding={3} className="border border-line">
              <Stack gap={3}>
                <Stack direction="horizontal" align="center" gap={2} role="status">
                  <StatusDot variant="warning" label="Pending" isPulsing />
                  <Text size="sm">Checking for authorization</Text>
                </Stack>
                <Stack direction="horizontal" justify="between" align="center" gap={2}>
                  <Heading level={3} className="font-mono">{flow.session.userCode}</Heading>
                  <Button size="sm" variant="secondary" icon={<Icon icon="copy" size="sm" />}
                    label={copiedCode === flow.session.userCode ? "Copied" : "Copy code"}
                    onClick={() => void run(async () => {
                      await navigator.clipboard.writeText(flow.session.userCode)
                      setCopiedCode(flow.session.userCode)
                    })} />
                </Stack>
                <Button size="sm" variant="ghost" label="Open Verification Page"
                  icon={<Icon icon="externalLink" size="sm" />}
                  onClick={() => void run(() => openUrl(flow.session.verificationUriComplete ?? flow.session.verificationUri))}>
                  <Text type="code" size="xsm" maxLines={1}>{flow.session.verificationUri}</Text>
                </Button>
                <Button size="sm" variant="secondary" label="Cancel Device Auth" isLoading={isBusy}
                  onClick={() => void run(onFlowCancel)}>Cancel</Button>
              </Stack>
            </Card>
          ) : (
            <Banner status="warning" title="Waiting for OAuth callback"
              description="Finish authorizing in your browser."
              endContent={<Stack direction="horizontal" gap={2}>
                <Button size="sm" variant="ghost" label="Open browser" onClick={() => void run(() => openUrl(flow.session.authorizeUrl))} />
                <Button size="sm" variant="secondary" label="Cancel OAuth" isLoading={isBusy} onClick={() => void run(onFlowCancel)} />
              </Stack>} />
          )
        ) : hasCredential ? (
          <Stack direction="horizontal" align="center" gap={2}>
            <StatusDot variant="success" label="Stored" />
            <Text size="sm">Credentials stored in the system vault</Text>
            <Text type="supporting" size="xsm" color="secondary">{AUTH_LABELS[provider.authMode as AuthMethod]}</Text>
          </Stack>
        ) : pendingProvider ? (
          <Button variant="secondary" size="sm" label={"View pending authorization for " + pendingProvider}
            onClick={() => onSelectProvider(pendingProvider)} />
        ) : auth ? (
          <form onSubmit={(event) => void connect(event)}>
            <Stack gap={3}>
              {options.length > 1 ? (
                <SegmentedControl label="Auth method" size="sm" value={auth}
                  onChange={(value) => {
                    const selected = options.find((option) => option === value)
                    if (selected) {
                      setMethod(selected)
                      setShowApiKey(false)
                    }
                  }}>
                  {options.map((value) => <SegmentedControlItem key={value} value={value} label={AUTH_LABELS[value]} />)}
                </SegmentedControl>
              ) : <Text size="sm">{AUTH_LABELS[auth]}</Text>}
              {auth === "apiKey" && (
                <Stack direction="horizontal" gap={2} align="end">
                  <TextInput
                    ref={apiKeyInput}
                    label={"API key for " + provider.name}
                    type={showApiKey ? "text" : "password"}
                    placeholder="Enter API key"
                    autoComplete="off"
                    hasSpellCheck={false}
                    // shortcut: Astryx types require a value, use its native uncontrolled input until it supports defaultValue.
                    value={undefined as never}
                    size="sm"
                    width="100%"
                    isRequired
                  />
                  <Button size="sm" variant="secondary" label={showApiKey ? "Hide API key" : "Show API key"}
                    onClick={() => setShowApiKey((show) => !show)}>{showApiKey ? "Hide" : "Show"}</Button>
                </Stack>
              )}
              <Text type="supporting" size="xsm" color="secondary">Credentials use the system vault</Text>
              <Collapsible trigger="Advanced" defaultIsOpen={false}>
                <Stack paddingBlock={2}>
                  <TextInput type="url" label={"Base URL for " + provider.name} size="sm" width="100%"
                    placeholder={provider.baseURL ?? "https://api.example.com/v1"} value={baseURL} onChange={setBaseURL} />
                </Stack>
              </Collapsible>
              <Stack align="start">
                <Button type="submit" size="sm" variant="primary" label={"Connect " + provider.name} isLoading={isBusy}>
                  {auth === "apiKey" ? "Connect" : "Connect with " + AUTH_LABELS[auth]}
                </Button>
              </Stack>
            </Stack>
          </form>
        ) : <Text size="sm" color="secondary">This provider has no credential setup</Text>}
      </Stack>

      <Stack gap={2} className="border-t border-line pt-4">
        <Stack direction="horizontal" align="center" justify="between" gap={2}>
          <Heading level={3}>Discovered models</Heading>
          <Button size="sm" variant="secondary" label={"Refresh models for " + provider.name}
            isLoading={entry?.isLoading ?? false} onClick={() => void onRefresh()}>Refresh Models</Button>
        </Stack>
        {catalog && (
          <>
            <Stack direction="horizontal" align="center" gap={2}>
              <Text type="code" size="xsm">{catalog.models.length} models</Text>
              <Badge variant={catalog.source === "remote" ? "success" : "warning"} label={CATALOG_LABELS[catalog.source]} />
            </Stack>
            {catalog.warning && <Banner status="warning" title={catalog.warning} />}
            <Stack as="ul" className="m-0 max-h-44 list-none overflow-y-auto p-0">
              {catalog.models.map((model) => (
                <Stack key={model.id} as="li" className="border-t border-line py-1.5">
                  <Text type="code" size="sm" className="wrap-anywhere">{model.id}</Text>
                </Stack>
              ))}
            </Stack>
          </>
        )}
        {entry?.error && <Banner status="error" title="Could not load models" description={entry.error} />}
      </Stack>

      <AlertDialog
        isOpen={confirmDisconnect}
        onOpenChange={setConfirmDisconnect}
        title={"Disconnect " + provider.name + "?"}
        description="This removes the provider's credentials from the system vault."
        actionLabel="Disconnect"
        onAction={() => void run(async () => {
          await client.disconnectProvider(id)
          setConfirmDisconnect(false)
          await onCredentialsChanged()
        })}
        isActionLoading={isBusy}
      />
    </Stack>
  )
}
