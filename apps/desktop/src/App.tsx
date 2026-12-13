import { Stack } from "@astryxdesign/core/Stack"
import { useCallback, useEffect, useMemo, useRef, useState } from "react"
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
  useProviderConnections,
  useProviderAliases,
} from "./features/providers/index.ts"
import { ErrorBoundary, Sidebar } from "./components/index.ts"
import { isMacPlatform } from "./platform/index.ts"
import { createSidecarClient, createTauriIpcBridge, type SidecarIpcBridge } from "./transport/index.ts"
import type {
  SidecarStatus,
} from "./contracts/index.ts"

export type Surface = "chat" | "settings"
export type { PanelId, ChatModelSelection }

export interface AppProps {
  readonly ipc?: SidecarIpcBridge
  readonly fetchImpl?: typeof globalThis.fetch
  readonly defaultProvidersOpen?: boolean
}

export function App({ ipc, fetchImpl, defaultProvidersOpen = false }: AppProps): React.JSX.Element {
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
  const session = useChatSession({ client: () => client })
  const isRestartingRef = useRef(false)
  const prevSurfaceRef = useRef<Surface>(surface)
  const isPreview = ipcBridge.isBrowserPreview === true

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

  const controls = useProviderConnections(client, clearAllCatalogs)
  const { providers, providerLoadStatus, reloadProviders } = controls
  const hasLoadedProviders = providerLoadStatus === "success"
  const providerLoadError = providerLoadStatus === "error" ? "Check provider management and secure storage." : undefined

  useEffect(() => {
    if (!selection || !hasLoadedProviders) return
    const entry = catalogs[selection.provider]
    if (!providers.some(p => p.providerId === selection.provider) ||
      (entry?.catalog && !entry.catalog.models.some(m => m.id === selection.model))) setSelection(undefined)
  }, [selection, hasLoadedProviders, providers, catalogs])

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

  const roster = useMemo(
    () => {
      // Routing identity is a connection ID. Resolve the brand from its actual
      // provider, never by guessing from the user-editable display name.
      const brands = new Map(controls.connections.map(c => [c.id, c.providerId]))
      return buildProviderRoster(providers, catalogs, aliases).map(entry => ({
        ...entry, brandId: brands.get(entry.providerId),
      }))
    },
    [providers, catalogs, aliases, controls.connections],
  )

  const effectiveTarget = useMemo(
    () => controls.busy || status.state !== "running" ? undefined : resolveEffectiveChatTarget(roster, selection, catalogs),
    [roster, selection, catalogs, controls.busy, status.state],
  )

  const handleUseModelInChat = useCallback((providerId: string, modelId: string): void => {
    setSelection({ provider: providerId, model: modelId })
    setSurface("chat")
  }, [])

  const openModelSettings = useCallback((): void => {
    setSettingsPanel("models")
    setSurface("settings")
  }, [])

  const openSidecarSettings = useCallback((): void => {
    setSettingsPanel("sidecar")
    setSurface("settings")
  }, [])

  const restartSidecar = async (): Promise<void> => {
    if (isPreview || isRestartingRef.current) return
    isRestartingRef.current = true
    setIsRestarting(true)
    setRestartError(undefined)
    session.stop("restart")
    try {
      await ipcBridge.restartSidecar()
      client.clearCachedConnection()
      clearAllCatalogs()
      setRestartVersion((version) => version + 1)
    } catch (error: unknown) {
      setRestartError(error instanceof Error ? error.message : "Could not restart the sidecar")
    } finally {
      isRestartingRef.current = false
      setIsRestarting(false)
    }
  }

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return
      const modifier = isMacPlatform() ? event.metaKey : event.ctrlKey
      if (modifier && event.key === ",") {
        event.preventDefault()
        setSurface((current) => (current === "chat" ? "settings" : "chat"))
      } else if (event.key === "Escape" && surface === "settings") {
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
    window.addEventListener("keydown", onKeyDown)
    return () => window.removeEventListener("keydown", onKeyDown)
  }, [surface])

  return (
    <ErrorBoundary>
      <Stack
        direction="horizontal"
        width="100%"
        height="100dvh"
        className="oa-workbench overflow-hidden bg-window text-ink"
      >
        <Sidebar
          onNewChat={() => {
            session.reset()
            setSurface("chat")
          }}
          onSettings={() => setSurface("settings")}
          isCollapsed={isSidebarCollapsed}
          onToggleCollapsed={() => setIsSidebarCollapsed((collapsed) => !collapsed)}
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
            onRetryProviders={() => void reloadProviders()}
            onSelectModel={(nextProvider, nextModel) =>
              setSelection({ provider: nextProvider, model: nextModel })
            }
            onOpenModelSettings={openModelSettings}
            onOpenSidecarSettings={openSidecarSettings}
            ipc={ipcBridge}
            isPreview={isPreview}
            isRuntimeReady={!isPreview && status.state === "running" && !isRestarting}
            sidecarStatus={status}
            isRestarting={isRestarting}
          />
        </Stack>
      </Stack>

      <SettingsDialog
        isOpen={surface === "settings"}
        onClose={() => setSurface("chat")}
        activePanel={settingsPanel}
        onActivePanelChange={setSettingsPanel}
        runtime={{
          roster,
          controls,
          hasLoadedProviders,
          providerLoadStatus,
          providerLoadError,
          onRetryProviders: () => void reloadProviders(),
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
          onRestartSidecar: restartSidecar,
        }}
      />
    </ErrorBoundary>
  )
}
