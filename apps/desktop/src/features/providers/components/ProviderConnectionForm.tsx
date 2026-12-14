import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useState } from "react"
import { ProviderLogo } from "../../../components/index.ts"
import { validateForm, type CatalogProvider, type ConnectionInput } from "../providerHelpers.ts"
import type { ConnectionControls } from "../useProviders.ts"
import { CustomProviderForm, type CustomBaseProvider } from "./CustomProviderForm.tsx"

interface ProviderConnectionFormProps {
  provider: CatalogProvider
  controls: ConnectionControls
  rotation: string | undefined
  onClose: () => void
}

export const ProviderConnectionForm = ({
  provider,
  controls,
  rotation,
  onClose,
}: ProviderConnectionFormProps) => {
  const [providerId, setProviderId] = useState(provider.id)
  const [displayName, setDisplayName] = useState(provider.displayName)
  const [apiKey, setApiKey] = useState("")
  const [baseURL, setBaseURL] = useState("")
  const [customBaseProvider, setCustomBaseProvider] = useState<CustomBaseProvider>("openai")
  const [formError, setFormError] = useState("")

  const isCustomProvider = provider.kind === "custom"
  const isRotation = Boolean(rotation)

  const handleSubmit = async () => {
    if (controls.busy) return

    const trimmedBaseUrl = baseURL.trim()
    const input: ConnectionInput = {
      providerId,
      displayName,
      apiKey,
      ...(trimmedBaseUrl ? { baseURL: trimmedBaseUrl } : {}),
      ...(isCustomProvider ? { customBaseProvider } : {}),
    }

    let validationError: string | undefined
    if (rotation) {
      if (!apiKey.trim()) {
        validationError = "Enter a new key."
      }
    } else {
      validationError = validateForm(input)
    }

    if (validationError) {
      setFormError(validationError)
      return
    }

    setFormError("")
    const submittedKey = apiKey
    setApiKey("")

    const ok = await controls.mutate(() =>
      rotation
        ? controls.client.changeConnection(rotation, "rotate", submittedKey)
        : controls.client.connectProvider({ ...input, apiKey: submittedKey }),
    )

    if (ok || !rotation) {
      onClose()
    }
  }

  return (
    <Stack
      gap={5}
      aria-busy={controls.busy}
      className="oa-connection-form w-full max-w-settings-form"
    >
      <header className="oa-detail-header">
        <ProviderLogo
          providerId={provider.id}
          name={provider.displayName || "Custom provider"}
          size="lg"
        />
        <Stack gap={1} className="min-w-0">
          <h2 className="oa-section-title break-words">
            {provider.displayName || "Custom provider"}
          </h2>
          <Text size="sm" color="secondary">
            {isRotation
              ? "Replace the API key for this connection."
              : "Provider configuration"}
          </Text>
        </Stack>
      </header>

      <Stack gap={4}>
        {!isRotation && (
          <>
            {isCustomProvider && (
              <CustomProviderForm
                providerId={providerId}
                isFixed={Boolean(provider.id)}
                isBusy={controls.busy}
                onProviderIdChange={setProviderId}
                baseProvider={customBaseProvider}
                onBaseProviderChange={setCustomBaseProvider}
              />
            )}

            <TextInput
              label="Display name"
              value={displayName}
              onChange={setDisplayName}
              isDisabled={controls.busy}
            />

            <Stack gap={1}>
              <TextInput
                label="Base URL"
                type="url"
                placeholder={isCustomProvider ? "https://example.com" : "Provider default"}
                isOptional={!isCustomProvider}
                value={baseURL}
                onChange={setBaseURL}
                isDisabled={controls.busy}
              />

              <Text size="xsm" color="secondary">
                {isCustomProvider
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
            onChange={setApiKey}
            isDisabled={controls.busy}
          />

          <Text size="xsm" color="secondary">
            Your API key is sent to the local runtime and is not saved in browser storage.
          </Text>
        </Stack>
      </Stack>

      {formError && (
        <div role="alert" className="oa-inline-notice">
          {formError}
        </div>
      )}

      <div className="border-t border-line pt-4">
        <Stack gap={3}>
          <Stack direction="horizontal" gap={2} className="flex-wrap">
            <Button
              label={isRotation ? "Replace key" : "Connect & Fetch Models"}
              isLoading={controls.busy}
              isDisabled={!apiKey.trim()}
              onClick={() => void handleSubmit()}
            />

            <Button
              variant="ghost"
              label="Cancel"
              isDisabled={controls.busy}
              onClick={onClose}
            />
          </Stack>

          {controls.busy && (
            <Text role="status" size="sm" color="secondary">
              {isRotation
                ? "Replacing credentials…"
                : "Connecting and discovering models…"}
            </Text>
          )}
        </Stack>
      </div>
    </Stack>
  )
}
