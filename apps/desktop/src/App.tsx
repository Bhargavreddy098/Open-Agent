import { Stack } from "@astryxdesign/core/Stack"
import { useEffect, useMemo, useRef, useState } from "react"
import {
  ChatPanel,
  resolveEffectiveChatTarget,
  useChatSession,
  type ChatModelSelection,
} from "./features/chat/index.ts"
import { SettingsDialog, type PanelId } from "./features/settings/index.ts"
import {
  buildProviderRoster,
  useModelCatalogs,
  useProviderAliases,
  useProviderConnections,
} from "./features/providers/index.ts"
import { ErrorBoundary, Sidebar } from "./components/index.ts"
import { isMacPlatform } from "./platform/index.ts"
import {
  createSidecarClient,
  createTauriIpcBridge,
  type SidecarIpcBridge,
} from "./transport/index.ts"
import type { SidecarStatus } from "./contracts/index.ts"

export type Surface = "chat" | "settings"
export type { PanelId, ChatModelSelection }

export interface AppProps {
  ipc?: SidecarIpcBridge
  fetchImpl?: typeof globalThis.fetch
  defaultProvidersOpen?: boolean
}

export const App = ({
  ipc,
  fetchImpl,
  defaultProvidersOpen = false,
}: AppProps) => {
  const [surface, setSurface] = useState<Surface>(defaultProvidersOpen ? "settings" : "chat")
  const [settingsPanel, setSettingsPanel] = useState<PanelId>("models")
  const [isSidebarCollapsed, setIsSidebarCollapsed] = useState(false)
  const [selection, setSelection] = useState<ChatModelSelection | undefined>()
  const [status, setStatus] = useState<SidecarStatus>({ state: "starting", restartCount: 0 })
  const [restartError, setRestartError] = useState<string>()
  const [isRestarting, setIsRestarting] = useState(false)
  const [restartVersion, setRestartVersion] = useState(0)

  const ipcBridge = useMemo(() => ipc ?? createTauriIpcBridge(), [ipc])
  const client = useMemo(
    () =>
      createSidecarClient({
        ipc: ipcBridge,
        ...(fetchImpl ? { fetchImpl } : {}),
      }),
    [ipcBridge, fetchImpl],
  )

  const { catalogs, loadCatalog, clearAllCatalogs } = useModelCatalogs(client)
  const { aliases, persistenceWarning, commitAlias, clearPersistenceWarning } = useProviderAliases()
  const controls = useProviderConnections(client, clearAllCatalogs)
  const session = useChatSession({ client: () => client })

  const isRestartingRef = useRef(false)
  const prevSurfaceRef = useRef<Surface>(surface)

  const isPreview = ipcBridge.isBrowserPreview === true
  const isRuntimeReady = !isPreview && status.state === "running" && !isRestarting
  const { providers, providerLoadStatus, reloadProviders } = controls
  const hasLoadedProviders = providerLoadStatus === "success"
  const providerLoadError =
    providerLoadStatus === "error"
      ? "Check provider management and secure storage."
      : undefined

  useEffect(() => {
    const wasSettings = prevSurfaceRef.current === "settings"
    prevSurfaceRef.current = surface

    if (wasSettings && surface === "chat") {
      const target =
        document.querySelector<HTMLButtonElement>('[data-settings-trigger="true"]') ??
        document.querySelector<HTMLTextAreaElement>("main textarea")
      target?.focus()
    }
  }, [surface])

  useEffect(() => {
    if (isPreview || isRestarting) return

    let stopped = false
    let timer: ReturnType<typeof setTimeout> | undefined

    const fetchSidecarStatus = async () => {
      try {
        const next = await ipcBridge.getSidecarStatus()
        if (!stopped) setStatus(next)
      } catch (err) {
        if (!stopped) {
          setStatus({
            state: "error",
            restartCount: 0,
            lastError: err instanceof Error ? err.message : "Could not read sidecar status",
          })
        }
      } finally {
        if (!stopped) {
          timer = setTimeout(() => void fetchSidecarStatus(), 2000)
        }
      }
    }

    void fetchSidecarStatus()

    return () => {
      stopped = true
      if (timer !== undefined) clearTimeout(timer)
    }
  }, [ipcBridge, isPreview, isRestarting])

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

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return

      const modifier = isMacPlatform() ? event.metaKey : event.ctrlKey
      if (modifier && event.key === ",") {
        event.preventDefault()
        setSurface((prev) => (prev === "chat" ? "settings" : "chat"))
        return
      }

      if (event.key === "Escape" && surface === "settings") {
        const hasOpenModal = Array.from(
          document.querySelectorAll('dialog, [role="alertdialog"], [role="dialog"]'),
        ).some((element) =>
          element instanceof HTMLDialogElement
            ? element.open
            : !element.hasAttribute("hidden") && element.getAttribute("aria-hidden") !== "true",
        )
        if (hasOpenModal) return
        event.preventDefault()
        setSurface("chat")
      }
    }

    window.addEventListener("keydown", handleKeyDown)
    return () => window.removeEventListener("keydown", handleKeyDown)
  }, [surface])

  const brandsByConnectionId = new Map(
    controls.connections.map((connection) => [connection.id, connection.providerId]),
  )

  const roster = buildProviderRoster(providers, catalogs, aliases).map((entry) => ({
    ...entry,
    brandId: brandsByConnectionId.get(entry.providerId),
  }))

  const effectiveTarget =
    controls.busy || status.state !== "running"
      ? undefined
      : resolveEffectiveChatTarget(roster, selection, catalogs)

  const handleNewChat = () => {
    session.reset()
    setSurface("chat")
  }

  const handleOpenSettings = () => {
    setSurface("settings")
  }

  const handleCloseSettings = () => {
    setSurface("chat")
  }

  const handleToggleSidebar = () => {
    setIsSidebarCollapsed((prev) => !prev)
  }

  const handleSelectModel = (providerId: string, modelId: string) => {
    setSelection({ provider: providerId, model: modelId })
  }

  const handleUseModelInChat = (providerId: string, modelId: string) => {
    setSelection({ provider: providerId, model: modelId })
    setSurface("chat")
  }

  const handleOpenModelSettings = () => {
    setSettingsPanel("models")
    setSurface("settings")
  }

  const handleOpenSidecarSettings = () => {
    setSettingsPanel("sidecar")
    setSurface("settings")
  }

  const handleRetryProviders = () => {
    void reloadProviders()
  }

  const handleRestartSidecar = async () => {
    if (isPreview || isRestartingRef.current) return

    isRestartingRef.current = true
    setIsRestarting(true)
    setRestartError(undefined)
    session.stop("restart")

    try {
      await ipcBridge.restartSidecar()
      client.clearCachedConnection()
      clearAllCatalogs()
      setRestartVersion((prev) => prev + 1)
    } catch (err) {
      setRestartError(err instanceof Error ? err.message : "Could not restart the sidecar")
    } finally {
      isRestartingRef.current = false
      setIsRestarting(false)
    }
  }

  return (
    <ErrorBoundary>
      <Stack
        direction="horizontal"
        width="100%"
        height="100dvh"
        className="oa-workbench overflow-hidden bg-window text-ink"
      >
        <Sidebar
          onNewChat={handleNewChat}
          onSettings={handleOpenSettings}
          isCollapsed={isSidebarCollapsed}
          onToggleCollapsed={handleToggleSidebar}
        />

        <Stack
          as="main"
          aria-label="Chat"
          className="oa-chat-main my-panel-inset mr-panel-inset rounded-panel min-h-0 min-w-0 flex-1 overflow-hidden border border-line bg-panel"
        >
          <ChatPanel
            session={session}
            target={effectiveTarget}
            roster={roster}
            catalogs={catalogs}
            loadCatalog={loadCatalog}
            providerLoadStatus={providerLoadStatus}
            providerLoadError={providerLoadError}
            onRetryProviders={handleRetryProviders}
            onSelectModel={handleSelectModel}
            onOpenModelSettings={handleOpenModelSettings}
            onOpenSidecarSettings={handleOpenSidecarSettings}
            ipc={ipcBridge}
            isPreview={isPreview}
            isRuntimeReady={isRuntimeReady}
            sidecarStatus={status}
            isRestarting={isRestarting}
          />
        </Stack>
      </Stack>

      <SettingsDialog
        isOpen={surface === "settings"}
        onClose={handleCloseSettings}
        activePanel={settingsPanel}
        onActivePanelChange={setSettingsPanel}
        runtime={{
          roster,
          controls,
          hasLoadedProviders,
          providerLoadStatus,
          providerLoadError,
          onRetryProviders: handleRetryProviders,
          onCommitAlias: commitAlias,
          aliasPersistenceWarning: persistenceWarning,
          onDismissAliasPersistenceWarning: clearPersistenceWarning,
          catalogs,
          loadCatalog,
          onUseModelInChat: handleUseModelInChat,
          sidecarStatus: status,
          isPreview,
          isRestarting,
          restartError,
          onRestartSidecar: handleRestartSidecar,
        }}
      />
    </ErrorBoundary>
  )
}
