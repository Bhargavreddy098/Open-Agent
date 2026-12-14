import { useCallback, useEffect, useRef, useState } from "react"
import type { SidecarClient } from "../../transport/index.ts"
import type { ProviderLoadStatus, ProviderSummary } from "../../contracts/index.ts"
import type { CatalogProvider, ProviderConnection } from "./providerHelpers.ts"

export const useProviderCatalog = (client: SidecarClient, enabled: boolean) => {
  const [providers, setProviders] = useState<ReadonlyArray<CatalogProvider>>()
  const [failed, setFailed] = useState(false)
  const [reloadCount, setReloadCount] = useState(0)

  useEffect(() => {
    if (!enabled) return

    let active = true
    setFailed(false)
    setProviders(undefined)

    const fetchCatalog = async () => {
      try {
        const result = await client.listProviderCatalog()
        if (active) setProviders(result.providers)
      } catch {
        if (active) setFailed(true)
      }
    }

    void fetchCatalog()
    return () => {
      active = false
    }
  }, [enabled, client, reloadCount])

  const retry = () => {
    setReloadCount((prev) => prev + 1)
  }

  return { providers, failed, retry }
}

export const useProviderConnections = (client: SidecarClient, clearCatalogs: () => void) => {
  const [connections, setConnections] = useState<Array<ProviderConnection>>([])
  const [providerLoadStatus, setProviderLoadStatus] = useState<ProviderLoadStatus>("idle")
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string>()

  const lockedRef = useRef(false)
  const generationRef = useRef(0)

  const reloadProviders = useCallback(
    async (isCurrent: () => boolean = () => true) => {
      const generation = ++generationRef.current
      setProviderLoadStatus("loading")

      try {
        const next = await client.listConnections()
        if (generation !== generationRef.current || !isCurrent()) return
        setConnections(next.filter((connection) => connection.status !== "disconnected"))
        setProviderLoadStatus("success")
      } catch {
        if (generation !== generationRef.current || !isCurrent()) return
        setConnections([])
        setProviderLoadStatus("error")
      }
    },
    [client],
  )

  const providers: Array<ProviderSummary> = connections
    .filter((connection) => connection.status === "connected")
    .map((connection) => ({
      providerId: connection.id,
      name: connection.displayName,
      status: "connected",
      source: "builtin",
      authMode: "apiKey",
      supportedAuthModes: ["apiKey"],
    }))

  const mutate = async (operation: () => Promise<void>): Promise<boolean> => {
    if (lockedRef.current) return false
    lockedRef.current = true
    setBusy(true)
    setError(undefined)

    try {
      await operation()
      return true
    } catch {
      setError("Could not confirm the change. Check the connection below before retrying.")
      return false
    } finally {
      await reloadProviders()
      clearCatalogs()
      lockedRef.current = false
      setBusy(false)
    }
  }

  return {
    client,
    connections,
    providers,
    providerLoadStatus,
    reloadProviders,
    mutate,
    busy,
    error,
  }
}

export type ConnectionControls = ReturnType<typeof useProviderConnections>
