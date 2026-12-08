import { Button } from "@astryxdesign/core/Button"
import { Divider } from "@astryxdesign/core/Divider"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { useCallback, useEffect, useState } from "react"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { SidecarStatus } from "../types/sidecar.ts"
import { SidecarStatusPopover } from "./SidecarStatusPopover.tsx"

interface SidecarFooterProps {
  readonly ipc: SidecarIpcBridge
  readonly onRestart: () => Promise<void>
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

export function SidecarFooter({ ipc, onRestart }: SidecarFooterProps): React.JSX.Element {
  const [status, setStatus] = useState<SidecarStatus | null>(null)
  const [isPopoverOpen, setIsPopoverOpen] = useState(false)

  const refreshStatus = useCallback(async (): Promise<void> => {
    try {
      const nextStatus = await ipc.getSidecarStatus()
      setStatus(nextStatus)
    } catch (err: unknown) {
      if (!hasTauriRuntime()) {
        setStatus({ state: "stopped", port: null, restartCount: 0, lastError: null })
      } else {
        console.error("Failed to load sidecar status:", err)
      }
    }
  }, [ipc])

  useEffect(() => {
    let cancelled = false

    const loadInitial = async (): Promise<void> => {
      if (!cancelled) {
        await refreshStatus()
      }
    }

    void loadInitial()
    const interval = setInterval(() => {
      if (!cancelled) {
        void refreshStatus()
      }
    }, 5000)

    return () => {
      cancelled = true
      clearInterval(interval)
    }
  }, [refreshStatus])

  const state = status?.state ?? "stopped"
  const stateLabel = STATE_LABELS[state]
  const portSuffix = typeof status?.port === "number" ? ` :${status.port}` : ""
  const summaryLabel = `Sidecar · ${stateLabel}${portSuffix}`

  return (
    <div className="mt-auto px-3 pb-3">
      <Divider />
      <div className="pt-2">
        <Button
          variant="ghost"
          size="sm"
          width="100%"
          label={summaryLabel}
          onClick={() => setIsPopoverOpen(!isPopoverOpen)}
          icon={
            <StatusDot
              variant={STATE_DOT_VARIANTS[state]}
              label={stateLabel}
              isPulsing={state === "starting" || state === "restarting"}
            />
          }
        >
          <span className="flex w-full items-center justify-between gap-2">
            <Text type="supporting" size="xsm" weight="medium">
              {summaryLabel}
            </Text>
          </span>
        </Button>
      </div>

      <SidecarStatusPopover
        ipc={ipc}
        onRestart={async () => {
          await onRestart()
          await refreshStatus()
        }}
        isOpen={isPopoverOpen}
        onClose={() => setIsPopoverOpen(false)}
      />
    </div>
  )
}
