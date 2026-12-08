import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog"
import { Divider } from "@astryxdesign/core/Divider"
import { Spinner } from "@astryxdesign/core/Spinner"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useState } from "react"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { SidecarStatus } from "../types/sidecar.ts"

interface SidecarStatusPopoverProps {
  readonly ipc: SidecarIpcBridge
  readonly onRestart: () => Promise<void>
  readonly isOpen: boolean
  readonly onClose: () => void
}

const STATE_LABELS: Record<SidecarStatus["state"], string> = {
  starting: "Starting",
  running: "Ready",
  restarting: "Restarting",
  stopped: "Offline",
  error: "Error",
}

const STATE_DOT_VARIANTS: Record<
  SidecarStatus["state"],
  "warning" | "success" | "neutral" | "error"
> = {
  starting: "warning",
  running: "success",
  restarting: "warning",
  stopped: "neutral",
  error: "error",
}

const hasTauriRuntime = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window

export function SidecarStatusPopover({
  ipc,
  onRestart,
  isOpen,
  onClose,
}: SidecarStatusPopoverProps): React.JSX.Element {
  const [status, setStatus] = useState<SidecarStatus | null>(null)
  const [isLoading, setIsLoading] = useState(true)
  const [isRestarting, setIsRestarting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [runtimeUnavailable, setRuntimeUnavailable] = useState(false)

  useEffect(() => {
    if (!isOpen) return

    const loadStatus = async (): Promise<void> => {
      setIsLoading(true)
      setError(null)
      setRuntimeUnavailable(false)
      try {
        const nextStatus = await ipc.getSidecarStatus()
        setStatus(nextStatus)
      } catch (err: unknown) {
        if (!hasTauriRuntime()) {
          setRuntimeUnavailable(true)
          setStatus({ state: "stopped", port: null, restartCount: 0, lastError: null })
        } else {
          setError(err instanceof Error ? err.message : "Failed to load sidecar status")
        }
      } finally {
        setIsLoading(false)
      }
    }

    void loadStatus()
  }, [isOpen, ipc])

  const state = status?.state ?? "stopped"
  const stateLabel = STATE_LABELS[state]

  return (
    <Dialog
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      width={320}
    >
      <DialogHeader
        title="Sidecar"
        startContent={
          <StatusDot
            variant={STATE_DOT_VARIANTS[state]}
            label={stateLabel}
            isPulsing={state === "starting" || state === "restarting"}
          />
        }
        onOpenChange={(open) => {
          if (!open) onClose()
        }}
      />

      {isLoading ? (
        <div className="flex items-center gap-2 py-4">
          <Spinner size="sm" aria-label="Loading sidecar status" />
          <Text type="supporting" size="sm" color="secondary">
            Loading sidecar status...
          </Text>
        </div>
      ) : (
        <div className="space-y-3 pt-3">
          {runtimeUnavailable && (
            <Banner
              status="warning"
              title="Browser Preview"
              description="Tauri runtime unavailable — sidecar controls disabled."
            />
          )}

          <div className="space-y-2 text-sm">
            <div className="flex items-center justify-between">
              <Text type="supporting" size="sm" color="secondary">
                Status
              </Text>
              <span className="inline-flex items-center gap-1.5">
                <StatusDot variant={STATE_DOT_VARIANTS[state]} label={stateLabel} />
                <Text type="label" weight="medium">
                  {stateLabel}
                </Text>
              </span>
            </div>

            {status && typeof status.port === "number" && (
              <div className="flex items-center justify-between">
                <Text type="supporting" size="sm" color="secondary">
                  Port
                </Text>
                <Text type="code" size="xsm">
                  {status.port}
                </Text>
              </div>
            )}

            {status && (status.restartCount ?? 0) > 0 && (
              <div className="flex items-center justify-between">
                <Text type="supporting" size="sm" color="secondary">
                  Restarts
                </Text>
                <Text type="code" size="xsm">
                  {status.restartCount}
                </Text>
              </div>
            )}

            {status?.lastError && (
              <Banner status="error" title="Last Error" description={status.lastError} />
            )}
          </div>

          <Divider />

          <div className="space-y-2">
            <Button
              variant="secondary"
              width="100%"
              label={isRestarting ? "Restarting..." : "Restart Sidecar"}
              isDisabled={isRestarting || runtimeUnavailable}
              isLoading={isRestarting}
              onClick={() => {
                void (async () => {
                  setIsRestarting(true)
                  setError(null)
                  try {
                    await onRestart()
                    onClose()
                  } catch (err: unknown) {
                    setError(err instanceof Error ? err.message : "Failed to restart sidecar")
                  } finally {
                    setIsRestarting(false)
                  }
                })()
              }}
            />

            {error && (
              <div role="alert">
                <Banner status="error" title={error} />
              </div>
            )}
          </div>
        </div>
      )}
    </Dialog>
  )
}
