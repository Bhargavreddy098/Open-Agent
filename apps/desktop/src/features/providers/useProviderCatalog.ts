import { useEffect, useState } from "react"
import type { SidecarClient } from "../../transport/index.ts"
import type { CatalogProvider } from "./contracts.ts"

export function useProviderCatalog(client: SidecarClient, enabled: boolean) {
  const [providers, setProviders] = useState<readonly CatalogProvider[]>()
  const [failed, setFailed] = useState(false)
  const [version, setVersion] = useState(0)
  useEffect(() => {
    if (!enabled) return
    let active = true
    setFailed(false)
    setProviders(undefined)
    async function load() {
      try {
        const result = await client.listProviderCatalog()
        if (active) setProviders(result.providers)
      } catch {
        if (active) setFailed(true)
      }
    }
    void load()
    return () => { active = false }
  }, [enabled, client, version])
  return { providers, failed, retry: () => setVersion(n => n + 1) }
}
