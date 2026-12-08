import { Button } from "@astryxdesign/core/Button"
import { Popover } from "@astryxdesign/core/Popover"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import type { SidecarStatus } from "../types/sidecar.ts"
import { SidecarStatusPopover } from "./SidecarStatusPopover.tsx"

const STATES = {
  starting: { label: "Starting", variant: "warning" },
  running: { label: "Ready", variant: "success" },
  restarting: { label: "Restarting", variant: "warning" },
  stopped: { label: "Offline", variant: "neutral" },
  error: { label: "Error", variant: "error" },
} as const

interface SidecarFooterProps {
  readonly status: SidecarStatus
  readonly isPreview: boolean
  readonly isRestarting: boolean
  readonly restartError: string | undefined
  readonly onRestart: () => Promise<void>
}

export function SidecarFooter(props: SidecarFooterProps): React.JSX.Element {
  const { status, isPreview, isRestarting } = props
  const state = isPreview ? "stopped" : isRestarting ? "restarting" : status.state
  return (
    <Popover
      label="Sidecar status"
      placement="above"
      width={288}
      content={<SidecarStatusPopover {...props} label={STATES[state].label} />}
    >
      <Button
        variant="ghost"
        size="sm"
        width="100%"
        label={"Sidecar · " + STATES[state].label}
        icon={<StatusDot {...STATES[state]} aria-hidden="true" isPulsing={state === "starting" || state === "restarting"} />}
      />
    </Popover>
  )
}
