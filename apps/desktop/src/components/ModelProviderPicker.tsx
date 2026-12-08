import { Badge } from "@astryxdesign/core/Badge"
import { Button } from "@astryxdesign/core/Button"
import { Icon } from "@astryxdesign/core/Icon"
import { IconButton } from "@astryxdesign/core/IconButton"
import { Kbd } from "@astryxdesign/core/Kbd"
import { List, ListItem } from "@astryxdesign/core/List"
import { Popover } from "@astryxdesign/core/Popover"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useState } from "react"
import { CATALOG_LABELS, type Catalogs, type LoadCatalog } from "../model-catalogs.ts"
import type { ProviderSummary } from "../types/sidecar.ts"

interface ModelProviderPickerProps {
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly selectedProvider: string
  readonly selectedModel: string | undefined
  readonly isOpen: boolean
  readonly onOpenChange: (open: boolean) => void
  readonly onSelect: (providerId: string, modelId: string) => void
}

export function ModelProviderPicker({
  providers, catalogs, loadCatalog, selectedProvider, selectedModel, isOpen, onOpenChange, onSelect,
}: ModelProviderPickerProps): React.JSX.Element {
  const [query, setQuery] = useState("")
  const search = query.trim().toLowerCase()
  const groups = providers.map((provider) => {
    const entry = catalogs[provider.providerId]
    const ids = entry?.catalog?.models.map(({ id }) => id)
      ?? (provider.defaultModel ? [provider.defaultModel] : [])
    const models = ids.filter((id) => (provider.name + " " + provider.providerId + " " + id).toLowerCase().includes(search))
    return { provider, entry, models }
  }).filter(({ models }) => !search || models.length > 0)

  return (
    <Popover
      label="Select model and provider"
      placement="above"
      width="min(380px, 90vw)"
      padding={2}
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) setQuery("")
        onOpenChange(open)
      }}
      content={
        <Stack gap={2}>
          <TextInput
            type="search" label="Search models or providers" placeholder="Search models or providers"
            size="sm" startIcon="search" isLabelHidden hasAutoFocus value={query} onChange={setQuery}
            onEnter={() => {
              const [group] = groups
              const first = group?.models[0]
              if (first && groups.reduce((count, item) => count + item.models.length, 0) === 1) {
                onSelect(group.provider.providerId, first)
                setQuery("")
              }
            }}
          />
          <Stack gap={2} className="max-h-72 overflow-y-auto overscroll-contain">
            {!groups.length && <Text size="sm" color="secondary" className="p-2">No matching models</Text>}
            {groups.map(({ provider, entry, models }) => (
              <Stack key={provider.providerId} gap={1} className="border-t border-line pt-1">
                <Stack direction="horizontal" align="center" justify="between" gap={2} className="pl-2">
                  <Text type="label" size="sm" weight="semibold">{provider.name}</Text>
                  <Stack direction="horizontal" align="center" gap={2}>
                    {entry?.catalog && (
                      <Badge
                        variant={entry.catalog.source === "remote" ? "success" : "warning"}
                        label={CATALOG_LABELS[entry.catalog.source]}
                      />
                    )}
                    <IconButton size="sm" variant="ghost" label={"Refresh models for " + provider.name}
                      isLoading={entry?.isLoading ?? false} icon={<Icon icon={RefreshGlyph} size="sm" />}
                      onClick={() => void loadCatalog(provider.providerId, true)} />
                  </Stack>
                </Stack>
                {entry?.error && <Text size="sm" color="secondary" className="px-2">{entry.error}</Text>}
                {!models.length && <Text size="sm" color="secondary" className="px-2">
                  {entry?.isLoading ? "Loading models…" : "No models returned"}
                </Text>}
                <List density="compact" edge="flush">
                  {models.map((id) => (
                    <ListItem key={id} itemKey={id} label={id}
                      isSelected={selectedProvider === provider.providerId && selectedModel === id}
                      className="font-mono!"
                      endContent={selectedProvider === provider.providerId && selectedModel === id
                        ? <StatusDot variant="success" label="Active model" /> : undefined}
                      onClick={() => {
                        onSelect(provider.providerId, id)
                        setQuery("")
                      }}
                    />
                  ))}
                </List>
              </Stack>
            ))}
          </Stack>
        </Stack>
      }>
      <Button label="Select model & provider" size="sm" variant="ghost"
        endContent={<Icon icon="chevronDown" size="xsm" />}>
        <Text type="code" size="xsm" maxLines={1}>{selectedModel ?? "Select model"}</Text>
        <Kbd keys="⌘/" />
      </Button>
    </Popover>
  )
}

function RefreshGlyph(): React.JSX.Element {
  return <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor"
    strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M13 6a5.2 5.2 0 0 0-9.1-2.3L2 6m0-3v3h3m-2 4a5.2 5.2 0 0 0 9.1 2.3L14 10m0 3v-3h-3" />
  </svg>
}
