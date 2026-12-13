import { Button } from "@astryxdesign/core/Button"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useState } from "react"
import { ProviderLogo } from "../../../components/index.ts"
import type { ProviderConnection } from "../contracts.ts"
import type { Catalogs, LoadCatalog } from "../catalogs.ts"
import type { ConnectionControls } from "../useProviderConnections.ts"

interface ProviderDetailsProps {
  readonly connection: ProviderConnection
  readonly catalog: Catalogs[string]
  readonly controls: ConnectionControls
  readonly loadCatalog: LoadCatalog
  readonly onSelectModel: (id: string, model: string) => void
  readonly onRotate: () => void
}

/** Connection-specific actions. Key ownership and mutations remain in the service. */
export function ProviderDetails({ connection, catalog, controls, loadCatalog, onSelectModel,
  onRotate }: ProviderDetailsProps): React.JSX.Element {
  const [expanded, setExpanded] = useState(false)
  const [query, setQuery] = useState("")
  const [confirm, setConfirm] = useState(false)
  const models = catalog?.catalog?.models ?? []
  const active = connection.status === "connected"
  const stale = !!catalog?.error || !!catalog?.catalog?.stale || !!connection.stale
  const loading = !!catalog?.isLoading
  const visibleModels = models.filter(model => model.id.toLowerCase().includes(query.trim().toLowerCase()))

  const change = (action: "disconnect" | "recover"): void => {
    setConfirm(false)
    void controls.mutate(() => controls.client.changeConnection(connection.id, action))
  }

  return (
    <Stack gap={5}>
      <header className="oa-detail-header">
        <ProviderLogo providerId={connection.providerId} name={connection.displayName} size="lg" />
        <div className="min-w-0 flex-1">
          <h2 className="oa-section-title break-words">{connection.displayName}</h2>
          <div className="flex flex-wrap items-center gap-2">
            <Text size="xsm" color="secondary">{connection.providerId}</Text>
            <StatusDot variant={active ? "success" : "warning"} label={connection.status} />
            <Text size="xsm" color="secondary">{active ? "Connected" : connection.status}</Text>
          </div>
        </div>
      </header>

      {active && <>
        <div className="oa-model-summary">
          <Stack gap={1}>
            <Text size="sm" color="secondary">Available models</Text>
            <span className="oa-stat-number">{models.length}</span>
            <Text size="xsm" color="secondary">{loading ? "Refreshing catalog…" : stale ? "Catalog needs a refresh" : "Discovered for this connection"}</Text>
          </Stack>
          <Button label="Refresh models" size="sm" variant="secondary" isLoading={loading}
            isDisabled={controls.busy} onClick={() => void loadCatalog(connection.id, true)} />
        </div>
        {stale && <div role="alert" className="oa-inline-notice">Model list is stale. Refresh before selecting a model.</div>}
        <Stack gap={3}>
          <div className="flex items-center justify-between gap-2">
            <Text type="label" weight="medium">Model catalog</Text>
            <Button label={expanded ? "Hide models" : "Show models"} variant="ghost" size="sm"
              aria-expanded={expanded} onClick={() => setExpanded(value => !value)} />
          </div>
          {expanded && <Stack gap={2}>
            <TextInput label="Search provider models" isLabelHidden placeholder="Search models…" type="search"
              size="sm" value={query} onChange={setQuery} />
            <div className="oa-model-list">
              {visibleModels.length === 0 && <div className="p-3"><Text size="sm" color="secondary">
                {loading ? "Loading models…" : models.length ? "No matching models" : "No models returned."}
              </Text></div>}
              {visibleModels.map(model => <Button key={model.id} label={model.id} variant="ghost" size="sm"
                isDisabled={stale || loading || controls.busy} className="oa-model-row w-full min-w-0"
                onClick={() => onSelectModel(connection.id, model.id)}>
                <span className="block w-full break-all text-left text-sm">{model.id}</span>
              </Button>)}
            </div>
          </Stack>}
        </Stack>
        <Stack gap={3} className="border-t border-line pt-4">
          <Text type="label" weight="medium">Connection management</Text>
          <Text size="sm" color="secondary">Replace credentials or remove access to this connection.</Text>
          <Stack direction="horizontal" gap={2} className="flex-wrap">
            {!connection.cleanupPending && <Button label="Rotate key" variant="secondary" size="sm"
              isDisabled={controls.busy} onClick={onRotate} />}
            <Button label="Disconnect" variant="ghost" size="sm" isDisabled={controls.busy}
              onClick={() => setConfirm(true)} />
          </Stack>
          {confirm && <Stack gap={3} className="oa-inline-notice">
            <Text weight="medium">Disconnect provider?</Text>
            <Text size="sm">Revoke this connection’s keys and remove its models?</Text>
            <Stack direction="horizontal" gap={2} className="flex-wrap">
              <Button label="Confirm disconnect" isDisabled={controls.busy} onClick={() => change("disconnect")} />
              <Button label="Cancel" variant="ghost" onClick={() => setConfirm(false)} />
            </Stack>
          </Stack>}
        </Stack>
      </>}
      {(!active || connection.cleanupPending) && <Stack gap={2}>
        <Text size="sm" color="secondary">This connection needs attention before its credentials can be used safely.</Text>
        <Button label="Retry credential cleanup" isLoading={controls.busy} onClick={() => change("recover")} />
      </Stack>}
    </Stack>
  )
}
