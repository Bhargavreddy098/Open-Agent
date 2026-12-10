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
 * Flush sidebar rail.
 *
 * Expanded 240px, intermediate 220px below the 1050px breakpoint, collapsed 52px (D2).
 * The collapse/expand toggle lives only here, in the sidebar header, never in the content
 * header. Settings is anchored to the bottom; Models, Plugins and Sidecar are never sidebar
 * items. The collapsed arrangement stacks the mark above the toggle (D5).
 */
export function Sidebar({
  onNewChat,
  onSettings,
  isCollapsed,
  onToggleCollapsed,
}: SidebarProps): React.JSX.Element {
  const brandMark = (
    <img src={markUrl} alt="" aria-hidden="true" className="size-brand shrink-0 select-none" />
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
          ? "w-rail-collapsed shrink-0 bg-pane px-1.5 py-2.5"
          : "w-rail max-[1050px]:w-rail-md shrink-0 bg-pane px-2.5 pt-2.5 pb-2"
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
              <Text type="label" weight="medium" className="truncate">
                OpenAgent
              </Text>
            )}
          </Stack>
          {toggle}
        </Stack>

        <Stack as="nav" aria-label="Primary" className="mt-3.5 shrink-0">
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
              variant="ghost"
              size="sm"
              width="100%"
              className="justify-start"
              label="New Chat"
              icon={<Icon icon={PlusIcon} size="sm" />}
              onClick={onNewChat}
            />
          )}
        </Stack>
      </Stack>

      <Stack className="shrink-0">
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
