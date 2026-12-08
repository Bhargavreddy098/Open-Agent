import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog"
import { List, ListItem } from "@astryxdesign/core/List"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Tab, TabList } from "@astryxdesign/core/TabList"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useState } from "react"
import type { Catalogs, LoadCatalog } from "../model-catalogs.ts"
import { SidecarHttpError, type SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { ProviderSummary } from "../types/sidecar.ts"
import { PROVIDER_STATUS } from "./LeftRail.tsx"
import { PluginsPanel } from "./PluginsPanel.tsx"
import { ProviderDetail, type AuthFlow } from "./ProviderDetail.tsx"

interface ProvidersWorkbenchProps {
  readonly client: SidecarClient
  readonly ipc: SidecarIpcBridge
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly providerError: string | null
  readonly isReady: boolean
  readonly reloadProviders: () => Promise<void>
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly clearCatalog: (providerId: string) => void
  readonly isOpen: boolean
  readonly onClose: () => void
  readonly initialProviderId: string | undefined
}

export function ProvidersWorkbench({
  client, ipc, providers, providerError, isReady, reloadProviders, catalogs, loadCatalog, clearCatalog,
  isOpen, onClose, initialProviderId,
}: ProvidersWorkbenchProps): React.JSX.Element {
  const [tab, setTab] = useState("providers")
  const [selectedId, setSelectedId] = useState<string>()
  const [flow, setFlow] = useState<AuthFlow>()
  const [authError, setAuthError] = useState<{ providerId: string; message: string }>()
  const selected = providers.find((provider) => provider.providerId === selectedId) ?? providers[0]
  const providerId = selected?.providerId

  useEffect(() => {
    if (isOpen && initialProviderId) {
      setSelectedId(initialProviderId)
      setTab("providers")
    }
  }, [isOpen, initialProviderId])

  useEffect(() => {
    if (isOpen && isReady && tab === "providers" && providerId && !catalogs[providerId]) {
      void loadCatalog(providerId)
    }
  }, [isOpen, isReady, tab, providerId, catalogs, loadCatalog])

  useEffect(() => {
    if (!flow || !isReady) return
    const { providerId: id, flowId } = flow.session
    let active = true
    let timer: ReturnType<typeof setTimeout>
    const poll = async (): Promise<void> => {
      try {
        const result = flow.mode === "oauthPkce"
          ? await client.getOAuthStatus(id, flowId)
          : await client.getDeviceStatus(id, flowId)
        if (!active) return
        if (result.status === "pending") {
          setAuthError(undefined)
          timer = setTimeout(() => void poll(), "intervalSec" in result
            ? Math.max(50, result.intervalSec * 1000)
            : 500)
          return
        }
        if (result.status === "authorized") clearCatalog(id)
        if (result.status === "failed" || result.status === "expired") {
          setAuthError({ providerId: id, message: result.error ?? "Authorization " + result.status })
        }
        setFlow(undefined)
        await reloadProviders()
      } catch (error: unknown) {
        if (active) {
          setAuthError({ providerId: id, message: error instanceof Error ? error.message : "Could not check authorization" })
          if (error instanceof SidecarHttpError && error.status === 404) {
            setFlow(undefined)
            await reloadProviders()
          } else {
            timer = setTimeout(() => void poll(), 2000)
          }
        }
      }
    }
    timer = setTimeout(() => void poll(), flow.mode === "deviceCode"
      ? Math.max(50, flow.session.intervalSec * 1000)
      : 0)
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [client, flow, isReady, reloadProviders, clearCatalog])

  const cancelFlow = async (): Promise<void> => {
    if (!flow) return
    const { providerId: id, flowId } = flow.session
    if (flow.mode === "deviceCode") await client.cancelDeviceAuth(id, flowId)
    else await client.disconnectProvider(id)
    setFlow(undefined)
    setAuthError(undefined)
    await reloadProviders()
  }

  return (
    <Dialog width="min(800px, 94vw)" maxHeight="88dvh" padding={0} isOpen={isOpen}
      onOpenChange={(open) => { if (!open) onClose() }}>
      <Stack data-testid="providers-workbench" className="h-[min(580px,87dvh)] overflow-hidden">
        <Stack paddingInline={4} className="shrink-0 border-b border-line">
          <DialogHeader title="Providers & Plugins" onOpenChange={onClose} />
          <TabList value={tab} onChange={setTab} role="tablist" size="sm" aria-label="Provider settings">
            <Tab value="providers" label="Providers" panelId="providers-tab" />
            <Tab value="plugins" label="Plugins" panelId="plugins-tab" />
          </TabList>
        </Stack>
        {!isReady && (
          <Stack padding={3} className="shrink-0">
            <Banner status="warning" title={ipc.isBrowserPreview ? "Open the desktop app to manage providers" : "The sidecar is unavailable"} />
          </Stack>
        )}
        {providerError && isReady && (
          <Stack padding={3} className="shrink-0">
            <Banner status="error" title="Could not load providers" description={providerError}
              endContent={<Button size="sm" variant="secondary" label="Retry" onClick={() => void reloadProviders()} />} />
          </Stack>
        )}
        {tab === "providers" ? (
          <Stack id="providers-tab" role="tabpanel" aria-label="Providers" direction="horizontal"
            className="min-h-0 flex-1">
            <Stack as="nav" aria-label="Provider list" padding={2}
              className="w-settings shrink-0 overflow-y-auto border-r border-line bg-pane">
              <List density="compact" edge="flush">
                {providers.map((provider) => (
                  <ListItem key={provider.providerId} itemKey={provider.providerId} label={provider.name}
                    isSelected={providerId === provider.providerId}
                    onClick={() => setSelectedId(provider.providerId)}
                    startContent={<StatusDot {...PROVIDER_STATUS[provider.status]} />}
                  />
                ))}
              </List>
            </Stack>
            <Stack padding={5} className="min-w-0 flex-1 overflow-y-auto overscroll-contain">
              {selected && isReady ? (
                <ProviderDetail
                  key={selected.providerId}
                  client={client}
                  ipc={ipc}
                  provider={selected}
                  entry={catalogs[selected.providerId]}
                  onRefresh={async () => {
                    await loadCatalog(selected.providerId, true)
                  }}
                  onCredentialsChanged={async () => {
                    clearCatalog(selected.providerId)
                    await reloadProviders()
                  }}
                  flow={flow?.session.providerId === selected.providerId ? flow : undefined}
                  pendingProvider={flow && flow.session.providerId !== selected.providerId ? flow.session.providerId : undefined}
                  onSelectProvider={setSelectedId}
                  onFlowStart={(next) => {
                    setAuthError(undefined)
                    setFlow(next)
                    void reloadProviders()
                  }}
                  onFlowCancel={cancelFlow}
                  authError={authError?.providerId === selected.providerId ? authError.message : undefined}
                />
              ) : isReady && !providerError ? (
                <Text size="sm" color="secondary">No providers loaded</Text>
              ) : null}
            </Stack>
          </Stack>
        ) : (
          <PluginsPanel client={client} isReady={isReady}
            onRegistryChange={(id?: string) => {
              if (id) clearCatalog(id)
              return reloadProviders()
            }} />
        )}
      </Stack>
    </Dialog>
  )
}
