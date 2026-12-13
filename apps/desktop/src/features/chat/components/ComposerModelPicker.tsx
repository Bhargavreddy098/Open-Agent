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
import type { EffectiveChatTarget } from "../contracts.ts"
import {
  provenanceLabel,
  type Catalogs,
  type LoadCatalog,
  type ProviderRosterEntry,
} from "../../providers/index.ts"
import { ChevronUpIcon, ProviderLogo } from "../../../components/index.ts"

interface ComposerModelPickerProps {
  readonly roster: ReadonlyArray<ProviderRosterEntry>
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly target: EffectiveChatTarget | undefined
  readonly isOpen: boolean
  readonly onOpenChange: (open: boolean) => void
  readonly onSelect: (providerId: string, modelId: string) => void
  readonly isDisabled?: boolean
}

export function ComposerModelPicker({
  roster,
  catalogs,
  loadCatalog,
  target,
  isOpen,
  onOpenChange,
  onSelect,
  isDisabled = false,
}: ComposerModelPickerProps): React.JSX.Element {
  const [query, setQuery] = useState("")
  const search = query.trim().toLowerCase()
  const connected = roster.filter((provider) => provider.status === "connected")

  const groups = connected
    .map((provider) => {
      const entry = catalogs[provider.providerId]
      const ids = entry?.error || entry?.catalog?.stale ? [] : entry?.catalog?.models.map(({ id }) => id) ?? []
      const models = ids.filter((id) =>
        `${provider.displayName} ${provider.canonicalName} ${provider.providerId} ${id}`
          .toLowerCase()
          .includes(search),
      )
      return { provider, entry, models }
    })
    .filter(({ models }) => !search || models.length > 0)

  const selectedProviderId = target?.provider.providerId
  const selectedModelId = target?.model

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
          value={query}
          onChange={setQuery}
          onEnter={() => {
            const totalModels = groups.reduce((count, group) => count + group.models.length, 0)
            const firstGroup = groups.find((group) => group.models.length > 0)
            const firstModel = firstGroup?.models[0]
            if (firstGroup && firstModel && totalModels === 1) {
              onSelect(firstGroup.provider.providerId, firstModel)
              setQuery("")
            }
          }}
        />
      </div>

      <Stack className="max-h-[370px] overflow-y-auto overscroll-contain">
        {groups.length === 0 && (
          <Stack padding={3}>
            <Text size="sm" color="secondary">
              {connected.length === 0 ? "No connected providers" : "No matching models"}
            </Text>
          </Stack>
        )}

        {groups.map(({ provider, entry, models }) => (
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
                <ProviderLogo providerId={provider.brandId} name={provider.displayName} size="sm" />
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
                {models.map((id) => {
                  const isActive =
                    selectedProviderId === provider.providerId && selectedModelId === id
                  return (
                    <ListItem
                      key={id}
                      itemKey={id}
                      label={
                        <Text type="code" size="sm" className="break-all">
                          {id}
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
                      onClick={() => {
                        onSelect(provider.providerId, id)
                        setQuery("")
                      }}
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

  return (
    <Popover
      label="Select model and provider"
      placement="above"
      width="380px"
      padding={0}
      isEnabled={!isDisabled && connected.length > 0}
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) setQuery("")
        onOpenChange(open)
      }}
      content={isOpen ? popoverContent : null}
    >
      <Button
        variant="secondary"
        size="sm"
        label="Select model"
        isDisabled={isDisabled || connected.length === 0}
        className="oa-model-trigger min-w-0"
        icon={target ? <span role="img" aria-label="Model ready"><ProviderLogo providerId={target.provider.brandId} name={target.provider.displayName} size="sm" /></span> :
          <StatusDot variant="neutral" label="No model ready" />}

        endContent={<Icon icon={isOpen ? ChevronUpIcon : "chevronDown"} size="xsm" />}
      >
        <Text type="code" size="xsm" className="oa-model-trigger-label truncate">
          {triggerLabel}
        </Text>
      </Button>
    </Popover>
  )
}
