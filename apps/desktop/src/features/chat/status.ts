import type { ChatSession } from "./contracts.ts"
import type { SidecarStatus } from "../../contracts/sidecar.ts"

export type WorkbenchStatusVariant = "success" | "warning" | "error" | "neutral" | "accent"

export interface WorkbenchStatus {
  readonly label: string
  readonly variant: WorkbenchStatusVariant
  readonly isPulsing: boolean
}

interface StatusInputs {
  readonly sidecarStatus: SidecarStatus
  readonly isRestarting: boolean
  readonly isPreview: boolean
  readonly sessionStatus: ChatSession["status"]
}

/**
 * Single derivation of the workbench status pill (D7).
 *
 * The pill reads existing runtime state only: the polled sidecar status, the restart flag and
 * the live chat session status. It invents nothing and owns no state, so there is exactly one
 * place that decides what the pill says.
 */
export function deriveWorkbenchStatus({
  sidecarStatus,
  isRestarting,
  isPreview,
  sessionStatus,
}: StatusInputs): WorkbenchStatus {
  if (isPreview) return { label: "Preview", variant: "neutral", isPulsing: false }

  if (isRestarting || sidecarStatus.state === "restarting") {
    return { label: "Restarting", variant: "warning", isPulsing: true }
  }
  if (sidecarStatus.state === "error") {
    return { label: "Error", variant: "error", isPulsing: false }
  }
  if (sidecarStatus.state === "starting") {
    return { label: "Starting", variant: "warning", isPulsing: true }
  }
  if (sidecarStatus.state !== "running") {
    return { label: "Stopped", variant: "neutral", isPulsing: false }
  }

  if (sessionStatus === "streaming") {
    return { label: "Generating", variant: "accent", isPulsing: true }
  }
  return { label: "Ready", variant: "success", isPulsing: false }
}
