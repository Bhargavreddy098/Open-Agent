import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import type { ProviderRosterEntry } from "../roster.ts"
import { type Catalogs, type LoadCatalog } from "../catalogs.ts"
import type { AliasValidationResult } from "../aliases.ts"
import { useState } from "react"
import type { ProviderLoadStatus } from "../../../contracts/index.ts"

interface SettingsModelsTabProps {
  readonly roster: ReadonlyArray<ProviderRosterEntry>
  readonly hasLoadedProviders: boolean
  readonly providerLoadStatus?: ProviderLoadStatus | undefined
  readonly providerLoadError?: string | undefined
  readonly onRetryProviders?: (() => void) | undefined
  readonly onCommitAlias: (providerId: string, raw: string) => AliasValidationResult
  readonly aliasPersistenceWarning?: string | undefined
  readonly onDismissAliasPersistenceWarning?: (() => void) | undefined
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly onUseModelInChat: (providerId: string, modelId: string) => void
  readonly isPreview: boolean
  readonly isRuntimeReady: boolean
}

/** Gateway credentials stay in the sidecar. Manual IDs work without model-list access. */
export function SettingsModelsTab(props: SettingsModelsTabProps): React.JSX.Element {
  const gateway = props.roster[0]
  const entry = props.catalogs.bifrost
  const [model, setModel] = useState("")
  const [alias, setAlias] = useState<string>()
  const [error, setError] = useState<string>()
  const ready = props.isRuntimeReady && gateway?.status === "connected"
  return (
    <Stack id="models-tab" role="tabpanel" aria-label="Models"
      className="min-w-0 flex-1 overflow-y-auto overscroll-contain bg-panel">
      <Stack padding={6} gap={5} className="w-full max-w-settings-form">
        <Text weight="medium">Bifrost gateway</Text>
        {props.isPreview ? <Text>Browser preview</Text> :
          props.providerLoadStatus === "error" ? (
            <Stack gap={2} role="alert">
              <Text>Could not load providers</Text>
              <Text>{props.providerLoadError}</Text>
              {props.onRetryProviders && <Button label="Retry" onClick={props.onRetryProviders} />}
            </Stack>
          ) : !ready ? (
            <Text>{props.hasLoadedProviders ? "Bifrost is unavailable." : "Loading gateway?"}</Text>
          ) : (
            <>
              <Text>Manage provider keys and routing in Bifrost. Choose a model below or enter its full gateway ID.</Text>
              <TextInput label="Gateway display name" value={alias ?? gateway.displayName}
                onChange={setAlias} onBlur={() => {
                  if (alias === undefined) return
                  const result = props.onCommitAlias("bifrost", alias)
                  setError(result.ok ? undefined : result.error)
                  if (result.ok) setAlias(undefined)
                }} />
              {error && <Text role="alert">{error}</Text>}
              {props.aliasPersistenceWarning && (
                <Stack role="alert">
                  <Text>{props.aliasPersistenceWarning}</Text>
                  {props.onDismissAliasPersistenceWarning && <Button label="Dismiss" onClick={props.onDismissAliasPersistenceWarning} />}
                </Stack>
              )}
              <TextInput label="Model ID" placeholder="provider/model" value={model} onChange={setModel} />
              <Button label="Use in chat" isDisabled={!model.trim()}
                onClick={() => props.onUseModelInChat("bifrost", model.trim())} />
              <Button label="Refresh models" variant="ghost" isLoading={entry?.isLoading ?? false}
                onClick={() => void props.loadCatalog("bifrost", true)} />
              {entry?.error && <Text role="alert">{entry.error}</Text>}
              {entry?.catalog?.models.length === 0 && <Text>No models returned.</Text>}
              {entry?.catalog?.models.map(({ id }) => (
                <Button key={id} label={id} variant="ghost" onClick={() => props.onUseModelInChat("bifrost", id)} />
              ))}
            </>
          )}
      </Stack>
    </Stack>
  )
}
