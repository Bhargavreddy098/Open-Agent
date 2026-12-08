import { useMemo, useState, useCallback } from "react"
import { ChatPanel } from "./components/ChatPanel.tsx"
import { ErrorBoundary } from "./components/ErrorBoundary.tsx"
import { LeftRail } from "./components/LeftRail.tsx"
import { ProvidersWorkbench } from "./components/ProvidersWorkbench.tsx"
import { createSidecarClient } from "./transport/sidecar-client.ts"
import { createTauriIpcBridge, type SidecarIpcBridge } from "./transport/tauri-ipc.ts"
import type { ProviderSummary, PluginSummary } from "./types/sidecar.ts"

export interface AppProps {
  readonly ipc?: SidecarIpcBridge
  readonly fetchImpl?: typeof globalThis.fetch
  readonly defaultProvidersOpen?: boolean
}

/**
 * Root desktop application shell with collapsible left rail, chat workspace, and providers workbench.
 */
export function App({
  ipc,
  fetchImpl,
  defaultProvidersOpen = false,
}: AppProps): React.JSX.Element {
  const [providers, setProviders] = useState<ReadonlyArray<ProviderSummary>>([])
  const [plugins, setPlugins] = useState<ReadonlyArray<PluginSummary>>([])
  const [isWorkbenchOpen, setIsWorkbenchOpen] = useState(defaultProvidersOpen)
  const [workbenchProviderId, setWorkbenchProviderId] = useState<string | null>(null)

  const ipcBridge = useMemo(() => ipc ?? createTauriIpcBridge(), [ipc])
  const client = useMemo(
    () =>
      createSidecarClient({
        ipc: ipcBridge,
        ...(fetchImpl !== undefined ? { fetchImpl } : {}),
      }),
    [ipcBridge, fetchImpl],
  )

  const handleRestartSidecar = useCallback(async (): Promise<void> => {
    await ipcBridge.restartSidecar()
    client.clearCachedConnection()
  }, [ipcBridge, client])

  const handleProviderClick = useCallback((providerId: string) => {
    setWorkbenchProviderId(providerId)
    setIsWorkbenchOpen(true)
  }, [])

  const handleNewChat = useCallback(() => {
    // The ChatPanel will handle clearing via its own method
    // We'll trigger this through a custom event or context
    window.dispatchEvent(new CustomEvent("openagent:new-chat"))
  }, [])

  return (
    <ErrorBoundary>
      <div className="flex h-screen w-screen overflow-hidden bg-[var(--color-canvas)] text-[var(--color-ink)] font-sans">
        {/* Left Rail */}
        <LeftRail
          providers={providers}
          onNewChat={handleNewChat}
          onProviderClick={handleProviderClick}
          ipc={ipcBridge}
          onRestartSidecar={handleRestartSidecar}
        />

        {/* Main Chat Workspace */}
        <main className="h-full flex-1 flex flex-col min-w-0 ml-[232px] transition-normal">
          <ChatPanel
            client={client}
            providers={providers}
            onOpenProviders={() => setIsWorkbenchOpen(true)}
          />
        </main>

        {/* Providers Workbench Modal */}
        <ProvidersWorkbench
          client={client}
          ipc={ipcBridge}
          providers={providers}
          plugins={plugins}
          onProvidersUpdated={setProviders}
          onPluginsUpdated={setPlugins}
          isOpen={isWorkbenchOpen}
          onClose={() => {
            setIsWorkbenchOpen(false)
            setWorkbenchProviderId(null)
          }}
          initialProviderId={workbenchProviderId ?? undefined}
        />
      </div>
    </ErrorBoundary>
  )
}