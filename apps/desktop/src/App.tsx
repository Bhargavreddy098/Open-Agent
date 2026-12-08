import { Stack } from "@astryxdesign/core/Stack"
import { useCallback, useEffect, useMemo, useState } from "react"
import { ChatPanel } from "./components/ChatPanel.tsx"
import { ErrorBoundary } from "./components/ErrorBoundary.tsx"
import { SettingsView } from "./components/SettingsView.tsx"
import { Sidebar } from "./components/Sidebar.tsx"
import { useModelCatalogs } from "./model-catalogs.ts"
import { createSidecarClient } from "./transport/sidecar-client.ts"
import { createTauriIpcBridge, type SidecarIpcBridge } from "./transport/tauri-ipc.ts"
import type { DiscoveredModelCatalog, ProviderSummary, SidecarStatus } from "./types/sidecar.ts"

export interface AppProps {
  readonly ipc?: SidecarIpcBridge
  readonly fetchImpl?: typeof globalThis.fetch
  readonly defaultProvidersOpen?: boolean
}

export interface ChatModelSelection {
  readonly provider: string
  readonly model: string
}

export function App({ ipc, fetchImpl, defaultProvidersOpen = false }: AppProps): React.JSX.Element {
  const [providers, setProviders] = useState<ReadonlyArray<ProviderSummary>>([])
  const [isRailOpen, setIsRailOpen] = useState(true)
  const [chatReset, setChatReset] = useState(0)
  const [chatSelection, setChatSelection] = useState<ChatModelSelection | undefined>()
  const [status, setStatus] = useState<SidecarStatus>({ state: "starting", restartCount: 0 })
  const [restartError, setRestartError] = useState<string>()
  const [isRestarting, setIsRestarting] = useState(false)
  const [restartVersion, setRestartVersion] = useState(0)
  const [isSettingsOpen, setIsSettingsOpen] = useState(defaultProvidersOpen)

  const ipcBridge = useMemo(() => ipc ?? createTauriIpcBridge(), [ipc])
  const client = useMemo(
    () =>
      createSidecarClient({
        ipc: ipcBridge,
        ...(fetchImpl ? { fetchImpl } : {}),
      }),
    [ipcBridge, fetchImpl],
  )
  const { catalogs, loadCatalog, clearCatalog } = useModelCatalogs(client)
  const isPreview = ipcBridge.isBrowserPreview === true

  useEffect(() => {
    if (isPreview || isRestarting) return
    let stopped = false
    let timer: ReturnType<typeof setTimeout>
    const poll = async (): Promise<void> => {
      try {
        const next = await ipcBridge.getSidecarStatus()
        if (!stopped) setStatus(next)
      } catch (error: unknown) {
        if (!stopped) {
          setStatus({
            state: "error",
            restartCount: 0,
            lastError: error instanceof Error ? error.message : "Could not read sidecar status",
          })
        }
      } finally {
        if (!stopped) timer = setTimeout(() => void poll(), 2000)
      }
    }
    void poll()
    return () => {
      stopped = true
      clearTimeout(timer)
    }
  }, [ipcBridge, isPreview, isRestarting])

  const reloadProviders = useCallback(
    async (isCurrent: () => boolean = () => true): Promise<void> => {
      try {
        const next = await client.listProviders()
        if (isCurrent()) {
          setProviders(next)
        }
      } catch (error: unknown) {
        void error
      }
    },
    [client],
  )

  useEffect(() => {
    if (isPreview || status.state !== "running") return
    let current = true
    void reloadProviders(() => current)
    return () => {
      current = false
    }
  }, [isPreview, status.state, restartVersion, reloadProviders])

  useEffect(() => {
    if (status.state !== "running" || isRestarting || isPreview) return
    for (const provider of providers) {
      if (provider.status === "connected" && !catalogs[provider.providerId]) {
        void loadCatalog(provider.providerId)
      }
    }
  }, [providers, catalogs, loadCatalog, status.state, isRestarting, isPreview])

  const handleModelsImported = useCallback(
    (providerId: string, catalog: DiscoveredModelCatalog): void => {
      const firstModel = catalog.models[0]?.id
      if (!firstModel) return
      setChatSelection((previous) => previous ?? { provider: providerId, model: firstModel })
    },
    [],
  )

  const handleUseModelInChat = useCallback((providerId: string, modelId: string): void => {
    setChatSelection({ provider: providerId, model: modelId })
    setIsSettingsOpen(false)
  }, [])

  const restartSidecar = async (): Promise<void> => {
    setIsRestarting(true)
    setRestartError(undefined)
    try {
      await ipcBridge.restartSidecar()
      client.clearCachedConnection()
      for (const provider of providers) clearCatalog(provider.providerId)
      setRestartVersion((version) => version + 1)
    } catch (error: unknown) {
      setRestartError(error instanceof Error ? error.message : "Could not restart the sidecar")
    } finally {
      setIsRestarting(false)
    }
  }

  useEffect(() => {
    const isMac =
      typeof navigator !== "undefined" && navigator.platform.toUpperCase().indexOf("MAC") >= 0
    const onKeyDown = (event: KeyboardEvent): void => {
      const modifier = isMac ? event.metaKey : event.ctrlKey
      if (modifier && event.key === ",") {
        event.preventDefault()
        setIsSettingsOpen((open) => !open)
      } else if (event.key === "Escape" && isSettingsOpen) {
        event.preventDefault()
        setIsSettingsOpen(false)
      }
    }
    window.addEventListener("keydown", onKeyDown)
    return () => window.removeEventListener("keydown", onKeyDown)
  }, [isSettingsOpen])

  return (
    <ErrorBoundary>
      {isSettingsOpen ? (
        <SettingsView
          client={client}
          ipc={ipcBridge}
          providers={providers}
          catalogs={catalogs}
          loadCatalog={loadCatalog}
          clearCatalog={clearCatalog}
          reloadProviders={reloadProviders}
          onModelsImported={handleModelsImported}
          onUseModelInChat={handleUseModelInChat}
          sidecarStatus={status}
          isPreview={isPreview}
          isRestarting={isRestarting}
          restartError={restartError}
          onRestartSidecar={restartSidecar}
          onClose={() => setIsSettingsOpen(false)}
        />
      ) : (
        <Stack
          direction="horizontal"
          width="100%"
          height="100dvh"
          className="overflow-hidden bg-canvas text-ink"
        >
          {isRailOpen && (
            <Sidebar
              onNewChat={() => setChatReset((version) => version + 1)}
              onSettings={() => setIsSettingsOpen(true)}
              sidecarStatus={status}
              isPreview={isPreview}
              isRestarting={isRestarting}
            />
          )}
          <ChatPanel
            client={client}
            ipc={ipcBridge}
            providers={providers}
            catalogs={catalogs}
            loadCatalog={loadCatalog}
            selection={chatSelection}
            onSelectModel={(nextProvider, nextModel) =>
              setChatSelection({ provider: nextProvider, model: nextModel })
            }
            isWorkbenchOpen={false}
            isRailOpen={isRailOpen}
            onToggleRail={() => setIsRailOpen((open) => !open)}
            onOpenProviders={() => setIsSettingsOpen(true)}
            resetVersion={chatReset}
            isReady={!isPreview && status.state === "running" && !isRestarting}
          />
        </Stack>
      )}
    </ErrorBoundary>
  )
}
