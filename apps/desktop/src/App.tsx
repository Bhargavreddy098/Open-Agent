import { useMemo, useState } from "react"
import { ChatPanel } from "./components/ChatPanel.tsx"
import { ErrorBoundary } from "./components/ErrorBoundary.tsx"
import { ProviderManager } from "./components/ProviderManager.tsx"
import { StatusBadge } from "./components/StatusBadge.tsx"
import { createSidecarClient } from "./transport/sidecar-client.ts"
import { createTauriIpcBridge, type SidecarIpcBridge } from "./transport/tauri-ipc.ts"
import type { ProviderSummary } from "./types/sidecar.ts"

export interface AppProps {
  readonly ipc?: SidecarIpcBridge
  readonly fetchImpl?: typeof globalThis.fetch
  readonly defaultProvidersOpen?: boolean
}

/**
 * Root desktop application shell composing ErrorBoundary, StatusBadge, ProviderManager, and ChatPanel.
 */
export function App({
  ipc,
  fetchImpl,
  defaultProvidersOpen = false,
}: AppProps): React.JSX.Element {
  const [showProviders, setShowProviders] = useState(defaultProvidersOpen)
  const [providers, setProviders] = useState<ReadonlyArray<ProviderSummary>>([])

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
          <div className="flex flex-wrap items-center gap-3">
            <button
              type="button"
              aria-expanded={showProviders}
              onClick={() => setShowProviders((prev) => !prev)}
              className="rounded-md border border-[var(--color-border)] bg-[var(--color-surface-muted)] px-3 py-1 text-xs font-medium text-[var(--color-ink)] hover:border-[var(--color-accent)]"
            >
              {showProviders ? "Hide Providers" : "Providers"}
            </button>
            <StatusBadge
              ipc={ipcBridge}
              onRestarted={() => {
                client.clearCachedConnection()
              }}
            />
          </div>
        </header>

        {showProviders ? (
          <ProviderManager
            client={client}
            ipc={ipcBridge}
            onProvidersUpdated={setProviders}
          />
        ) : null}

        <ChatPanel client={client} providers={providers} />
      </main>
    </ErrorBoundary>
  )
}
