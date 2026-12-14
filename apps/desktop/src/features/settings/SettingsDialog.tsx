import { Button } from "@astryxdesign/core/Button"
import { Dialog } from "@astryxdesign/core/Dialog"
import { Divider } from "@astryxdesign/core/Divider"
import { useMediaQuery } from "@astryxdesign/core/hooks"
import { Icon } from "@astryxdesign/core/Icon"
import { IconButton } from "@astryxdesign/core/IconButton"
import { Layout, LayoutContent } from "@astryxdesign/core/Layout"
import { ListItem } from "@astryxdesign/core/List"
import { SideNav, SideNavItem, SideNavSection } from "@astryxdesign/core/SideNav"
import { HStack, StackItem, VStack } from "@astryxdesign/core/Stack"
import { Heading, Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { rtlStyles } from "@astryxdesign/core/utils"
import { useId, useState, type ReactNode } from "react"
import { ChevronRightIcon, SearchIcon } from "../../components/Icons.tsx"
import { SettingsPanelBody } from "./SettingsPanels.tsx"
import { SettingsView, type SettingsViewProps } from "./SettingsView.tsx"
import {
  isRuntimePanel,
  PANEL_GROUPS,
  PANELS,
  panelConfig,
  SEARCHABLE_SETTINGS,
  settingMatchesSearch,
  type PanelId,
  type PreferencePanelId,
  type SearchableSetting,
} from "./settingsData.ts"

const NARROW_VIEWPORT = "(max-width: 640px)"
const PANEL_COLUMN_CLASS = "@container/settings-panel flex flex-col gap-4 oa-preferences-pane"

export type SettingsRuntimeProps = Omit<
  SettingsViewProps,
  "activeTab" | "onTabChange" | "onClose" | "variant"
>

export interface SettingsDialogProps {
  isOpen: boolean
  onClose: () => void
  activePanel: PanelId
  onActivePanelChange: (panel: PanelId) => void
  runtime: SettingsRuntimeProps
}

const useSettingsSearch = (onSelectPanel: (panel: PanelId) => void) => {
  const [query, setQuery] = useState("")
  const [activeIndex, setActiveIndex] = useState(0)

  const normalized = query.trim().toLowerCase()
  const isActive = normalized.length > 0
  const results = isActive
    ? SEARCHABLE_SETTINGS.filter((item) => settingMatchesSearch(item, normalized))
    : []

  const handleQueryChange = (nextQuery: string) => {
    setQuery(nextQuery)
    setActiveIndex(0)
  }

  const handleKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape" && query) {
      event.preventDefault()
      handleQueryChange("")
      return
    }
    if (!isActive || results.length === 0) return

    if (event.key === "ArrowDown") {
      event.preventDefault()
      setActiveIndex((prev) => (prev + 1) % results.length)
    } else if (event.key === "ArrowUp") {
      event.preventDefault()
      setActiveIndex((prev) => (prev - 1 + results.length) % results.length)
    } else if (event.key === "Enter") {
      event.preventDefault()
      const selected = results[activeIndex]
      if (selected) {
        onSelectPanel(selected.panel)
        handleQueryChange("")
      }
    }
  }

  return {
    query,
    setQuery: handleQueryChange,
    isActive,
    results,
    activeIndex,
    setActiveIndex,
    onKeyDown: handleKeyDown,
    activeResultId:
      isActive && results.length > 0 ? `settings-search-result-${activeIndex}` : undefined,
  }
}

type SettingsSearch = ReturnType<typeof useSettingsSearch>

const SettingsSearchResults = ({
  results,
  activeIndex,
  onActiveIndexChange,
  onSelect,
}: {
  results: ReadonlyArray<SearchableSetting>
  activeIndex: number
  onActiveIndexChange: (index: number) => void
  onSelect: (setting: SearchableSetting) => void
}) => {
  if (results.length === 0) {
    return (
      <VStack id="settings-search-results" gap={0.5} padding={2}>
        <Text type="label">No settings found</Text>
        <Text type="supporting" color="secondary">
          Try theme, notifications, or providers.
        </Text>
      </VStack>
    )
  }

  return (
    <VStack
      as="ul"
      gap={0}
      id="settings-search-results"
      role="listbox"
      aria-label="Search results"
      isScrollable
    >
      {results.map((setting, index) => (
        <ListItem
          key={`${setting.panel}-${setting.title}`}
          id={`settings-search-result-${index}`}
          role="option"
          aria-selected={index === activeIndex}
          label={setting.title}
          description={`${panelConfig(setting.panel).label} · ${setting.description}`}
          startContent={<Icon icon={setting.icon} size="sm" color="secondary" />}
          endContent={
            <Icon
              icon={ChevronRightIcon}
              size="sm"
              color="secondary"
              xstyle={rtlStyles.mirror}
            />
          }
          isSelected={index === activeIndex}
          onMouseEnter={() => onActiveIndexChange(index)}
          onClick={() => onSelect(setting)}
        />
      ))}
    </VStack>
  )
}

const SettingsSearchInput = ({ search }: { search: SettingsSearch }) => (
  <TextInput
    label="Search settings"
    isLabelHidden
    placeholder="Search settings"
    size="sm"
    width="100%"
    hasClear
    startIcon={SearchIcon}
    role="combobox"
    aria-autocomplete="list"
    aria-controls="settings-search-results"
    aria-expanded={search.isActive ? search.results.length > 0 : false}
    aria-activedescendant={search.activeResultId}
    value={search.query}
    onChange={search.setQuery}
    onKeyDown={search.onKeyDown}
  />
)

const SettingsPanelHeading = ({ panel }: { panel: PanelId }) => {
  const config = panelConfig(panel)
  return (
    <VStack gap={0.5}>
      <Heading level={2}>{config.label}</Heading>
      <Text type="supporting" color="secondary">
        {config.description}
      </Text>
    </VStack>
  )
}

const SettingsSideNav = ({
  titleId,
  search,
  activePanel,
  onSelectPanel,
}: {
  titleId: string
  search: SettingsSearch
  activePanel: PanelId
  onSelectPanel: (panel: PanelId) => void
}) => (
  <SideNav
    aria-label="Settings sections"
    className="shrink-0 oa-settings-nav"
    header={
      <HStack gap={2} align="center" paddingInline={2} minHeight={32}>
        <Heading level={4} accessibilityLevel={1} id={titleId}>
          Settings
        </Heading>
      </HStack>
    }
    topContent={<SettingsSearchInput search={search} />}
  >
    {search.isActive ? (
      <SettingsSearchResults
        results={search.results}
        activeIndex={search.activeIndex}
        onActiveIndexChange={search.setActiveIndex}
        onSelect={(setting) => onSelectPanel(setting.panel)}
      />
    ) : (
      PANEL_GROUPS.map((group) => (
        <SideNavSection key={group.label} title={group.label} className="py-2">
          {group.panels.map((panel) => (
            <SideNavItem
              key={panel.id}
              label={panel.label}
              icon={<Icon icon={panel.icon} size="sm" color="primary" />}
              isSelected={panel.id === activePanel}
              onClick={() => onSelectPanel(panel.id)}
            />
          ))}
        </SideNavSection>
      ))
    )}
  </SideNav>
)

const SettingsContentPane = ({
  panel,
  runtime,
  onClose,
}: {
  panel: PanelId
  runtime: SettingsRuntimeProps
  onClose: () => void
}) => {
  const isRuntime = isRuntimePanel(panel)
  const runtimeTab = panel === "sidecar" ? "sidecar" : "models"

  return (
    <LayoutContent isScrollable={!isRuntime} padding={isRuntime ? 0 : 4}>
      <HStack width="100%" justify="end" className="sticky top-0 z-10 h-0">
        <HStack className="flex rounded-surface bg-pane mt-3 mr-3">
          <IconButton
            label="Close"
            variant="ghost"
            size="sm"
            icon={<Icon icon="close" size="sm" />}
            onClick={onClose}
          />
        </HStack>
      </HStack>

      {isRuntime ? (
        <VStack height="100%" className="min-h-0 flex-1">
          <SettingsView
            variant="embedded"
            activeTab={runtimeTab}
            onTabChange={() => {
              // Panel selection comes from the dialog navigation rail.
            }}
            onClose={onClose}
            {...runtime}
          />
        </VStack>
      ) : (
        <VStack className={PANEL_COLUMN_CLASS}>
          <HStack gap={2} align="start">
            <StackItem size="fill">
              <SettingsPanelHeading panel={panel} />
            </StackItem>
            <VStack aria-hidden="true" width={32} />
          </HStack>
          <SettingsPanelBody panel={panel as PreferencePanelId} />
        </VStack>
      )}
    </LayoutContent>
  )
}

const SettingsPanelTabs = ({
  activePanel,
  onSelectPanel,
}: {
  activePanel: PanelId
  onSelectPanel: (panel: PanelId) => void
}) => (
  <HStack
    as="nav"
    aria-label="Settings sections"
    gap={1}
    wrap="nowrap"
    isScrollable
    paddingInline={3}
    paddingBlock={2}
  >
    {PANELS.map((panel) => (
      <Button
        key={panel.id}
        label={panel.label}
        icon={<Icon icon={panel.icon} size="sm" />}
        variant={panel.id === activePanel ? "secondary" : "ghost"}
        size="sm"
        onClick={() => onSelectPanel(panel.id)}
      />
    ))}
  </HStack>
)

const SettingsNarrowShell = ({
  titleId,
  search,
  activePanel,
  runtime,
  onSelectPanel,
  onClose,
}: {
  titleId: string
  search: SettingsSearch
  activePanel: PanelId
  runtime: SettingsRuntimeProps
  onSelectPanel: (panel: PanelId) => void
  onClose: () => void
}) => {
  const isRuntime = isRuntimePanel(activePanel)
  const runtimeTab = activePanel === "sidecar" ? "sidecar" : "models"

  return (
    <VStack gap={0} height="100%">
      <HStack gap={2} align="center" paddingInline={3} paddingBlock={3}>
        <StackItem size="fill">
          <Text type="label" as="h1" id={titleId}>
            Settings
          </Text>
        </StackItem>
        <IconButton
          label="Close"
          variant="ghost"
          size="sm"
          icon={<Icon icon="close" size="sm" />}
          onClick={onClose}
        />
      </HStack>
      <Divider />
      <VStack paddingInline={3} paddingBlock={2}>
        <SettingsSearchInput search={search} />
      </VStack>
      {search.isActive ? (
        <VStack paddingInline={3} isScrollable>
          <SettingsSearchResults
            results={search.results}
            activeIndex={search.activeIndex}
            onActiveIndexChange={search.setActiveIndex}
            onSelect={(setting) => onSelectPanel(setting.panel)}
          />
        </VStack>
      ) : (
        <>
          <SettingsPanelTabs activePanel={activePanel} onSelectPanel={onSelectPanel} />
          <Divider />
          <StackItem size="fill">
            {isRuntime ? (
              <VStack height="100%" className="min-h-0">
                <SettingsView
                  variant="embedded"
                  activeTab={runtimeTab}
                  onTabChange={() => {
                    // Panel selection comes from the tab strip.
                  }}
                  onClose={onClose}
                  {...runtime}
                />
              </VStack>
            ) : (
              <VStack
                gap={4}
                padding={4}
                isScrollable
                height="100%"
                className={PANEL_COLUMN_CLASS}
              >
                <SettingsPanelHeading panel={activePanel} />
                <SettingsPanelBody panel={activePanel as PreferencePanelId} />
              </VStack>
            )}
          </StackItem>
        </>
      )}
    </VStack>
  )
}

export const SettingsDialog = ({
  isOpen,
  onClose,
  activePanel,
  onActivePanelChange,
  runtime,
}: SettingsDialogProps) => {
  const titleId = useId()
  const isNarrow = useMediaQuery(NARROW_VIEWPORT)
  const search = useSettingsSearch(onActivePanelChange)

  const handleSelectPanel = (panel: PanelId) => {
    onActivePanelChange(panel)
    search.setQuery("")
  }

  if (!isOpen) return null

  const shell: ReactNode = isNarrow ? (
    <SettingsNarrowShell
      titleId={titleId}
      search={search}
      activePanel={activePanel}
      runtime={runtime}
      onSelectPanel={handleSelectPanel}
      onClose={onClose}
    />
  ) : (
    <Layout
      start={
        <SettingsSideNav
          titleId={titleId}
          search={search}
          activePanel={activePanel}
          onSelectPanel={handleSelectPanel}
        />
      }
      content={
        <SettingsContentPane
          panel={activePanel}
          runtime={runtime}
          onClose={onClose}
        />
      }
    />
  )

  return (
    <Dialog
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      purpose="form"
      width={1180}
      maxHeight="min(800px, calc(100dvh - 2rem))"
      padding={0}
      aria-labelledby={titleId}
      data-settings-surface="true"
    >
      <VStack height="100%" className="h-settings-shell min-h-0 oa-settings-shell">
        {shell}
      </VStack>
    </Dialog>
  )
}
