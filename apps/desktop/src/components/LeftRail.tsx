import { Button } from "@astryxdesign/core/Button"
import { Icon } from "@astryxdesign/core/Icon"
import { List, ListItem } from "@astryxdesign/core/List"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import type { ReactNode } from "react"
import { TerminalGlyph } from "./ChatView.tsx"
import type { ProviderSummary } from "../types/sidecar.ts"

interface LeftRailProps {
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly onNewChat: () => void
  readonly onProviderClick: (providerId: string) => void
  readonly footer: ReactNode
}

export const PROVIDER_STATUS = {
  disconnected: { label: "Disconnected", variant: "neutral" },
  connecting: { label: "Connecting", variant: "warning" },
  connected: { label: "Connected", variant: "success" },
  error: { label: "Error", variant: "error" },
  expired: { label: "Expired", variant: "warning" },
} as const

export function LeftRail({ providers, onNewChat, onProviderClick, footer }: LeftRailProps): React.JSX.Element {
  return (
    <Stack as="aside" id="left-rail" className="w-rail shrink-0 border-r border-line bg-pane" aria-label="Navigation">
      <Stack direction="horizontal" align="center" gap={2} className="h-11 shrink-0 border-b border-line px-4">
        <Icon icon={TerminalGlyph} size="sm" />
        <Text type="label" weight="semibold">OpenAgent</Text>
      </Stack>
      <Stack gap={2} padding={3} className="min-h-0 flex-1">
        <Button
          variant="secondary"
          size="sm"
          width="100%"
          label="New Chat"
          tooltip="Chats are kept in memory for this session"
          icon={<Text type="code" aria-hidden="true">+</Text>}
          onClick={onNewChat}
        />
        <Stack as="nav" aria-label="Providers" gap={1} className="min-h-0 overflow-y-auto pt-4">
          <Text type="supporting" size="xsm" weight="semibold" color="secondary" className="px-2">
            Providers
          </Text>
          {providers.length === 0 ? (
            <Text type="supporting" size="sm" color="secondary" className="px-2 py-1">
              No providers available
            </Text>
          ) : (
            <List density="compact" edge="flush">
              {providers.map((provider) => (
                <ListItem
                  key={provider.providerId}
                  itemKey={provider.providerId}
                  label={provider.name}
                  onClick={() => onProviderClick(provider.providerId)}
                  endContent={<StatusDot {...PROVIDER_STATUS[provider.status]} />}
                />
              ))}
            </List>
          )}
        </Stack>
      </Stack>
      <Stack className="shrink-0 border-t border-line px-3 py-2">
        {footer}
      </Stack>
    </Stack>
  )
}
