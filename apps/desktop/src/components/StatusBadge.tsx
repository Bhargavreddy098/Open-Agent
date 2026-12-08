import { useEffect, useState } from "react"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { SidecarLifecycleState, SidecarStatus } from "../types/sidecar.ts"

export interface StatusBadgeProps {
  readonly ipc: SidecarIpcBridge
  readonly onRestarted?: () => void
}

const STATE_STYLES: Record<SidecarLifecycleState, string> = {
  starting: "bg-[var(--color-warning)]/20 text-[var(--color-warning)] border-[var(--color-warning)]/40",
  running: "bg-[var(--color-success)]/20 text-[var(--color-success)] border-[var(--color-success)]/40",
  restarting: "bg-[var(--color-warning)]/20 text-[var(--color-warning)] border-[var(--color-warning)]/40",
  stopped: "bg-[var(--color-surface-muted)] text-[var(--color-ink-muted)] border-[var(--color-border)]",
  error: "bg-[var(--color-danger)]/20 text-[var(--color-danger)] border-[var(--color-danger)]/40",
}

/**
 * Displays live sidecar lifecycle state and allows manually rotating/restarting the sidecar.
 */
export function StatusBadge({ ipc, onRestarted }: StatusBadgeProps): React.JSX.Element {
  const [status, setStatus] = useState<SidecarStatus>({
    state: "starting",
    port: null,
    restartCount: 0,
    lastError: null,
  })
  const [isRestarting, setIsRestarting] = useState(false)
  const [actionError, setActionError] = useState<string | null>(null)

  useEffect(() => {
    let cancelled = false

    const loadStatus = async (): Promise<void> => {
      try {
        const nextStatus = await ipc.getSidecarStatus()
        if (!cancelled) {
          setStatus(nextStatus)
          setActionError(null)
        }
      } catch (error: unknown) {
        if (!cancelled) {
          setActionError(error instanceof Error ? error.message : "Failed to load sidecar status")
        }
      }
    }

    void loadStatus()
    return () => {
      cancelled = true
    }
  }, [ipc])

  const handleRestart = async (): Promise<void> => {
    setIsRestarting(true)
    setActionError(null)
    try {
      await ipc.restartSidecar()
      const updated = await ipc.getSidecarStatus()
      setStatus(updated)
      onRestarted?.()
    } catch (error: unknown) {
      setActionError(error instanceof Error ? error.message : "Failed to restart sidecar")
    } finally {
      setIsRestarting(false)
    }
  }

  return (
    <div className="flex flex-wrap items-center gap-3">
      <span
        data-testid="sidecar-status-badge"
        className={`inline-flex items-center gap-2 rounded-full border px-3 py-1 text-xs font-medium ${STATE_STYLES[status.state]}`}
      >
        <span className="uppercase tracking-wide">{status.state}</span>
        {typeof status.port === "number" ? (
          <span className="font-[var(--font-mono)] text-[var(--color-ink-muted)]">
            :{status.port}
          </span>
        ) : null}
        {status.restartCount > 0 ? (
          <span className="text-[var(--color-ink-muted)]">restarts: {status.restartCount}</span>
        ) : null}
      </span>

      <button
        type="button"
        disabled={isRestarting}
        onClick={() => {
          void handleRestart()
        }}
        className="rounded-md border border-[var(--color-border)] bg-[var(--color-surface-muted)] px-3 py-1 text-xs font-medium text-[var(--color-ink)] hover:border-[var(--color-accent)] disabled:opacity-50"
      >
        {isRestarting ? "Restarting..." : "Restart Sidecar"}
      </button>

      {actionError !== null ? (
        <span role="alert" className="text-xs text-[var(--color-danger)]">
          {actionError}
        </span>
      ) : null}
    </div>
  )
}
