import { useCallback, useRef, useState } from "react"
import type { SidecarClient } from "./transport/sidecar-client.ts"
import type { DiscoveredModelCatalog } from "./types/sidecar.ts"

export type Catalogs = Readonly<Partial<Record<string, {
  readonly catalog?: DiscoveredModelCatalog
  readonly isLoading: boolean
  readonly error?: string
}>>>

export type LoadCatalog = (
  providerId: string,
  refresh?: boolean,
) => Promise<DiscoveredModelCatalog | undefined>

export const CATALOG_LABELS = {
  remote: "Live",
  cache: "Cached · 5 min",
  "static-fallback": "Static fallback",
} as const

export function useModelCatalogs(client: SidecarClient) {
  const [catalogs, setCatalogs] = useState<Catalogs>({})
  const requests = useRef(new Map<string, symbol>())

  const loadCatalog = useCallback<LoadCatalog>(async (providerId, refresh = false) => {
    if (requests.current.has(providerId)) return undefined
    const request = Symbol()
    requests.current.set(providerId, request)
    setCatalogs((prev) => ({ ...prev, [providerId]: { ...prev[providerId], isLoading: true } }))
    try {
      const catalog = await client.listProviderModels(providerId, refresh)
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

  return { catalogs, loadCatalog, clearCatalog }
}
