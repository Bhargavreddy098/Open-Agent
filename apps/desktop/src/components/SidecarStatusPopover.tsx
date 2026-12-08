import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import type { SidecarStatus } from "../types/sidecar.ts"

interface SidecarStatusPopoverProps {
  readonly status: SidecarStatus
  readonly label: string
  readonly isPreview: boolean
  readonly isRestarting: boolean
  readonly restartError: string | undefined
  readonly onRestart: () => Promise<void>
}

export function SidecarStatusPopover({
  status, label, isPreview, isRestarting, restartError, onRestart,
}: SidecarStatusPopoverProps): React.JSX.Element {
  if (isPreview) return <Text size="sm">Browser Preview (Tauri runtime unavailable)</Text>

  return (
    <Stack gap={2}>
      <Text type="label" weight="semibold">Sidecar · {label}</Text>
      {status.port != null && <Text type="code" size="sm">127.0.0.1:{status.port}</Text>}
      <Text type="supporting" size="sm" color="secondary">Restarts: {status.restartCount}</Text>
      {(restartError || status.lastError) && (
        <Banner status="error" title={restartError ? "Restart failed" : "Sidecar error"}
          description={restartError || status.lastError || ""} />
      )}
      <Button size="sm" variant="secondary" label="Restart Sidecar" isLoading={isRestarting}
        onClick={() => void onRestart()} />
    </Stack>
  )
}
