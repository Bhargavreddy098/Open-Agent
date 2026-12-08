import { Button } from "@astryxdesign/core/Button"
import { Divider } from "@astryxdesign/core/Divider"
import { Icon } from "@astryxdesign/core/Icon"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import type { SidecarStatus } from "../types/sidecar.ts"
import { TerminalGlyph } from "./ChatView.tsx"
import { PlusIcon } from "./Icons.tsx"

interface SidebarProps {
  readonly onNewChat: () => void
  readonly onSettings: () => void
  readonly sidecarStatus: SidecarStatus
  readonly isPreview: boolean
  readonly isRestarting: boolean
}

const SIDECAR_STATUS_MAP = {
  starting: { label: "Starting", variant: "warning" as const },
  running: { label: "Ready", variant: "success" as const },
  restarting: { label: "Restarting", variant: "warning" as const },
  stopped: { label: "Offline", variant: "neutral" as const },
  error: { label: "Error", variant: "error" as const },
} as const

export function Sidebar({
  onNewChat,
  onSettings,
  sidecarStatus,
  isPreview,
  isRestarting,
}: SidebarProps): React.JSX.Element {
  const state = isPreview ? "stopped" : isRestarting ? "restarting" : sidecarStatus.state
  const statusConfig = SIDECAR_STATUS_MAP[state]
  const isMac =
    typeof navigator !== "undefined" && navigator.platform.toUpperCase().indexOf("MAC") >= 0

  return (
    <Stack
      as="aside"
      id="sidebar"
      height="100%"
      className="w-rail shrink-0 border-r border-line bg-pane"
      aria-label="Navigation"
    >
      <Stack
        direction="horizontal"
        align="center"
        gap={2}
        className="h-12 shrink-0 border-b border-line px-4"
      >
        <Icon icon={TerminalGlyph} size="sm" />
        <Text type="label" weight="semibold">
          OpenAgent
        </Text>
      </Stack>

      <Stack padding={3} gap={4} className="min-h-0 flex-1">
        <Button
          variant="secondary"
          size="sm"
          width="100%"
          label="New Chat"
          tooltip="Start a new in-memory conversation"
          icon={<Icon icon={PlusIcon} size="sm" />}
          onClick={onNewChat}
        />

        <Stack gap={1} paddingInline={1} className="min-h-0 flex-1">
          <Text type="supporting" size="xsm" weight="medium" color="secondary">
            Session
          </Text>
          <Text type="supporting" size="sm" color="secondary">
            In-memory session · Not saved to disk
          </Text>
        </Stack>
      </Stack>

      <Divider />

      <Stack padding={3} gap={2} className="shrink-0">
        <Button
          variant="secondary"
          size="sm"
          width="100%"
          label="Settings"
          icon={<Icon icon="wrench" size="sm" />}
          endContent={
            <StatusDot
              {...statusConfig}
              aria-hidden="true"
              isPulsing={state === "starting" || state === "restarting"}
            />
          }
          onClick={onSettings}
        />
        <Stack direction="horizontal" align="center" justify="between" paddingInline={1}>
          <Text type="supporting" size="xsm" color="secondary">
            Shortcut
          </Text>
          <Kbd keys={isMac ? "⌘," : "Ctrl+,"} />
        </Stack>
      </Stack>
    </Stack>
  )
}
