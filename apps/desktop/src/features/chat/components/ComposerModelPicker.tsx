import { Button } from "@astryxdesign/core/Button"
import { Icon } from "@astryxdesign/core/Icon"
import { IconButton } from "@astryxdesign/core/IconButton"
import { List, ListItem } from "@astryxdesign/core/List"
import { Popover } from "@astryxdesign/core/Popover"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useState } from "react"
import type { EffectiveChatTarget } from "../chatTypes.ts"
import {
  provenanceLabel,
  type Catalogs,
  type LoadCatalog,
  type ProviderRosterEntry,
} from "../../providers/index.ts"
import { ChevronUpIcon, ProviderLogo } from "../../../components/index.ts"

interface ComposerModelPickerProps {
  roster: ReadonlyArray<ProviderRosterEntry>
  catalogs: Catalogs
  loadCatalog: LoadCatalog
  target: EffectiveChatTarget | undefined
  isOpen: boolean
  onOpenChange: (open: boolean) => void
  onSelect: (providerId: string, modelId: string) => void
  isDisabled?: boolean
}

export const ComposerModelPicker = ({
  roster,
  catalogs,
  loadCatalog,
  target,
  isOpen,
  onOpenChange,
  onSelect,
  isDisabled = false,
}: ComposerModelPickerProps) => {
  const [searchQuery, setSearchQuery] = useState("")

  const normalizedSearch = searchQuery.trim().toLowerCase()
  const connectedProviders = roster.filter((provider) => provider.status === "connected")

  const modelGroups = connectedProviders
    .map((provider) => {
      const entry = catalogs[provider.providerId]
      const hasUsableCatalog = Boolean(entry && !entry.error && !entry.catalog?.stale)
      const modelIds = hasUsableCatalog
        ? (entry?.catalog?.models.map((model) => model.id) ?? [])
        : []

      const filteredModels = modelIds.filter((modelId) => {
        const searchable =
          `${provider.displayName} ${provider.canonicalName} ${provider.providerId} ${modelId}`
        return searchable.toLowerCase().includes(normalizedSearch)
      })

      return { provider, entry, models: filteredModels }
    })
    .filter((group) => !normalizedSearch || group.models.length > 0)

  const selectedProviderId = target?.provider.providerId
  const selectedModelId = target?.model

  const handleSelectModel = (providerId: string, modelId: string) => {
    onSelect(providerId, modelId)
    setSearchQuery("")
  }

  const handleSearchEnter = () => {
    const totalModels = modelGroups.reduce((count, group) => count + group.models.length, 0)
    const firstMatchingGroup = modelGroups.find((group) => group.models.length > 0)
    const firstModelId = firstMatchingGroup?.models[0]

    if (firstMatchingGroup && firstModelId && totalModels === 1) {
      handleSelectModel(firstMatchingGroup.provider.providerId, firstModelId)
    }
  }

  const handlePopoverOpenChange = (open: boolean) => {
    if (!open) {
      setSearchQuery("")
    }
    onOpenChange(open)
  }

  const popoverContent = (
    <Stack gap={0} className="oa-model-popover max-h-[430px] overflow-hidden">
      <div className="p-2">
        <TextInput
          type="search"
          label="Search models"
          placeholder="Search models"
          size="sm"
          startIcon="search"
          isLabelHidden
          hasAutoFocus={isOpen}
          value={searchQuery}
          onChange={setSearchQuery}
          onEnter={handleSearchEnter}
        />
      </div>

      <Stack className="max-h-[370px] overflow-y-auto overscroll-contain">
        {modelGroups.length === 0 && (
          <Stack padding={3}>
            <Text size="sm" color="secondary">
              {connectedProviders.length === 0 ? "No connected providers" : "No matching models"}
            </Text>
          </Stack>
        )}

        {modelGroups.map(({ provider, entry, models }) => (
          <Stack key={provider.providerId} gap={0} className="border-t border-line">
            <Stack
              direction="horizontal"
              align="center"
              justify="between"
              gap={2}
              paddingInline={3}
              paddingBlock={2}
            >
              <Stack direction="horizontal" align="center" gap={2} className="min-w-0 flex-wrap">
                <ProviderLogo
                  providerId={provider.brandId}
                  name={provider.displayName}
                  size="sm"
                />
                <StatusDot variant="success" label="Connected" />
                <Text type="label" size="sm" weight="semibold">
                  {provider.displayName}
                </Text>
                {entry?.catalog && (
                  <Text type="supporting" size="xsm" color="secondary">
                    {provenanceLabel(entry.catalog.source)}
                  </Text>
                )}
              </Stack>

              <IconButton
                size="sm"
                variant="ghost"
                label={`Refresh models for ${provider.displayName}`}
                isLoading={entry?.isLoading ?? false}
                icon={<Icon icon="arrowsUpDown" size="sm" />}
                onClick={() => void loadCatalog(provider.providerId, true)}
              />
            </Stack>

            {entry?.error && (
              <Stack paddingInline={3} paddingBlockEnd={2}>
                <Text size="sm" color="secondary">
                  {entry.error}
                </Text>
              </Stack>
            )}

            {models.length === 0 ? (
              <Stack paddingInline={3} paddingBlockEnd={2}>
                <Text size="sm" color="secondary">
                  {entry?.isLoading ? "Loading models…" : "No models returned"}
                </Text>
              </Stack>
            ) : (
              <List density="compact" edge="flush">
                {models.map((modelId) => {
                  const isActive =
                    selectedProviderId === provider.providerId && selectedModelId === modelId

                  return (
                    <ListItem
                      key={modelId}
                      itemKey={modelId}
                      label={
                        <Text type="code" size="sm" className="break-all">
                          {modelId}
                        </Text>
                      }
                      isSelected={isActive}
                      endContent={
                        isActive ? (
                          <Text type="supporting" size="xsm" weight="medium">
                            Active
                          </Text>
                        ) : undefined
                      }
                      onClick={() => handleSelectModel(provider.providerId, modelId)}
                    />
                  )
                })}
              </List>
            )}
          </Stack>
        ))}
      </Stack>
    </Stack>
  )

  const triggerLabel = target
    ? `${target.provider.displayName} / ${target.model}`
    : "Select model"

  const triggerIcon = target ? (
    <span role="img" aria-label="Model ready">
      <ProviderLogo providerId={target.provider.brandId} name={target.provider.displayName} size="sm" />
    </span>
  ) : (
    <StatusDot variant="neutral" label="No model ready" />
  )

  return (
    <Popover
      label="Select model and provider"
      placement="above"
      width="380px"
      padding={0}
      isEnabled={!isDisabled && connectedProviders.length > 0}
      isOpen={isOpen}
      onOpenChange={handlePopoverOpenChange}
      content={isOpen ? popoverContent : null}
    >
      <Button
        variant="secondary"
        size="sm"
        label="Select model"
        isDisabled={isDisabled || connectedProviders.length === 0}
        className="oa-model-trigger min-w-0"
        icon={triggerIcon}
        endContent={<Icon icon={isOpen ? ChevronUpIcon : "chevronDown"} size="xsm" />}
      >
        <Text type="code" size="xsm" className="oa-model-trigger-label truncate">
          {triggerLabel}
        </Text>
      </Button>
    </Popover>
  )
}
