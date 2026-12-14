import { Button } from "@astryxdesign/core/Button"
import { Text } from "@astryxdesign/core/Text"
import { ProviderLogo } from "../../../components/index.ts"

interface ProviderRowProps {
  providerId: string
  name: string
  description?: string | undefined
  selected?: boolean
  disabled?: boolean
  connected?: boolean
  onClick?: (() => void) | undefined
}

export const ProviderRow = ({
  providerId,
  name,
  description,
  selected = false,
  disabled = false,
  connected = false,
  onClick,
}: ProviderRowProps) => {
  const endIndicator = connected ? (
    <span className="oa-connected-dot" aria-label="Connected" />
  ) : (
    <span aria-hidden="true" className="text-secondary">
      ›
    </span>
  )

  return (
    <Button
      label={name}
      variant={selected ? "secondary" : "ghost"}
      size="sm"
      aria-pressed={selected}
      isDisabled={disabled}
      {...(onClick ? { onClick } : {})}
      icon={<ProviderLogo providerId={providerId} name={name} />}
      endContent={endIndicator}
      className="oa-provider-row w-full min-w-0"
    >
      <span className="flex min-w-0 flex-1 flex-col text-left">
        <span className="truncate text-sm font-medium">{name}</span>
        {description && (
          <Text size="xsm" color="secondary">
            {description}
          </Text>
        )}
      </span>
    </Button>
  )
}
