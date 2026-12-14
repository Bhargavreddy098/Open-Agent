import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Divider } from "@astryxdesign/core/Divider"
import { Heading } from "@astryxdesign/core/Heading"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import type { ReactNode } from "react"
import type { SidecarLifecycleState, SidecarStatus } from "../../contracts/index.ts"

export type SidecarDisplayState =
  | "Starting"
  | "Ready"
  | "Restarting"
  | "Stopped"
  | "Error"
  | "Browser preview"

export interface SidecarRuntimeSnapshot {
  isPreview: boolean
  state: SidecarLifecycleState | "preview"
  label: SidecarDisplayState
  port?: number
  endpoint?: string
  transport: string
  restartCount: number
  lastError?: string
  canRestart: boolean
}

const DISPLAY_MAP: Record<
  SidecarLifecycleState | "preview",
  { label: SidecarDisplayState; variant: "success" | "warning" | "error" | "neutral" }
> = {
  starting: { label: "Starting", variant: "warning" },
  running: { label: "Ready", variant: "success" },
  restarting: { label: "Restarting", variant: "warning" },
  stopped: { label: "Stopped", variant: "neutral" },
  error: { label: "Error", variant: "error" },
  preview: { label: "Browser preview", variant: "neutral" },
}

export const deriveSidecarSnapshot = (
  sidecarStatus: SidecarStatus,
  isPreview: boolean,
  isRestarting: boolean,
  restartError?: string,
): SidecarRuntimeSnapshot => {
  let effectiveState: SidecarLifecycleState | "preview" = sidecarStatus.state
  if (isPreview) {
    effectiveState = "preview"
  } else if (isRestarting) {
    effectiveState = "restarting"
  }

  const port = !isPreview && sidecarStatus.port != null ? sidecarStatus.port : undefined
  const lastError = restartError || sidecarStatus.lastError || undefined

  return {
    isPreview,
    state: effectiveState,
    label: DISPLAY_MAP[effectiveState].label,
    ...(port !== undefined ? { port, endpoint: `127.0.0.1:${port}` } : {}),
    transport: isPreview ? "Unavailable in browser preview" : "HTTP + SSE · loopback",
    restartCount: isPreview ? 0 : Math.max(0, sidecarStatus.restartCount),
    ...(lastError ? { lastError } : {}),
    canRestart: !isPreview && !isRestarting,
  }
}

interface DiagnosticsRow {
  id: string
  label: string
  value: ReactNode
}

interface SettingsSidecarTabProps {
  sidecarStatus: SidecarStatus
  isPreview: boolean
  isRestarting: boolean
  restartError: string | undefined
  onRestartSidecar: () => Promise<void>
}

export const SettingsSidecarTab = ({
  sidecarStatus,
  isPreview,
  isRestarting,
  restartError,
  onRestartSidecar,
}: SettingsSidecarTabProps) => {
  const snapshot = deriveSidecarSnapshot(sidecarStatus, isPreview, isRestarting, restartError)
  const dotMeta = DISPLAY_MAP[snapshot.state]

  const rows: DiagnosticsRow[] = [
    {
      id: "endpoint",
      label: "Endpoint",
      value: (
        <Text
          type="code"
          size="sm"
          color={snapshot.endpoint ? "primary" : "secondary"}
          hasTabularNumbers
        >
          {snapshot.endpoint ?? "Unavailable"}
        </Text>
      ),
    },
    {
      id: "transport",
      label: "Transport",
      value: (
        <Text size="sm" color={isPreview ? "secondary" : "primary"}>
          {snapshot.transport}
        </Text>
      ),
    },
    {
      id: "restarts",
      label: "Restarts",
      value: (
        <Text type="code" size="sm" hasTabularNumbers>
          {snapshot.restartCount}
        </Text>
      ),
    },
    {
      id: "lastError",
      label: "Last error",
      value: (
        <Text size="sm" color={snapshot.lastError ? "primary" : "secondary"} className="break-words">
          {snapshot.lastError ?? "None"}
        </Text>
      ),
    },
  ]

  return (
    <Stack
      id="sidecar-tab"
      role="tabpanel"
      aria-label="Sidecar"
      className="min-w-0 flex-1 overflow-y-auto overscroll-contain"
    >
      <Stack padding={5} gap={5} className="w-full">
        <Stack gap={1} className="pr-10">
          <h1 className="oa-page-title">Sidecar</h1>
          <Text size="sm" color="secondary">
            The local runtime that hosts providers and models over a loopback HTTP connection.
          </Text>
        </Stack>

        {isPreview && (
          <Banner
            status="info"
            elevation="none"
            title="Browser preview"
            description="Tauri native runtime is unavailable. Runtime diagnostics are offline and native restart controls are disabled."
          />
        )}

        <Stack
          direction="horizontal"
          align="center"
          justify="between"
          gap={4}
          wrap="wrap"
          className="oa-runtime-card"
        >
          <Stack direction="horizontal" align="center" gap={3} className="min-w-0">
            <StatusDot
              variant={dotMeta.variant}
              label={snapshot.label}
              isPulsing={snapshot.state === "starting" || snapshot.state === "restarting"}
            />
            <Stack gap={0}>
              <Heading level={2}>{snapshot.label}</Heading>
              <Text type="supporting" size="xsm" color="secondary">
                Local runtime process
              </Text>
            </Stack>
          </Stack>

          {!isPreview && (
            <Button
              size="sm"
              variant="secondary"
              label="Restart Sidecar"
              isLoading={isRestarting}
              isDisabled={!snapshot.canRestart}
              onClick={() => void onRestartSidecar()}
            />
          )}
        </Stack>

        <Divider />

        <Stack gap={0} className="oa-diagnostics-card w-full max-w-settings-form">
          {rows.map((row, index) => (
            <Stack key={row.id}>
              {index > 0 && <Divider />}
              <Stack
                direction="horizontal"
                align="start"
                gap={4}
                className="min-w-0 oa-diagnostics-row"
              >
                <Text
                  type="supporting"
                  size="sm"
                  weight="medium"
                  color="secondary"
                  className="w-40 shrink-0"
                >
                  {row.label}
                </Text>
                <Stack className="min-w-0 flex-1">{row.value}</Stack>
              </Stack>
            </Stack>
          ))}
        </Stack>
      </Stack>
    </Stack>
  )
}
