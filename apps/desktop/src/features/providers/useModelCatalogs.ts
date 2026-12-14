import { useCallback, useEffect, useRef, useState } from "react"
import type { SidecarClient } from "../../transport/index.ts"
import type { DiscoveredModelCatalog } from "../../contracts/index.ts"
import type { Catalogs } from "./providerHelpers.ts"

interface InFlightRequest {
  token: symbol
  promise: Promise<DiscoveredModelCatalog | undefined>
}

export const useModelCatalogs = (client: SidecarClient) => {
  const [catalogs, setCatalogs] = useState<Catalogs>({})
  const inFlightRef = useRef(new Map<string, InFlightRequest>())
  const runtimeGenRef = useRef(0)
  const epochsRef = useRef(new Map<string, number>())
  const mountedRef = useRef(true)

  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      runtimeGenRef.current += 1
      inFlightRef.current.clear()
    }
  }, [])

  const loadCatalog = useCallback(
    (providerId: string, refresh = false): Promise<DiscoveredModelCatalog | undefined> => {
      if (!refresh) {
        const existing = inFlightRef.current.get(providerId)
        if (existing) return existing.promise
      }

      const nextEpoch = (epochsRef.current.get(providerId) ?? 0) + (refresh ? 1 : 0)
      epochsRef.current.set(providerId, nextEpoch)
      const capturedGen = runtimeGenRef.current
      const token = Symbol(providerId)

      const isCurrent = () =>
        mountedRef.current &&
        runtimeGenRef.current === capturedGen &&
        (epochsRef.current.get(providerId) ?? 0) === nextEpoch &&
        inFlightRef.current.get(providerId)?.token === token

      setCatalogs((prev) => ({
        ...prev,
        [providerId]: { ...prev[providerId], isLoading: true },
      }))

      const fetchModels = async (): Promise<DiscoveredModelCatalog | undefined> => {
        try {
          const raw = await client.listProviderModels(providerId, refresh)
          if (!isCurrent()) return undefined

          const seen = new Set<string>()
          const uniqueModels = raw.models.filter((model) => {
            if (seen.has(model.id)) return false
            seen.add(model.id)
            return true
          })

          const catalog: DiscoveredModelCatalog = { ...raw, models: uniqueModels }
          setCatalogs((prev) => ({
            ...prev,
            [providerId]: { catalog, isLoading: false },
          }))
          return catalog
        } catch (err) {
          if (!isCurrent()) return undefined
          setCatalogs((prev) => ({
            ...prev,
            [providerId]: {
              ...prev[providerId],
              isLoading: false,
              error: err instanceof Error ? err.message : "Could not load models",
            },
          }))
          return undefined
        } finally {
          if (inFlightRef.current.get(providerId)?.token === token) {
            inFlightRef.current.delete(providerId)
          }
        }
      }

      const promise = fetchModels()
      inFlightRef.current.set(providerId, { token, promise })
      return promise
    },
    [client],
  )

  const clearCatalog = useCallback((providerId: string) => {
    epochsRef.current.set(providerId, (epochsRef.current.get(providerId) ?? 0) + 1)
    inFlightRef.current.delete(providerId)
    setCatalogs((prev) => {
      const next = { ...prev }
      delete next[providerId]
      return next
    })
  }, [])

  const clearAllCatalogs = useCallback(() => {
    runtimeGenRef.current += 1
    epochsRef.current.clear()
    inFlightRef.current.clear()
    setCatalogs({})
  }, [])

  return { catalogs, loadCatalog, clearCatalog, clearAllCatalogs }
}
