import { Stack } from "@astryxdesign/core/Stack"
import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import {
  buildProviderRoster,
  resolveEffectiveChatTarget,
  useChatSession,
  type ChatModelSelection,
} from "./chat-session.ts"
import { ChatPanel } from "./components/ChatPanel.tsx"
import { ErrorBoundary } from "./components/ErrorBoundary.tsx"
import { SettingsView, type SettingsTab } from "./components/SettingsView.tsx"
import { Sidebar } from "./components/Sidebar.tsx"
import { isMacPlatform } from "./design-tokens.ts"
import { useModelCatalogs } from "./model-catalogs.ts"
import { useProviderAliases } from "./provider-aliases.ts"
import { useProviderAuthSession } from "./provider-auth-session.ts"
import { createSidecarClient } from "./transport/sidecar-client.ts"
import { createTauriIpcBridge, type SidecarIpcBridge } from "./transport/tauri-ipc.ts"
import type {
  DiscoveredModelCatalog,
  ProviderLoadStatus,
  ProviderSummary,
  SidecarStatus,
} from "./types/sidecar.ts"

export type Surface = "chat" | "settings"
export type { SettingsTab, ChatModelSelection }

export interface AppProps {
  readonly ipc?: SidecarIpcBridge
  readonly fetchImpl?: typeof globalThis.fetch
  readonly defaultProvidersOpen?: boolean
}

export function App({ ipc, fetchImpl, defaultProvidersOpen = false }: AppProps): React.JSX.Element {
  const [surface, setSurface] = useState<Surface>(defaultProvidersOpen ? "settings" : "chat")
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("models")
  const [selectedProviderId, setSelectedProviderId] = useState<string | undefined>()
  const [hasManualProviderSelection, setHasManualProviderSelection] = useState(false)
  const [hasAppliedConnectedDefault, setHasAppliedConnectedDefault] = useState(false)
  const [providers, setProviders] = useState<ReadonlyArray<ProviderSummary>>([])
  const [providerLoadStatus, setProviderLoadStatus] = useState<ProviderLoadStatus>("idle")
  const [providerLoadError, setProviderLoadError] = useState<string>()
  const hasLoadedProviders = providerLoadStatus === "success"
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
  const { catalogs, loadCatalog, clearCatalog, clearAllCatalogs } = useModelCatalogs(client)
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

  const reloadProviders = useCallback(
    async (isCurrent: () => boolean = () => true): Promise<void> => {
      if (isCurrent()) {
        setProviderLoadStatus("loading")
        setProviderLoadError(undefined)
      }
      try {
        const next = await client.listProviders()
        if (isCurrent()) {
          setProviders(next)
          setProviderLoadStatus("success")
          setProviderLoadError(undefined)
        }
      } catch (error: unknown) {
        if (isCurrent()) {
          setProviderLoadStatus("error")
          setProviderLoadError(
            error instanceof Error ? error.message : "Could not load providers from the local runtime",
          )
        }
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

  const roster = useMemo(
    () => buildProviderRoster(providers, catalogs, aliases, { includeBuiltinDefaults: true }),
    [providers, catalogs, aliases],
  )

  const effectiveTarget = useMemo(
    () => resolveEffectiveChatTarget(roster, selection, catalogs),
    [roster, selection, catalogs],
  )

  // Reconcile explicit selection when a previously selected provider disconnects or disappears
  useEffect(() => {
    if (!selection) return
    const selectedEntry = roster.find((entry) => entry.providerId === selection.provider)
    if (selectedEntry && selectedEntry.status !== "connected" && effectiveTarget) {
      setSelection({
        provider: effectiveTarget.provider.providerId,
        model: effectiveTarget.model,
      })
    } else if (selectedEntry && selectedEntry.status !== "connected" && !effectiveTarget) {
      setSelection(undefined)
    }
  }, [effectiveTarget, roster, selection])

  const handleModelsImported = useCallback(
    (providerId: string, catalog: DiscoveredModelCatalog): void => {
      const firstModel = catalog.models[0]?.id
      if (!firstModel) return
      if (!effectiveTarget) {
        setSelection({ provider: providerId, model: firstModel })
      }
    },
    [effectiveTarget],
  )

  const authSession = useProviderAuthSession({
    client,
    reloadProviders,
    loadCatalog,
    onModelsImported: handleModelsImported,
  })

  const handleUseModelInChat = useCallback((providerId: string, modelId: string): void => {
    setSelection({ provider: providerId, model: modelId })
    setSurface("chat")
  }, [])

  const handleSelectSettingsProvider = useCallback(
    (providerId: string | undefined, manual = true): void => {
      setSelectedProviderId(providerId)
      if (manual) {
        setHasManualProviderSelection(true)
      }
    },
    [],
  )

  const openModelSettings = useCallback((): void => {
    setSettingsTab("models")
    setSurface("settings")
  }, [])

  const handlePluginRegistryChange = useCallback(
    async (removedPluginId?: string): Promise<void> => {
      if (removedPluginId) {
        clearCatalog(removedPluginId)
        authSession.clearProviderSession(removedPluginId)
      }
      await reloadProviders()
    },
    [authSession, clearCatalog, reloadProviders],
  )

  const restartSidecar = async (): Promise<void> => {
    if (isPreview || isRestartingRef.current) return
    isRestartingRef.current = true
    setIsRestarting(true)
    setRestartError(undefined)
    session.stop("restart")
    authSession.clearAllSessions()
    try {
      await ipcBridge.restartSidecar()
      client.clearCachedConnection()
      clearAllCatalogs()
      setRestartVersion((version) => version + 1)
      await reloadProviders()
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
        className="overflow-hidden bg-window text-ink"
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
          aria-label={surface === "settings" ? "Settings" : "Chat"}
          className="my-panel-inset mr-panel-inset rounded-panel min-h-0 min-w-0 flex-1 overflow-hidden border border-line bg-panel"
        >
          {surface === "settings" ? (
            <SettingsView
              activeTab={settingsTab}
              onTabChange={setSettingsTab}
              selectedProviderId={selectedProviderId}
              hasManualProviderSelection={hasManualProviderSelection}
              hasAppliedConnectedDefault={hasAppliedConnectedDefault}
              onMarkAppliedConnectedDefault={() => setHasAppliedConnectedDefault(true)}
              onSelectProvider={handleSelectSettingsProvider}
              roster={roster}
              hasLoadedProviders={hasLoadedProviders}
              providerLoadStatus={providerLoadStatus}
              providerLoadError={providerLoadError}
              onRetryProviders={() => void reloadProviders()}
              onCommitAlias={commitAlias}
              aliasPersistenceWarning={persistenceWarning}
              onDismissAliasPersistenceWarning={clearPersistenceWarning}
              client={client}
              ipc={ipcBridge}
              catalogs={catalogs}
              loadCatalog={loadCatalog}
              clearCatalog={clearCatalog}
              authSession={authSession}
              reloadProviders={reloadProviders}
              onPluginRegistryChange={handlePluginRegistryChange}
              onModelsImported={handleModelsImported}
              onUseModelInChat={handleUseModelInChat}
              sidecarStatus={status}
              isPreview={isPreview}
              isRestarting={isRestarting}
              restartError={restartError}
              onRestartSidecar={restartSidecar}
              onClose={() => setSurface("chat")}
            />
          ) : (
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
              ipc={ipcBridge}
              isPreview={isPreview}
              isRuntimeReady={!isPreview && status.state === "running" && !isRestarting}
              sidecarStatus={status}
              isRestarting={isRestarting}
            />
          )}
        </Stack>
      </Stack>
    </ErrorBoundary>
  )
}
