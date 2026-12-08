import { useMemo } from "react"
import { ChatPanel } from "./components/ChatPanel.tsx"
import { ErrorBoundary } from "./components/ErrorBoundary.tsx"
import { StatusBadge } from "./components/StatusBadge.tsx"
import { createSidecarClient } from "./transport/sidecar-client.ts"
import { createTauriIpcBridge, type SidecarIpcBridge } from "./transport/tauri-ipc.ts"

export interface AppProps {
  readonly ipc?: SidecarIpcBridge
  readonly fetchImpl?: typeof globalThis.fetch
}

/**
 * Root desktop application shell composing ErrorBoundary, StatusBadge, and ChatPanel.
 */
export function App({ ipc, fetchImpl }: AppProps): React.JSX.Element {
  const ipcBridge = useMemo(() => ipc ?? createTauriIpcBridge(), [ipc])
  const client = useMemo(
    () =>
      createSidecarClient({
        ipc: ipcBridge,
        ...(fetchImpl !== undefined ? { fetchImpl } : {}),
      }),
    [ipcBridge, fetchImpl],
  )

  return (
    <ErrorBoundary>
      <main className="mx-auto flex min-h-screen max-w-4xl flex-col gap-4 bg-[var(--color-surface)] p-6 text-[var(--color-ink)]">
        <header className="flex flex-wrap items-center justify-between gap-4 border-b border-[var(--color-border)] pb-4">
          <div>
            <h1 className="text-lg font-semibold tracking-tight">OpenAgent Desktop</h1>
            <p className="text-xs text-[var(--color-ink-muted)]">
              Local authenticated Bun sidecar over Tauri v2
            </p>
          </div>
          <StatusBadge
            ipc={ipcBridge}
            onRestarted={() => {
              client.clearCachedConnection()
            }}
          />
        </header>

        <ChatPanel client={client} />
      </main>
    </ErrorBoundary>
  )
}
