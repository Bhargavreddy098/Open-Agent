import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs"
import { homedir } from "node:os"
import { join } from "node:path"

export type ProviderConnectionStatus =
  | "disconnected"
  | "connecting"
  | "connected"
  | "error"
  | "expired"

export type AuthMode = "apiKey" | "oauthPkce" | "deviceCode" | "none"

export type AuthFlowStatus = "pending" | "authorized" | "cancelled" | "failed" | "expired"

export type ModelDiscoverySource = "remote" | "cache" | "static-fallback"

export interface ProviderConnectionRecord {
  readonly providerId: string
  readonly name: string
  readonly source: "builtin" | "plugin"
  readonly authMode: AuthMode
  readonly supportedAuthModes: ReadonlyArray<AuthMode>
  readonly status: ProviderConnectionStatus
  readonly baseURL?: string
  readonly defaultModel?: string
  readonly connectedAt?: number
  readonly expiresAt?: number
  readonly oauthClientId?: string
  readonly oauthTokenUrl?: string
  readonly lastError?: string
}

export interface DiscoveredModelRecord {
  readonly id: string
  readonly name?: string
  readonly provider: string
  readonly kind: "language"
  readonly contextWindow?: number
}

export interface DiscoveredModelCatalog {
  readonly providerId: string
  readonly models: ReadonlyArray<DiscoveredModelRecord>
  readonly fetchedAt: number
  readonly source: ModelDiscoverySource
  readonly warning?: string
}

export interface PersistedDeclarativePlugin {
  readonly id: string
  readonly name: string
  readonly kind: "openai-compatible" | "anthropic-compatible"
  readonly baseURL: string
  readonly supportedAuthModes: ReadonlyArray<AuthMode>
  readonly supportsDiscovery: boolean
  readonly staticModels: ReadonlyArray<DiscoveredModelRecord>
}

const SENSITIVE_STORAGE_KEYS = new Set([
  "apiKey",
  "accessToken",
  "refreshToken",
  "clientSecret",
  "secret",
  "codeVerifier",
])

let writeCounter = 0

export const resolveSidecarDataDir = (options?: {
  readonly dataDir?: string
  readonly env?: Readonly<Record<string, string | undefined>>
}): string => {
  if (typeof options?.dataDir === "string" && options.dataDir.trim().length > 0) {
    return options.dataDir.trim()
  }
  const envDir = (options?.env ?? process.env).OPENAGENT_DATA_DIR
  if (typeof envDir === "string" && envDir.trim().length > 0) {
    return envDir.trim()
  }
  return join(homedir(), ".openagent", "desktop")
}

const stripSensitiveFields = (value: unknown): unknown => {
  if (Array.isArray(value)) {
    return value.map(stripSensitiveFields)
  }
  if (typeof value !== "object" || value === null) {
    return value
  }
  const clean: Record<string, unknown> = {}
  for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
    if (SENSITIVE_STORAGE_KEYS.has(k)) {
      continue
    }
    clean[k] = stripSensitiveFields(v)
  }
  return clean
}

/**
 * Atomic non-secret JSON persistence for provider records, model caches, and declarative plugins.
 */
export class SidecarDataStore {
  readonly dataDir: string

  constructor(dataDir: string) {
    this.dataDir = dataDir
  }

  private filePath(name: "providers.json" | "models-cache.json" | "plugins.json"): string {
    return join(this.dataDir, name)
  }

  private readJsonFile<T>(name: "providers.json" | "models-cache.json" | "plugins.json", fallback: T): T {
    const target = this.filePath(name)
    try {
      const raw = readFileSync(target, "utf8")
      return JSON.parse(raw) as T
    } catch (error: unknown) {
      const code =
        typeof error === "object" && error !== null && "code" in error
          ? String((error as { code?: unknown }).code)
          : ""
      if (code === "ENOENT") {
        return fallback
      }
      throw new Error(`Failed reading ${target}`, { cause: error })
    }
  }

  private writeJsonFile(
    name: "providers.json" | "models-cache.json" | "plugins.json",
    data: unknown,
  ): void {
    const target = this.filePath(name)
    try {
      mkdirSync(this.dataDir, { recursive: true })
      writeCounter += 1
      const tempPath = `${target}.${process.pid}.${writeCounter}.tmp`
      const sanitized = stripSensitiveFields(data)
      writeFileSync(tempPath, `${JSON.stringify(sanitized, null, 2)}\n`, "utf8")
      renameSync(tempPath, target)
    } catch (error: unknown) {
      throw new Error(`Failed writing non-secret storage ${target}`, { cause: error })
    }
  }

  loadProviderRecords(): Record<string, ProviderConnectionRecord> {
    return this.readJsonFile<Record<string, ProviderConnectionRecord>>("providers.json", {})
  }

  saveProviderRecords(records: Readonly<Record<string, ProviderConnectionRecord>>): void {
    this.writeJsonFile("providers.json", records)
  }

  loadModelCache(): Record<string, DiscoveredModelCatalog> {
    return this.readJsonFile<Record<string, DiscoveredModelCatalog>>("models-cache.json", {})
  }

  saveModelCache(cache: Readonly<Record<string, DiscoveredModelCatalog>>): void {
    this.writeJsonFile("models-cache.json", cache)
  }

  loadDeclarativePlugins(): ReadonlyArray<PersistedDeclarativePlugin> {
    return this.readJsonFile<ReadonlyArray<PersistedDeclarativePlugin>>("plugins.json", [])
  }

  saveDeclarativePlugins(plugins: ReadonlyArray<PersistedDeclarativePlugin>): void {
    this.writeJsonFile("plugins.json", plugins)
  }
}
