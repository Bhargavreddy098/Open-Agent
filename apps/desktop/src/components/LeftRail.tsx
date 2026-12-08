import { Button } from "@astryxdesign/core/Button"
import { Divider } from "@astryxdesign/core/Divider"
import { IconButton } from "@astryxdesign/core/IconButton"
import { List, ListItem } from "@astryxdesign/core/List"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { useState } from "react"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { ProviderSummary } from "../types/sidecar.ts"
import { SidecarFooter } from "./SidecarFooter.tsx"

interface LeftRailProps {
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly onNewChat: () => void
  readonly onProviderClick: (providerId: string) => void
  readonly ipc: SidecarIpcBridge
  readonly onRestartSidecar: () => Promise<void>
}

const STATUS_DOT_VARIANTS: Record<
  ProviderSummary["status"],
  "neutral" | "warning" | "success" | "error"
> = {
  disconnected: "neutral",
  connecting: "warning",
  connected: "success",
  error: "error",
  expired: "warning",
}

const STATUS_LABELS: Record<ProviderSummary["status"], string> = {
  disconnected: "Disconnected",
  connecting: "Connecting",
  connected: "Connected",
  error: "Error",
  expired: "Expired",
}

export function LeftRail({
  providers,
  onNewChat,
  onProviderClick,
  ipc,
  onRestartSidecar,
}: LeftRailProps): React.JSX.Element {
  const [isCollapsed, setIsCollapsed] = useState(false)

  return (
    <aside
      className={`fixed left-0 top-0 z-40 h-screen flex flex-col border-r border-[var(--color-border)] bg-[var(--color-surface)] transition-normal ${
        isCollapsed ? "w-14" : "w-[232px]"
      }`}
      aria-label="Navigation"
    >
      {/* Top Header */}
      <div className="flex items-center justify-between h-14 px-3 shrink-0">
        {!isCollapsed && (
          <div className="flex items-center gap-2 min-w-0">
            <Text type="label" weight="semibold" maxLines={1}>
              OpenAgent
            </Text>
          </div>
        )}
        <div className={isCollapsed ? "mx-auto" : "ml-auto"}>
          <IconButton
            variant="ghost"
            size="sm"
            label={isCollapsed ? "Expand sidebar" : "Collapse sidebar"}
            onClick={() => setIsCollapsed(!isCollapsed)}
            icon={
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                {isCollapsed ? (
                  <path d="M9 4l4 4-4 4" />
                ) : (
                  <path d="M7 4l-4 4 4 4" />
                )}
              </svg>
            }
          />
        </div>
      </div>
      <Divider />

      {/* New Chat Action */}
      {!isCollapsed && (
        <div className="px-3 pt-3">
          <Button
            variant="secondary"
            size="sm"
            width="100%"
            label="New Chat"
            tooltip="New Chat (in-memory session)"
            onClick={onNewChat}
            icon={
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                <path d="M8 2v12M2 8h12" />
              </svg>
            }
          />
        </div>
      )}

      {/* Providers Section */}
      {!isCollapsed && (
        <div className="flex-1 overflow-y-auto px-3 py-3 space-y-1">
          <div className="px-2 py-1 uppercase tracking-wider">
            <Text type="supporting" size="xsm" weight="medium" color="secondary">
              Providers
            </Text>
          </div>
          {providers.length === 0 ? (
            <div className="px-2 py-3 text-center">
              <Text type="supporting" size="sm" color="secondary">
                No providers configured
              </Text>
            </div>
          ) : (
            <List density="compact" edge="flush">
              {providers.map((provider) => (
                <ListItem
                  key={provider.providerId}
                  itemKey={provider.providerId}
                  label={provider.name}
                  onClick={() => onProviderClick(provider.providerId)}
                  startContent={
                    <StatusDot
                      variant={STATUS_DOT_VARIANTS[provider.status]}
                      label={`${provider.name}: ${STATUS_LABELS[provider.status]}`}
                      isPulsing={provider.status === "connecting"}
                    />
                  }
                  endContent={
                    <Text type="supporting" size="xsm" color="secondary">
                      {provider.source === "plugin" ? "plugin" : "builtin"}
                    </Text>
                  }
                />
              ))}
            </List>
          )}
        </div>
      )}

      {/* Sidecar Footer */}
      <SidecarFooter ipc={ipc} onRestart={onRestartSidecar} />
    </aside>
  )
}