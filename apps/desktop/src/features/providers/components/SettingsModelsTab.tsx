import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"

import { ProviderList } from "./ProviderList.tsx"

import type { ConnectionControls } from "../useProviderConnections.ts"
import type { ProviderRosterEntry } from "../roster.ts"
import type { Catalogs, LoadCatalog } from "../catalogs.ts"
import type { AliasValidationResult } from "../aliases.ts"
import type { ProviderLoadStatus } from "../../../contracts/index.ts"

interface SettingsModelsTabProps {
  readonly controls?: ConnectionControls | undefined
  readonly roster: ReadonlyArray<ProviderRosterEntry>
  readonly hasLoadedProviders: boolean
  readonly providerLoadStatus?: ProviderLoadStatus | undefined
  readonly providerLoadError?: string | undefined
  readonly onRetryProviders?: (() => void) | undefined

  readonly onCommitAlias: (
    providerId: string,
    raw: string,
  ) => AliasValidationResult

  readonly aliasPersistenceWarning?: string | undefined

  readonly onDismissAliasPersistenceWarning?:
  (() => void) | undefined

  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog

  readonly onUseModelInChat: (
    providerId: string,
    modelId: string,
  ) => void

  readonly isPreview: boolean
  readonly isRuntimeReady: boolean
}

export function SettingsModelsTab(
  props: SettingsModelsTabProps,
): React.JSX.Element {
  return (
    <Stack
      id="models-tab"
      role="tabpanel"
      aria-label="Models & Providers"
      className="
        @container/providers
        h-full min-h-0 min-w-0 flex-1
        overflow-y-auto overscroll-contain
        bg-panel
        @min-[650px]/providers:overflow-hidden
      "
    >
      <div
        className="
          flex min-h-0 min-w-0 flex-1
          flex-col gap-5 p-5
        "
      >
        <header className="shrink-0 pr-10">
          <Stack gap={1}>
            <Text
              as="h1"
              weight="semibold"
            >
              Models &amp; Providers
            </Text>

            <Text
              size="sm"
              color="secondary"
            >
              Manage your AI providers, credentials
              and available models.
            </Text>
          </Stack>
        </header>

        {props.isPreview ? (
          <Stack gap={2}>
            <Text>Browser preview</Text>

            <Text color="secondary">
              Open the desktop app to manage
              connections securely.
            </Text>
          </Stack>
        ) : props.providerLoadStatus === "error" ? (
          <Stack
            role="alert"
            gap={3}
          >
            <Text weight="medium">
              Could not load providers
            </Text>

            <Text color="secondary">
              {props.providerLoadError}
            </Text>

            {props.onRetryProviders && (
              <Button
                label="Retry"
                onClick={props.onRetryProviders}
              />
            )}
          </Stack>
        ) : props.isRuntimeReady && props.controls ? (
          <ProviderList
            controls={props.controls}
            catalogs={props.catalogs}
            loadCatalog={props.loadCatalog}
            select={props.onUseModelInChat}
          />
        ) : (
          <Text
            role="status"
            color="secondary"
          >
            Waiting for the desktop runtime…
          </Text>
        )}
      </div>
    </Stack>
  )
}