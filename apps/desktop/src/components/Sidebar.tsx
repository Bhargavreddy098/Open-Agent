import { Button } from "@astryxdesign/core/Button"
import { Icon } from "@astryxdesign/core/Icon"
import { IconButton } from "@astryxdesign/core/IconButton"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { Tooltip } from "@astryxdesign/core/Tooltip"
import markUrl from "../assets/openagent-mark.svg"
import { PlusIcon, SettingsIcon } from "./Icons.tsx"

interface SidebarProps {
  readonly onNewChat: () => void
  readonly onSettings: () => void
  readonly isCollapsed: boolean
  readonly onToggleCollapsed: () => void
}

/**
 * Sidebar rail.
 *
 * 240px expanded, 220px below the 1050px breakpoint, 52px collapsed (D2). The
 * collapse toggle lives only in the sidebar header, never in the content header.
 * Settings is anchored to the bottom; Models, Plugins and Sidecar are never sidebar
 * items. When collapsed, the mark stacks above the toggle (D5).
 */
export function Sidebar({
  onNewChat,
  onSettings,
  isCollapsed,
  onToggleCollapsed,
}: SidebarProps): React.JSX.Element {
  const brandMark = (
    <img src={markUrl} alt="" aria-hidden="true" className="size-brand shrink-0 select-none oa-sidebar-mark" />
  )

  const toggle = (
    <IconButton
      size="sm"
      variant="ghost"
      label={isCollapsed ? "Expand sidebar" : "Collapse sidebar"}
      icon={<Icon icon="viewColumns" size="sm" />}
      onClick={onToggleCollapsed}
      aria-expanded={!isCollapsed}
    />
  )

  return (
    <Stack
      as="aside"
      id="sidebar"
      height="100%"
      aria-label="Navigation"
      justify="between"
      className={
        isCollapsed
          ? "oa-sidebar w-rail-collapsed shrink-0 bg-pane px-1.5 py-2.5"
          : "oa-sidebar w-rail max-[1050px]:w-rail-md shrink-0 bg-pane px-2.5 pt-2.5 pb-2"
      }
    >
      <Stack gap={0} className="min-h-0">
        <Stack
          direction={isCollapsed ? "vertical" : "horizontal"}
          align="center"
          justify={isCollapsed ? "center" : "between"}
          gap={isCollapsed ? 1 : 2}
          className={isCollapsed ? "shrink-0" : "h-[38px] shrink-0"}
        >
          <Stack direction="horizontal" align="center" gap={2} className="min-w-0">
            {brandMark}
            {!isCollapsed && (
              <Text type="label" weight="semibold" className="truncate oa-brand-label">
                OpenAgent
              </Text>
            )}
          </Stack>
          {toggle}
        </Stack>

        <Stack as="nav" aria-label="Primary" gap={2} className="mt-5 shrink-0">
          {!isCollapsed && <span className="oa-sidebar-eyebrow">Workspace</span>}
          {isCollapsed ? (
            <Tooltip content="New Chat">
              <IconButton
                size="sm"
                variant="ghost"
                label="New Chat"
                icon={<Icon icon={PlusIcon} size="sm" />}
                onClick={onNewChat}
              />
            </Tooltip>
          ) : (
            <Button
              variant="secondary"
              size="md"
              width="100%"
              className="oa-new-chat justify-start"
              label="New Chat"
              icon={<Icon icon={PlusIcon} size="sm" />}
              onClick={onNewChat}
            />
          )}
        </Stack>
      </Stack>

      <Stack className="shrink-0 oa-sidebar-footer" gap={1}>
        {isCollapsed ? (
          <Tooltip content="Settings">
            <IconButton
              data-settings-trigger="true"
              size="sm"
              variant="ghost"
              label="Settings"
              icon={<Icon icon={SettingsIcon} size="sm" />}
              onClick={onSettings}
            />
          </Tooltip>
        ) : (
          <Button
            data-settings-trigger="true"
            variant="ghost"
            size="sm"
            width="100%"
            className="justify-start"
            label="Settings"
            icon={<Icon icon={SettingsIcon} size="sm" />}
            onClick={onSettings}
          />
        )}
      </Stack>
    </Stack>
  )
}
