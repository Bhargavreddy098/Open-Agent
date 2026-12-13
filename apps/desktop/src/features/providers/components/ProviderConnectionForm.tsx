import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"

import { useState } from "react"
import { ProviderLogo } from "../../../components/index.ts"

import type { CatalogProvider } from "../contracts.ts"
import type { ConnectionControls } from "../useProviderConnections.ts"

import { validateForm } from "../schemas.ts"
import { CustomProviderForm } from "./CustomProviderForm.tsx"

interface ProviderConnectionFormProps {
  readonly provider: CatalogProvider
  readonly controls: ConnectionControls
  readonly rotation: string | undefined
  readonly close: () => void
}

export function ProviderConnectionForm({
  provider,
  controls,
  rotation,
  close,
}: ProviderConnectionFormProps): React.JSX.Element {
  const [providerId, setId] = useState(provider.id)
  const [displayName, setName] = useState(provider.displayName)
  const [apiKey, setKey] = useState("")
  const [baseURL, setURL] = useState("")
  const [type, setType] = useState<"openai" | "anthropic">("openai")
  const [error, setError] = useState<string>()

  const custom = provider.kind === "custom"

  async function submit(): Promise<void> {
    if (controls.busy) return

    const input = {
      providerId,
      displayName,
      apiKey,

      ...(baseURL.trim()
        ? { baseURL: baseURL.trim() }
        : {}),

      ...(custom
        ? { customBaseProvider: type }
        : {}),
    }

    const invalid = rotation
      ? !apiKey.trim()
        ? "Enter a new key."
        : undefined
      : validateForm(input)

    setError(invalid)

    if (invalid) return

    setKey("")

    const ok = await controls.mutate(() =>
      rotation
        ? controls.client.changeConnection(
          rotation,
          "rotate",
          apiKey,
        )
        : controls.client.connectProvider(input),
    )

    if (ok || !rotation) {
      close()
    }
  }

  return (
    <Stack
      gap={5}
      aria-busy={controls.busy}
      className="oa-connection-form w-full max-w-settings-form"
    >
      <header className="oa-detail-header">
        <ProviderLogo providerId={provider.id} name={provider.displayName || "Custom provider"} size="lg" />
        <Stack gap={1} className="min-w-0">
          <h2 className="oa-section-title break-words">{provider.displayName || "Custom provider"}</h2>
          <Text size="sm" color="secondary">{rotation ? "Replace the API key for this connection." : "Provider configuration"}</Text>
        </Stack>
      </header>

      <Stack gap={4}>
        {!rotation && (
          <>
            {custom && (
              <CustomProviderForm
                id={providerId}
                fixed={!!provider.id}
                busy={controls.busy}
                change={setId}
                type={type}
                choose={setType}
              />
            )}

            <TextInput
              label="Display name"
              value={displayName}
              onChange={setName}
              isDisabled={controls.busy}
            />

            <Stack gap={1}>
              <TextInput
                label="Base URL"
                type="url"
                placeholder={
                  custom
                    ? "https://example.com"
                    : "Provider default"
                }
                isOptional={!custom}
                value={baseURL}
                onChange={setURL}
                isDisabled={controls.busy}
              />

              <Text
                size="xsm"
                color="secondary"
              >
                {custom
                  ? "Enter the provider’s upstream HTTPS origin or documented base URL."
                  : "Leave empty to use the provider default."}
              </Text>
            </Stack>
          </>
        )}

        <Stack gap={1}>
          <TextInput
            type="password"
            autoComplete="off"
            label="API key"
            value={apiKey}
            onChange={setKey}
            isDisabled={controls.busy}
          />

          <Text
            size="xsm"
            color="secondary"
          >
            Your API key is sent to the local runtime
            and is not saved in browser storage.
          </Text>
        </Stack>
      </Stack>

      {error && (
        <div
          role="alert"
          className="oa-inline-notice"
        >
          {error}
        </div>
      )}

      <div className="border-t border-line pt-4">
        <Stack gap={3}>
          <Stack
            direction="horizontal"
            gap={2}
            className="flex-wrap"
          >
            <Button
              label={
                rotation
                  ? "Replace key"
                  : "Connect & Fetch Models"
              }
              isLoading={controls.busy}
              isDisabled={!apiKey.trim()}
              onClick={() => void submit()}
            />

            <Button
              variant="ghost"
              label="Cancel"
              isDisabled={controls.busy}
              onClick={close}
            />
          </Stack>

          {controls.busy && (
            <Text
              role="status"
              size="sm"
              color="secondary"
            >
              {rotation
                ? "Replacing credentials…"
                : "Connecting and discovering models…"}
            </Text>
          )}
        </Stack>
      </div>
    </Stack>
  )
}