import { Badge } from "@astryxdesign/core/Badge"
import { Button } from "@astryxdesign/core/Button"
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog"
import { Divider } from "@astryxdesign/core/Divider"
import { Kbd } from "@astryxdesign/core/Kbd"
import { List, ListItem } from "@astryxdesign/core/List"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useEffect, useState } from "react"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type { DiscoveredModelRecord, ProviderSummary } from "../types/sidecar.ts"

interface ModelProviderPickerProps {
  readonly client: SidecarClient
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly selectedProvider: string
  readonly selectedModel: string
  readonly onSelectProvider: (providerId: string) => void
  readonly onSelectModel: (modelId: string) => void
  readonly onRefreshModels: (providerId: string) => void
  readonly isOpen: boolean
  readonly onClose: () => void
}

interface GroupedModels {
  provider: ProviderSummary
  models: ReadonlyArray<DiscoveredModelRecord>
  isLoading: boolean
  catalogSource?: "remote" | "cache" | "static-fallback"
  catalogWarning?: string | undefined
}

const SOURCE_BADGE_LABELS: Record<
  "remote" | "cache" | "static-fallback",
  { label: string; variant: "success" | "warning" }
> = {
  remote: { label: "Live", variant: "success" },
  cache: { label: "Cached", variant: "warning" },
  "static-fallback": { label: "Static Fallback", variant: "warning" },
}

export function ModelProviderPicker({
  client,
  providers,
  selectedProvider,
  selectedModel,
  onSelectProvider,
  onSelectModel,
  onRefreshModels,
  isOpen,
  onClose,
}: ModelProviderPickerProps): React.JSX.Element {
  const [groups, setGroups] = useState<ReadonlyArray<GroupedModels>>([])
  const [searchQuery, setSearchQuery] = useState("")
  const [focusedIndex, setFocusedIndex] = useState(0)

  useEffect(() => {
    if (!isOpen) return

    const loadAllModels = async (): Promise<void> => {
      const connectedProviders = providers.filter((p) => p.status === "connected")
      const newGroups: GroupedModels[] = []

      for (const provider of connectedProviders) {
        try {
          const catalog = await client.listProviderModels(provider.providerId)
          newGroups.push({
            provider,
            models: catalog.models,
            isLoading: false,
            catalogSource: catalog.source,
            catalogWarning: catalog.warning,
          })
        } catch (err: unknown) {
          void err
          newGroups.push({
            provider,
            models: [],
            isLoading: false,
            catalogSource: "static-fallback",
            catalogWarning: "Failed to load models",
          })
        }
      }

      setGroups(newGroups)
      setFocusedIndex(0)
    }

    void loadAllModels()
  }, [isOpen, client, providers])

  const allModels = groups.flatMap((g) =>
    g.models.map((m) => ({
      provider: g.provider,
      model: m,
      catalogSource: g.catalogSource,
      catalogWarning: g.catalogWarning,
    })),
  )

  const filteredModels = searchQuery
    ? allModels.filter(
        (item) =>
          item.model.id.toLowerCase().includes(searchQuery.toLowerCase()) ||
          (item.model.name?.toLowerCase().includes(searchQuery.toLowerCase()) ?? false) ||
          item.provider.name.toLowerCase().includes(searchQuery.toLowerCase()),
      )
    : allModels

  useEffect(() => {
    if (!isOpen) return

    const handleKeyDown = (e: KeyboardEvent): void => {
      const maxIndex = Math.max(0, filteredModels.length - 1)

      if (e.key === "ArrowDown") {
        e.preventDefault()
        setFocusedIndex((prev) => Math.min(prev + 1, maxIndex))
      } else if (e.key === "ArrowUp") {
        e.preventDefault()
        setFocusedIndex((prev) => Math.max(prev - 1, 0))
      } else if (e.key === "Enter") {
        e.preventDefault()
        const item = filteredModels[focusedIndex]
        if (item) {
          onSelectProvider(item.provider.providerId)
          onSelectModel(item.model.id)
          onClose()
        }
      }
    }

    document.addEventListener("keydown", handleKeyDown)
    return () => {
      document.removeEventListener("keydown", handleKeyDown)
    }
  }, [isOpen, filteredModels, focusedIndex, onClose, onSelectProvider, onSelectModel])

  return (
    <Dialog
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      width={520}
      maxHeight="500px"
    >
      <DialogHeader
        title="Select model and provider"
        endContent={<Kbd keys="Esc" />}
        onOpenChange={(open) => {
          if (!open) onClose()
        }}
      />

      <div className="space-y-3 pt-3">
        <TextInput
          label="Search models"
          isLabelHidden
          value={searchQuery}
          onChange={(val) => {
            setSearchQuery(val)
            setFocusedIndex(0)
          }}
          placeholder="Search models... (⌘/ to focus)"
          width="100%"
          hasAutoFocus
          startIcon={
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
              <circle cx="8" cy="8" r="6" />
              <path d="M11 11l4 4" />
            </svg>
          }
        />

        <div className="max-h-[340px] overflow-y-auto">
          {filteredModels.length === 0 ? (
            <div className="p-6 text-center">
              <Text type="supporting" size="sm" color="secondary">
                {searchQuery ? "No matching models" : "No models available. Connect a provider first."}
              </Text>
            </div>
          ) : (
            <List density="compact" edge="flush">
              {filteredModels.map((item) => {
                const isSelected =
                  selectedProvider === item.provider.providerId && selectedModel === item.model.id
                const sourceMeta = item.catalogSource ? SOURCE_BADGE_LABELS[item.catalogSource] : null
                return (
                  <ListItem
                    key={`${item.provider.providerId}:${item.model.id}`}
                    itemKey={`${item.provider.providerId}:${item.model.id}`}
                    isSelected={isSelected}
                    label={
                      <span className="flex items-center gap-2">
                        <Text weight="medium">{item.model.name ?? item.model.id}</Text>
                        <Text type="code" size="xsm" color="secondary">
                          {item.model.id}
                        </Text>
                      </span>
                    }
                    description={
                      <span className="flex items-center gap-1.5">
                        <Text type="supporting" size="xsm" color="secondary">
                          {item.provider.name}
                        </Text>
                        {sourceMeta && <Badge variant={sourceMeta.variant} label={sourceMeta.label} />}
                      </span>
                    }
                    startContent={<StatusDot variant="success" label="Connected" />}
                    endContent={isSelected ? <Badge variant="success" label="Active" /> : undefined}
                    onClick={() => {
                      onSelectProvider(item.provider.providerId)
                      onSelectModel(item.model.id)
                      onClose()
                    }}
                  />
                )
              })}
            </List>
          )}
        </div>

        {selectedProvider && (
          <>
            <Divider />
            <Button
              variant="secondary"
              size="sm"
              width="100%"
              label="Refresh Models"
              onClick={() => onRefreshModels(selectedProvider)}
            />
          </>
        )}
      </div>
    </Dialog>
  )
}
