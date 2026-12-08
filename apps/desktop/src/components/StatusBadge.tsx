import { Badge } from "@astryxdesign/core/Badge"
import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useState } from "react"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { SidecarLifecycleState, SidecarStatus } from "../types/sidecar.ts"

export interface StatusBadgeProps {
  readonly ipc: SidecarIpcBridge
  readonly onRestarted?: () => void
}

const STATE_VARIANTS: Record<SidecarLifecycleState, "warning" | "success" | "neutral" | "error"> = {
  starting: "warning",
  running: "success",
  restarting: "warning",
  stopped: "neutral",
  error: "error",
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
      <span data-testid="sidecar-status-badge" className="inline-flex items-center gap-2">
        <Badge
          variant={STATE_VARIANTS[status.state]}
          label={
            <span className="inline-flex items-center gap-1.5">
              <Text type="label" weight="semibold">
                {status.state.toUpperCase()}
              </Text>
              {typeof status.port === "number" ? (
                <Text type="code" size="xsm">
                  :{status.port}
                </Text>
              ) : null}
              {status.restartCount > 0 ? (
                <Text type="supporting" size="xsm">
                  restarts: {status.restartCount}
                </Text>
              ) : null}
            </span>
          }
        />
      </span>

      <Button
        variant="secondary"
        size="sm"
        label={isRestarting ? "Restarting..." : "Restart Sidecar"}
        isDisabled={isRestarting}
        isLoading={isRestarting}
        onClick={() => {
          void handleRestart()
        }}
      />

      {actionError !== null ? (
        <div role="alert">
          <Banner status="error" title={actionError} />
        </div>
      ) : null}
    </div>
  )
}
