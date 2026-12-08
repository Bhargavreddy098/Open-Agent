import { useCallback, useRef, useState } from "react"
import type { SidecarClient } from "./transport/sidecar-client.ts"
import type { DiscoveredModelCatalog, ModelDiscoverySource } from "./types/sidecar.ts"

export type ProvenanceLabel = "Live" | "Cached" | "Static fallback"

export type Catalogs = Readonly<Partial<Record<string, {
  readonly catalog?: DiscoveredModelCatalog
  readonly isLoading: boolean
  readonly error?: string
}>>>

export type LoadCatalog = (
  providerId: string,
  refresh?: boolean,
) => Promise<DiscoveredModelCatalog | undefined>

export const CATALOG_LABELS: Readonly<Record<ModelDiscoverySource, ProvenanceLabel>> = {
  remote: "Live",
  cache: "Cached",
  "static-fallback": "Static fallback",
}

export function provenanceLabel(source: ModelDiscoverySource): ProvenanceLabel {
  return CATALOG_LABELS[source]
}

export function useModelCatalogs(client: SidecarClient) {
  const [catalogs, setCatalogs] = useState<Catalogs>({})
  const requests = useRef(new Map<string, symbol>())

  const loadCatalog = useCallback<LoadCatalog>(async (providerId, refresh = false) => {
    if (requests.current.has(providerId)) return undefined
    const request = Symbol()
    requests.current.set(providerId, request)
    setCatalogs((prev) => ({ ...prev, [providerId]: { ...prev[providerId], isLoading: true } }))
    try {
      const rawCatalog = await client.listProviderModels(providerId, refresh)
      const seenIds = new Set<string>()
      const uniqueModels = rawCatalog.models.filter((model) => {
        if (seenIds.has(model.id)) return false
        seenIds.add(model.id)
        return true
      })
      const catalog: DiscoveredModelCatalog = {
        ...rawCatalog,
        models: uniqueModels,
      }
      if (requests.current.get(providerId) === request) {
        setCatalogs((prev) => ({ ...prev, [providerId]: { catalog, isLoading: false } }))
      }
      return catalog
    } catch (error: unknown) {
      if (requests.current.get(providerId) === request) {
        setCatalogs((prev) => ({
          ...prev,
          [providerId]: {
            ...prev[providerId],
            isLoading: false,
            error: error instanceof Error ? error.message : "Could not load models",
          },
        }))
      }
      return undefined
    } finally {
      if (requests.current.get(providerId) === request) requests.current.delete(providerId)
    }
  }, [client])

  const clearCatalog = useCallback((providerId: string) => {
    requests.current.delete(providerId)
    setCatalogs((prev) => {
      const next = { ...prev }
      delete next[providerId]
      return next
    })
  }, [])

  const clearAllCatalogs = useCallback(() => {
    requests.current.clear()
    setCatalogs({})
  }, [])

  return { catalogs, loadCatalog, clearCatalog, clearAllCatalogs }
}
