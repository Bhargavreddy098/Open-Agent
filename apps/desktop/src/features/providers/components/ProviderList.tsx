import { Button } from "@astryxdesign/core/Button"
import { Icon } from "@astryxdesign/core/Icon"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useState } from "react"
import { PlusIcon, ProviderLogo } from "../../../components/index.ts"
import type { CatalogProvider } from "../contracts.ts"
import type { ConnectionControls } from "../useProviderConnections.ts"
import { useProviderCatalog } from "../useProviderCatalog.ts"
import { supportsKey } from "../schemas.ts"
import type { Catalogs, LoadCatalog } from "../catalogs.ts"
import { ProviderConnectionForm } from "./ProviderConnectionForm.tsx"
import { ProviderDetails } from "./ProviderDetails.tsx"
import { ProviderRow } from "./ProviderRow.tsx"

interface ProviderListProps {
  readonly controls: ConnectionControls
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly select: (id: string, model: string) => void
}
interface ActiveForm {
  readonly provider: CatalogProvider
  readonly rotation?: string
}

const NEW_CUSTOM_PROVIDER: CatalogProvider = { id: "", displayName: "", kind: "custom", configured: false }

function SectionLabel({ label, count }: { readonly label: string; readonly count: number }) {
  return <div className="oa-list-section-label"><span>{label}</span><span className="oa-count">{count}</span></div>
}

export function ProviderList({ controls, catalogs, loadCatalog, select }: ProviderListProps): React.JSX.Element {
  const catalog = useProviderCatalog(controls.client, true)
  const [query, setQuery] = useState("")
  const [form, setForm] = useState<ActiveForm>()
  const [selectedId, setSelectedId] = useState<string>()
  const [showAdditional, setShowAdditional] = useState(false)
  const search = query.trim().toLowerCase()
  const matches = (name: string): boolean => name.toLowerCase().includes(search)
  const connected = controls.connections.filter(c => matches(`${c.displayName} ${c.providerId}`))
  const existingIds = new Set(controls.connections.map(c => c.providerId))
  const available = catalog.providers?.filter(p => matches(`${p.displayName} ${p.id}`) && !existingIds.has(p.id))
  const supported = available?.filter(supportsKey) ?? []
  const additional = available?.filter(p => !supportsKey(p)) ?? []
  const selected = form ? undefined : controls.connections.find(c => c.id === selectedId) ?? controls.connections[0]
  const additionalOpen = !!search || showAdditional

  const openProvider = (provider: CatalogProvider) => {
    setSelectedId(undefined)
    setForm({ provider })
  }
  const openConnection = (id: string) => {
    setForm(undefined)
    setSelectedId(id)
  }

  return (
    <div className="oa-provider-layout grid min-h-0 min-w-0 flex-1 grid-cols-1 gap-4 @min-[650px]/providers:grid-cols-[220px_minmax(0,1fr)]">
      <aside aria-label="Providers" className="oa-provider-rail">
        <div className="oa-provider-rail-top">
          <TextInput label="Search providers" isLabelHidden placeholder="Search providers…" type="search"
            startIcon="search" size="sm" value={query} onChange={setQuery} />
          <Button
            label="Add Custom Provider"
            variant="secondary"
            size="sm"
            width="100%"
            icon={<Icon icon={PlusIcon} size="sm" />}
            isDisabled={controls.busy}
            className="justify-start"
            onClick={() => openProvider(NEW_CUSTOM_PROVIDER)}
          />
        </div>
        <div className="oa-provider-list-scroll min-h-0 max-h-72 flex-1 overflow-y-auto overscroll-contain @min-[650px]/providers:max-h-none">
          <section className="flex flex-col gap-1">
            <SectionLabel label="Connected providers" count={connected.length} />
            {!connected.length && <div className="px-2 py-2"><Text size="sm" color="secondary">
              {search ? "No matching connections" : "No connections yet."}
            </Text></div>}
            {connected.map(c => <ProviderRow key={c.id} providerId={c.providerId} name={c.displayName}
              description={c.status === "connected" ? `${catalogs[c.id]?.catalog?.models.length ?? c.modelIds.length} models` : c.status}
              connected={c.status === "connected"} selected={selected?.id === c.id || form?.rotation === c.id}
              disabled={controls.busy} onClick={() => openConnection(c.id)} />)}
          </section>
          <section className="oa-provider-group flex flex-col gap-1">
            <SectionLabel label="Available providers" count={supported.length} />
            {catalog.failed ? <Button label="Retry provider catalog" variant="ghost" size="sm" onClick={catalog.retry} /> :
              !available ? <Text role="status" color="secondary" size="sm">Loading providers…</Text> :
              !available.length ? <Text color="secondary" size="sm">No matching providers</Text> :
              supported.map(p => <ProviderRow key={p.id} providerId={p.id} name={p.displayName}
                selected={form?.provider.id === p.id && !form.rotation} disabled={controls.busy}
                onClick={() => openProvider(p)} />)}
          </section>
          {!!additional.length && <section className="oa-provider-group flex flex-col gap-1">
            <Button label={`Additional setup required (${additional.length})`} variant="ghost" size="sm"
              aria-expanded={additionalOpen} endContent={<Icon icon={additionalOpen ? "chevronDown" : "chevronRight"} size="sm" />}
              onClick={() => setShowAdditional(value => !value)} isDisabled={!!search} />
            {additionalOpen && <>
              <Text size="xsm" color="secondary">These providers need authentication or setup not available in this build.</Text>
              {additional.map(p => <ProviderRow key={p.id} providerId={p.id} name={p.displayName}
                disabled />)}
            </>}
          </section>}
        </div>
      </aside>

      <section aria-label="Provider details" className="oa-provider-details min-h-0 min-w-0 overflow-y-auto overscroll-contain">
        {controls.error && <div role="alert" className="oa-inline-notice mb-4">{controls.error}</div>}
        {form ? <ProviderConnectionForm key={form.rotation ? `rotation-${form.rotation}` : `provider-${form.provider.id}`}
          provider={form.provider} rotation={form.rotation} controls={controls} close={() => setForm(undefined)} /> :
          selected ? <ProviderDetails key={selected.id} connection={selected} catalog={catalogs[selected.id]}
            controls={controls} loadCatalog={loadCatalog} onSelectModel={select}
            onRotate={() => setForm({ provider: { id: selected.providerId, displayName: selected.displayName,
              kind: selected.kind, configured: true }, rotation: selected.id })} /> :
            <Stack gap={4} align="center" justify="center" className="oa-provider-empty text-center">
              <div className="oa-logo-cluster" aria-hidden="true">
                <ProviderLogo providerId="anthropic" name="Anthropic" size="lg" />
                <ProviderLogo providerId="openai" name="OpenAI" size="lg" />
                <ProviderLogo providerId="gemini" name="Gemini" size="lg" />
              </div>
              <h2 className="oa-section-title">Select a provider</h2>
              <Text color="secondary" size="sm">Connect an AI provider using your own API key, then choose from its discovered models.</Text>
              <div className="oa-steps">
                <span>01 · Select</span><span>02 · Connect</span><span>03 · Choose model</span>
              </div>
            </Stack>}
      </section>
    </div>
  )
}
