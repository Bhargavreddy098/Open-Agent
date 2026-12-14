import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"

export type CustomBaseProvider = "openai" | "anthropic"

interface CustomProviderFormProps {
  providerId: string
  isFixed: boolean
  isBusy?: boolean
  onProviderIdChange: (providerId: string) => void
  baseProvider: CustomBaseProvider
  onBaseProviderChange: (baseProvider: CustomBaseProvider) => void
}

const BASE_PROVIDER_OPTIONS: ReadonlyArray<{
  value: CustomBaseProvider
  label: string
}> = [
  { value: "openai", label: "OpenAI" },
  { value: "anthropic", label: "Anthropic" },
]

export const CustomProviderForm = ({
  providerId,
  isFixed,
  isBusy = false,
  onProviderIdChange,
  baseProvider,
  onBaseProviderChange,
}: CustomProviderFormProps) => {
  return (
    <Stack gap={2}>
      <TextInput
        label="Provider identifier"
        isReadOnly={isFixed}
        isDisabled={isBusy}
        value={providerId}
        onChange={onProviderIdChange}
      />

      <Text type="label">Compatible API</Text>

      <Stack direction="horizontal" gap={2}>
        {BASE_PROVIDER_OPTIONS.map((option) => {
          const isSelected = option.value === baseProvider
          return (
            <Button
              key={option.value}
              label={option.label}
              aria-pressed={isSelected}
              variant={isSelected ? "primary" : "ghost"}
              isDisabled={isBusy}
              onClick={() => onBaseProviderChange(option.value)}
            />
          )
        })}
      </Stack>
    </Stack>
  )
}
