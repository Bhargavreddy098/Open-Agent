import { useCallback, useMemo, useRef, useState } from "react"
import type { SidecarClient } from "../../transport/index.ts"
import type { ProviderLoadStatus, ProviderSummary } from "../../contracts/index.ts"
import type { ProviderConnection } from "./contracts.ts"

export function useProviderConnections(client: SidecarClient, clear: () => void) {
  const [connections, setConnections] = useState<ProviderConnection[]>([])
  const [providerLoadStatus, setStatus] = useState<ProviderLoadStatus>("idle")
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string>()
  const locked = useRef(false)
  const version = useRef(0)
  const reloadProviders = useCallback(async (isCurrent: () => boolean = () => true) => {
    const generation = ++version.current
    setStatus("loading")
    try {
      const next = await client.listConnections()
      if (generation !== version.current || !isCurrent()) return
      setConnections(next.filter(c => c.status !== "disconnected"))
      setStatus("success")
    } catch {
      if (generation !== version.current || !isCurrent()) return
      setConnections([])
      setStatus("error")
    }
  }, [client])

  const providers = useMemo(() => connections.filter(c => c.status === "connected").map((c): ProviderSummary => ({
    providerId: c.id, name: c.displayName, status: "connected", source: "builtin",
    authMode: "apiKey", supportedAuthModes: ["apiKey"],
  })), [connections])

  async function mutate(operation: () => Promise<void>) {
    if (locked.current) return false
    locked.current = true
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
      clear()
      locked.current = false
      setBusy(false)
    }
  }

  return { client, connections, providers, providerLoadStatus, reloadProviders, mutate, busy, error }
}

export type ConnectionControls = ReturnType<typeof useProviderConnections>
