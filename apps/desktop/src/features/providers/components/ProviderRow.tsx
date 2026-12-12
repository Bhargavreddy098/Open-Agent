import { Button } from "@astryxdesign/core/Button"
import { Text } from "@astryxdesign/core/Text"

interface ProviderRowProps {
    readonly name: string
    readonly description?: string
    readonly selected?: boolean
    readonly disabled?: boolean
    readonly connected?: boolean
    readonly onClick: () => void
}

export function ProviderRow({
    name,
    description,
    selected = false,
    disabled = false,
    connected = false,
    onClick,
}: ProviderRowProps): React.JSX.Element {
    const initials = name
        .trim()
        .split(/\s+/)
        .map(word => word.charAt(0))
        .join("")
        .slice(0, 2)
        .toUpperCase()

    return (
        <Button
            label={name}
            variant={selected ? "secondary" : "ghost"}
            size="sm"
            aria-pressed={selected}
            isDisabled={disabled}
            onClick={onClick}
            className="w-full min-w-0"
        >
            <span className="flex w-full min-w-0 items-center gap-2.5 text-left">
                <span
                    aria-hidden="true"
                    className="
            flex size-7 shrink-0
            items-center justify-center
            rounded-field border border-line
            bg-card text-xs font-semibold
          "
                >
                    {initials}
                </span>

                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="truncate text-sm font-medium">
                        {name}
                    </span>

                    {description && (
                        <Text size="xsm" color="secondary">
                            {description}
                        </Text>
                    )}
                </span>

                {connected ? (
                    <span
                        aria-label="Connected"
                        className="size-2 shrink-0 rounded-full bg-green-500"
                    />
                ) : (
                    <span
                        aria-hidden="true"
                        className="shrink-0 text-secondary"
                    >
                        ›
                    </span>
                )}
            </span>
        </Button>
    )
}