/**
 * @file SettingsDialog.tsx
 * @input Astryx Dialog/Layout/SideNav, the settings registry, the runtime settings body
 * @output The Settings surface: a modal dialog with navigation, search, and responsive shells
 * @position Feature component; owns panel selection and local preference state
 *
 * The side navigation and the panel content read from one registry, so a
 * destination cannot drift out of one shell. Below 640px the rail becomes a
 * horizontal strip rather than a squeezed column.
 *
 * The app's own destinations (Models, Plugins, Sidecar) render the real
 * `SettingsView` body in its embedded variant, so this dialog is the single
 * Settings surface and no provider, plugin, or sidecar control is left behind.
 */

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
import {
  useEffect,
  useId,
  useMemo,
  useState,
  type ComponentProps,
  type ReactNode,
} from "react"
import { SettingsPanelBody } from "./SettingsPanels.tsx"
import { SettingsView, type SettingsViewProps } from "./SettingsView.tsx"
import {
  INITIAL_SETTINGS,
  isRuntimePanel,
  PANEL_GROUPS,
  PANELS,
  panelConfig,
  SEARCHABLE_SETTINGS,
  settingMatchesSearch,
  type PanelId,
  type PreferencePanelId,
  type SearchableSetting,
  type SettingsState,
  type UpdateSetting,
} from "./settingsData.ts"
import { ChevronRightIcon, SearchIcon } from "./settingsIcons.tsx"

/** Where the two-column shell becomes the one-column phone layout. */
const NARROW_VIEWPORT = "(max-width: 640px)"

/**
 * The container query every settings row answers. See `SettingsPanels`; it is
 * declared here as well because the content pane is the row's container.
 */
const PANEL_COLUMN_CLASS = "@container/settings-panel flex flex-col gap-4"

export type SettingsRuntimeProps = Omit<
  SettingsViewProps,
  "activeTab" | "onTabChange" | "onClose" | "variant"
>

export interface SettingsDialogProps {
  readonly isOpen: boolean
  readonly onClose: () => void
  /** Controlled destination, so the app can open the dialog on Models. */
  readonly activePanel: PanelId
  readonly onActivePanelChange: (panel: PanelId) => void
  /** Everything the embedded provider, plugin, and sidecar body needs. */
  readonly runtime: SettingsRuntimeProps
}

/**
 * The query, the filtered results, and the keyboard traversal that drives
 * `aria-activedescendant`.
 */
function useSettingsSearch(onSelectPanel: (panel: PanelId) => void): {
  readonly query: string
  readonly setQuery: (query: string) => void
  readonly isActive: boolean
  readonly results: ReadonlyArray<SearchableSetting>
  readonly activeIndex: number
  readonly setActiveIndex: (index: number) => void
  readonly onKeyDown: (event: React.KeyboardEvent<HTMLInputElement>) => void
  readonly activeResultId: string | undefined
} {
  const [query, setQuery] = useState("")
  const [activeIndex, setActiveIndex] = useState(0)

  const normalized = query.trim().toLowerCase()
  const isActive = normalized.length > 0

  const results = useMemo(
    () => (isActive ? SEARCHABLE_SETTINGS.filter((s) => settingMatchesSearch(s, normalized)) : []),
    [isActive, normalized],
  )

  useEffect(() => {
    setActiveIndex(0)
  }, [normalized])

  const onKeyDown = (event: React.KeyboardEvent<HTMLInputElement>): void => {
    if (event.key === "Escape" && query) {
      // Clear before Escape reaches the Dialog, so the first press empties the
      // box and only the second closes the dialog.
      event.preventDefault()
      setQuery("")
      return
    }
    if (!isActive || results.length === 0) return
    if (event.key === "ArrowDown") {
      event.preventDefault()
      setActiveIndex((index) => (index + 1) % results.length)
    } else if (event.key === "ArrowUp") {
      event.preventDefault()
      setActiveIndex((index) => (index - 1 + results.length) % results.length)
    } else if (event.key === "Enter") {
      event.preventDefault()
      const result = results[activeIndex]
      if (result) onSelectPanel(result.panel)
    }
  }

  return {
    query,
    setQuery,
    isActive,
    results,
    activeIndex,
    setActiveIndex,
    onKeyDown,
    activeResultId:
      isActive && results.length > 0 ? `settings-search-result-${activeIndex}` : undefined,
  }
}

type SettingsSearch = ReturnType<typeof useSettingsSearch>

function SettingsSearchResults({
  results,
  activeIndex,
  onActiveIndexChange,
  onSelect,
}: {
  readonly results: ReadonlyArray<SearchableSetting>
  readonly activeIndex: number
  readonly onActiveIndexChange: (index: number) => void
  readonly onSelect: (setting: SearchableSetting) => void
}): React.JSX.Element {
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

  // `ListItem` rather than `SideNavItem`: these are listbox options, not
  // navigation, and a result has to say which panel it lives on.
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

function SettingsSearchInput({ search }: { readonly search: SettingsSearch }): React.JSX.Element {
  return (
    <TextInput
      label="Search settings"
      isLabelHidden
      placeholder="Search settings"
      size="sm"
      width="100%"
      hasClear
      // The bare component rather than an `Icon` element: `TextInput` tints an
      // icon it renders itself, and passes an element through verbatim.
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
}

/** The panel's own heading, shared by both shells. */
function SettingsPanelHeading({ panel }: { readonly panel: PanelId }): React.JSX.Element {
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

/**
 * The whole left column: title, search box, and either results or the nav.
 * Desktop only: phone width renders `SettingsNarrowShell` instead.
 */
function SettingsSideNav({
  titleId,
  search,
  activePanel,
  onSelectPanel,
}: {
  readonly titleId: string
  readonly search: SettingsSearch
  readonly activePanel: PanelId
  readonly onSelectPanel: (panel: PanelId) => void
}): React.JSX.Element {
  return (
    <SideNav
      aria-label="Settings sections"
      className="shrink-0"
      header={
        <HStack gap={2} align="center" paddingInline={2} minHeight={32}>
          {/* Also the dialog's accessible name, so the painted title and the
              announced one cannot drift apart. */}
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
                // Pre-rendered, not `icon={panel.icon}`: `SideNavItem` tints an
                // icon it renders itself `secondary` unless the item is
                // selected, leaving every unselected glyph a step dimmer than
                // its own label.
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
}

/**
 * The right column: the close control pinned to the pane's corner, with the
 * panel's heading and body scrolling under it.
 */
function SettingsContentPane({
  panel,
  settings,
  update,
  runtime,
  onClose,
}: {
  readonly panel: PanelId
  readonly runtime: SettingsRuntimeProps
} & {
  readonly settings: SettingsState
  readonly update: UpdateSetting
  readonly onClose: () => void
}): React.JSX.Element {
  const isRuntime = isRuntimePanel(panel)
  const runtimeTab = panel === "plugins" ? "plugins" : panel === "sidecar" ? "sidecar" : "models"

  return (
    <LayoutContent isScrollable={!isRuntime} padding={isRuntime ? 0 : 4}>
      {/* Full width, or the sticky box collapses to the button and the control
          lands over the panel title instead of the pane's top-right corner. The
          inset keeps it off the runtime bodies, which carry their own padding. */}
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
        // The runtime bodies are whole pages: each renders its own title and
        // padding, so the dialog adds neither.
        <VStack height="100%" className="min-h-0 flex-1">
          <SettingsView
            variant="embedded"
            activeTab={runtimeTab}
            onTabChange={() => {
              /* The dialog's navigation selects the runtime tab. */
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
          <SettingsPanelBody
            panel={panel as PreferencePanelId}
            settings={settings}
            update={update}
          />
        </VStack>
      )}
    </LayoutContent>
  )
}

/** The narrow-viewport panel picker: the navigation laid on its side. */
function SettingsPanelTabs({
  activePanel,
  onSelectPanel,
}: {
  readonly activePanel: PanelId
  readonly onSelectPanel: (panel: PanelId) => void
}): React.JSX.Element {
  return (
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
}

/**
 * The whole dialog at phone width: title row, full-width search, the tab strip,
 * then the panel. One column, because a 351px dialog has no room for two.
 */
function SettingsNarrowShell({
  titleId,
  search,
  activePanel,
  settings,
  update,
  runtime,
  onSelectPanel,
  onClose,
}: {
  readonly titleId: string
  readonly search: SettingsSearch
  readonly activePanel: PanelId
  readonly onSelectPanel: (panel: PanelId) => void
  readonly onClose: () => void
} & {
  readonly settings: SettingsState
  readonly update: UpdateSetting
  readonly runtime: SettingsRuntimeProps
}): React.JSX.Element {
  const isRuntime = isRuntimePanel(activePanel)
  const runtimeTab = activePanel === "plugins" ? "plugins" : activePanel === "sidecar" ? "sidecar" : "models"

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
              // The runtime bodies are whole pages and carry their own padding.
              <VStack height="100%" className="min-h-0">
                <SettingsView
                  variant="embedded"
                  activeTab={runtimeTab}
                  onTabChange={() => {
                    /* The tab strip selects the runtime tab. */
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
                <SettingsPanelBody
                  panel={activePanel as PreferencePanelId}
                  settings={settings}
                  update={update}
                />
              </VStack>
            )}
          </StackItem>
        </>
      )}
    </VStack>
  )
}

export function SettingsDialog({
  isOpen,
  onClose,
  activePanel,
  onActivePanelChange,
  runtime,
}: SettingsDialogProps): React.JSX.Element | null {
  const [settings, setSettings] = useState<SettingsState>(INITIAL_SETTINGS)
  const titleId = useId()
  const isNarrow = useMediaQuery(NARROW_VIEWPORT)

  const update: UpdateSetting = (key, value) => {
    setSettings((current) => ({ ...current, [key]: value }))
  }

  const search = useSettingsSearch(onActivePanelChange)

  const selectPanel = (panel: PanelId): void => {
    onActivePanelChange(panel)
    search.setQuery("")
  }

  const shell: ReactNode = isNarrow ? (
    <SettingsNarrowShell
      titleId={titleId}
      search={search}
      activePanel={activePanel}
      settings={settings}
      update={update}
      runtime={runtime}
      onSelectPanel={selectPanel}
      onClose={onClose}
    />
  ) : (
    <Layout
      start={
        <SettingsSideNav
          titleId={titleId}
          search={search}
          activePanel={activePanel}
          onSelectPanel={selectPanel}
        />
      }
      content={
        <SettingsContentPane
          panel={activePanel}
          settings={settings}
          update={update}
          runtime={runtime}
          onClose={onClose}
        />
      }
    />
  )

  // The dialog's children stay mounted while closed, so a second copy of every
  // runtime panel would sit in the document and answer role and text queries.
  // The shell state above outlives this return, so preferences survive a close.
  if (!isOpen) return null

  return (
    <Dialog
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      purpose="form"
      width={1120}
      maxHeight="min(800px, calc(100dvh - 2rem))"
      padding={0}
      aria-labelledby={titleId}
      data-settings-surface="true"
    >
      {/* One height for every panel, so the frame does not grow and shrink as
          you click through the navigation; the panel scrolls inside it. */}
      <VStack height="100%" className="h-settings-shell">
        {shell}
      </VStack>
    </Dialog>
  )
}
