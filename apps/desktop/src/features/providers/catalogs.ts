import { useCallback, useEffect, useRef, useState } from "react"
import type { SidecarClient } from "../../transport/index.ts"
import type { DiscoveredModelCatalog, ModelDiscoverySource } from "../../contracts/index.ts"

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

interface InFlightCatalogRequest {
  readonly token: symbol
  readonly promise: Promise<DiscoveredModelCatalog | undefined>
}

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
  const inFlightRef = useRef(new Map<string, InFlightCatalogRequest>())
  const runtimeGenerationRef = useRef(0)
  const providerEpochsRef = useRef(new Map<string, number>())
  const mountedRef = useRef(true)

  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      runtimeGenerationRef.current += 1
      inFlightRef.current.clear()
    }
  }, [])

  const loadCatalog = useCallback<LoadCatalog>(
    (providerId, refresh = false) => {
      if (!refresh) {
        const active = inFlightRef.current.get(providerId)
        if (active) {
          return active.promise
        }
      }

      const nextEpoch = (providerEpochsRef.current.get(providerId) ?? 0) + (refresh ? 1 : 0)
      providerEpochsRef.current.set(providerId, nextEpoch)
      const capturedRuntimeGen = runtimeGenerationRef.current
      const token = Symbol(providerId)

      const isCurrent = (): boolean =>
        mountedRef.current &&
        runtimeGenerationRef.current === capturedRuntimeGen &&
        (providerEpochsRef.current.get(providerId) ?? 0) === nextEpoch &&
        inFlightRef.current.get(providerId)?.token === token

      setCatalogs((prev) => ({
        ...prev,
        [providerId]: { ...prev[providerId], isLoading: true },
      }))

      const promise = (async (): Promise<DiscoveredModelCatalog | undefined> => {
        try {
          const rawCatalog = await client.listProviderModels(providerId, refresh)
          if (!isCurrent()) {
            return undefined
          }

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
          setCatalogs((prev) => ({
            ...prev,
            [providerId]: { catalog, isLoading: false },
          }))
          return catalog
        } catch (error: unknown) {
          if (!isCurrent()) {
            return undefined
          }
          setCatalogs((prev) => ({
            ...prev,
            [providerId]: {
              ...prev[providerId],
              isLoading: false,
              error: error instanceof Error ? error.message : "Could not load models",
            },
          }))
          return undefined
        } finally {
          if (inFlightRef.current.get(providerId)?.token === token) {
            inFlightRef.current.delete(providerId)
          }
        }
      })()

      inFlightRef.current.set(providerId, { token, promise })
      return promise
    },
    [client],
  )

  const clearCatalog = useCallback((providerId: string) => {
    providerEpochsRef.current.set(providerId, (providerEpochsRef.current.get(providerId) ?? 0) + 1)
    inFlightRef.current.delete(providerId)
    setCatalogs((prev) => {
      const next = { ...prev }
      delete next[providerId]
      return next
    })
  }, [])

  const clearAllCatalogs = useCallback(() => {
    runtimeGenerationRef.current += 1
    providerEpochsRef.current.clear()
    inFlightRef.current.clear()
    setCatalogs({})
  }, [])

  return { catalogs, loadCatalog, clearCatalog, clearAllCatalogs }
}
