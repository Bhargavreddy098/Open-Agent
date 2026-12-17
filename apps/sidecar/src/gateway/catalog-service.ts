import { Secret } from "@openagent/ai"
import { BifrostManagementClient, listProviderCatalog } from "./bifrost/index.ts"
import type { ProviderCatalogResponse } from "./contracts.ts"

export const managementClient = (
  env: Readonly<Record<string, string | undefined>>,
  fetchImpl?: typeof globalThis.fetch,
): BifrostManagementClient | null => {
  const baseURL = env.BIFROST_MANAGEMENT_URL
  const username = env.BIFROST_MANAGEMENT_USERNAME
  const password = env.BIFROST_MANAGEMENT_PASSWORD

  if (!baseURL?.trim() || !username?.trim() || !password) {
    return null
  }

  return new BifrostManagementClient({
    baseURL,
    username,
    password: Secret.make(password),
    ...(fetchImpl !== undefined ? { fetchImpl } : {}),
  })
}

export const loadProviderCatalog = async (
  env: Readonly<Record<string, string | undefined>>,
  fetchImpl?: typeof globalThis.fetch,
): Promise<ProviderCatalogResponse | null> => {
  const client = managementClient(env, fetchImpl)
  if (!client) {
    return null
  }

  const catalog = await listProviderCatalog(client)
  return {
    providers: catalog.map((provider) => ({
      id: provider.id,
      displayName: provider.displayName,
      kind: provider.source === "builtin" ? "builtin" : "custom",
      configured: provider.configured,
    })),
  }
}
