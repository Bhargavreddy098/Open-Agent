import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Heading } from "@astryxdesign/core/Heading"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Table, pixel, type TableColumn } from "@astryxdesign/core/Table"
import { Text } from "@astryxdesign/core/Text"
import type { SidecarLifecycleState, SidecarStatus } from "../types/sidecar.ts"

export type SidecarDisplayState =
  | "Starting"
  | "Ready"
  | "Restarting"
  | "Stopped"
  | "Error"
  | "Browser preview"

export interface SidecarRuntimeSnapshot {
  readonly isPreview: boolean
  readonly state: SidecarLifecycleState | "preview"
  readonly label: SidecarDisplayState
  readonly port?: number
  readonly endpoint?: string
  readonly transport: string
  readonly restartCount: number
  readonly lastError?: string
  readonly canRestart: boolean
}

const DISPLAY_MAP: Readonly<
  Record<
    SidecarLifecycleState | "preview",
    { readonly label: SidecarDisplayState; readonly variant: "success" | "warning" | "error" | "neutral" }
  >
> = {
  starting: { label: "Starting", variant: "warning" },
  running: { label: "Ready", variant: "success" },
  restarting: { label: "Restarting", variant: "warning" },
  stopped: { label: "Stopped", variant: "neutral" },
  error: { label: "Error", variant: "error" },
  preview: { label: "Browser preview", variant: "neutral" },
}

export function deriveSidecarSnapshot(
  sidecarStatus: SidecarStatus,
  isPreview: boolean,
  isRestarting: boolean,
  restartError?: string,
): SidecarRuntimeSnapshot {
  const effectiveState: SidecarLifecycleState | "preview" = isPreview
    ? "preview"
    : isRestarting
      ? "restarting"
      : sidecarStatus.state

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

type DiagnosticsRow = {
  readonly id: string
  readonly field: string
  readonly value: React.ReactNode
}

interface SettingsSidecarTabProps {
  readonly sidecarStatus: SidecarStatus
  readonly isPreview: boolean
  readonly isRestarting: boolean
  readonly restartError: string | undefined
  readonly onRestartSidecar: () => Promise<void>
}

export function SettingsSidecarTab({
  sidecarStatus,
  isPreview,
  isRestarting,
  restartError,
  onRestartSidecar,
}: SettingsSidecarTabProps): React.JSX.Element {
  const snapshot = deriveSidecarSnapshot(sidecarStatus, isPreview, isRestarting, restartError)
  const dotMeta = DISPLAY_MAP[snapshot.state]

  const rows: Array<DiagnosticsRow> = [
    {
      id: "status",
      field: "Status",
      value: (
        <Stack direction="horizontal" align="center" gap={2}>
          <StatusDot
            variant={dotMeta.variant}
            label={snapshot.label}
            isPulsing={snapshot.state === "starting" || snapshot.state === "restarting"}
          />
          <Text size="sm" weight="medium">
            {snapshot.label}
          </Text>
        </Stack>
      ),
    },
    {
      id: "endpoint",
      field: "Endpoint",
      value: (
        <Text type="code" size="sm" color={snapshot.endpoint ? "primary" : "secondary"} hasTabularNumbers>
          {snapshot.endpoint ?? "Unavailable"}
        </Text>
      ),
    },
    {
      id: "transport",
      field: "Transport",
      value: (
        <Text size="sm" color={isPreview ? "secondary" : "primary"}>
          {snapshot.transport}
        </Text>
      ),
    },
    {
      id: "restarts",
      field: "Restarts",
      value: (
        <Text type="code" size="sm" hasTabularNumbers>
          {snapshot.restartCount}
        </Text>
      ),
    },
    {
      id: "lastError",
      field: "Last error",
      value: (
        <Text size="sm" color={snapshot.lastError ? "primary" : "secondary"}>
          {snapshot.lastError ?? "None"}
        </Text>
      ),
    },
  ]

  const columns: ReadonlyArray<TableColumn<DiagnosticsRow>> = [
    {
      key: "field",
      header: "Diagnostic",
      width: pixel(160),
      renderCell: (row) => (
        <Text type="supporting" size="sm" weight="medium" color="secondary">
          {row.field}
        </Text>
      ),
    },
    {
      key: "value",
      header: "Value",
      renderCell: (row) => row.value,
    },
  ]

  return (
    <Stack
      id="sidecar-tab"
      role="tabpanel"
      aria-label="Sidecar"
      className="min-w-0 flex-1 overflow-y-auto overscroll-contain"
    >
      <Stack padding={6} gap={5} className="w-full max-w-settings-form">
        <Heading level={1}>Sidecar</Heading>

        {isPreview && (
          <Banner
            status="info"
            elevation="none"
            title="Browser preview"
            description="Tauri native runtime is unavailable. Runtime diagnostics are offline and native restart controls are disabled."
          />
        )}

        <Table
          data={rows}
          columns={[...columns]}
          idKey="id"
          density="compact"
          dividers="rows"
          textOverflow="wrap"
        />

        {!isPreview && (
          <Stack align="start">
            <Button
              size="sm"
              variant="secondary"
              label="Restart Sidecar"
              isLoading={isRestarting}
              isDisabled={!snapshot.canRestart}
              onClick={() => void onRestartSidecar()}
            />
          </Stack>
        )}
      </Stack>
    </Stack>
  )
}
