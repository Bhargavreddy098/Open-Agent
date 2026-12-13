import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"

export function CustomProviderForm(props: {
  id: string
  fixed: boolean
  busy?: boolean
  change: (id: string) => void
  type: "openai" | "anthropic"
  choose: (type: "openai" | "anthropic") => void
}) {
  return <Stack gap={2}>
    <TextInput label="Provider identifier" isReadOnly={props.fixed} isDisabled={!!props.busy} value={props.id} onChange={props.change} />
    <Text type="label">Compatible API</Text>
    <Stack direction="horizontal" gap={2}>
      {(["openai", "anthropic"] as const).map(type =>
        <Button key={type} label={type === "openai" ? "OpenAI" : "Anthropic"}
          aria-pressed={type === props.type} variant={type === props.type ? "primary" : "ghost"}
          isDisabled={!!props.busy} onClick={() => props.choose(type)} />)}
    </Stack>
  </Stack>
}
