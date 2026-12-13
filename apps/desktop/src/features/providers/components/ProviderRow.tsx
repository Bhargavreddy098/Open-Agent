import { Button } from "@astryxdesign/core/Button"
import { Text } from "@astryxdesign/core/Text"
import { ProviderLogo } from "../../../components/index.ts"

interface ProviderRowProps {
  readonly providerId: string
  readonly name: string
  readonly description?: string | undefined
  readonly selected?: boolean
  readonly disabled?: boolean
  readonly connected?: boolean
  readonly onClick?: (() => void) | undefined
}

/** Accessible row using Astryx's pressable, label and disabled-state contract. */
export function ProviderRow({ providerId, name, description, selected = false, disabled = false,
  connected = false, onClick }: ProviderRowProps): React.JSX.Element {
  return (
    <Button
      label={name}
      variant={selected ? "secondary" : "ghost"}
      size="sm"
      aria-pressed={selected}
      isDisabled={disabled}
      {...(onClick ? { onClick } : {})}
      icon={<ProviderLogo providerId={providerId} name={name} />}
      endContent={connected ? <span className="oa-connected-dot" aria-label="Connected" /> :
        <span aria-hidden="true" className="text-secondary">›</span>}
      className="oa-provider-row w-full min-w-0"
    >
      <span className="flex min-w-0 flex-1 flex-col text-left">
        <span className="truncate text-sm font-medium">{name}</span>
        {description && <Text size="xsm" color="secondary">{description}</Text>}
      </span>
    </Button>
  )
}
