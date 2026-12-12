import { Secret } from "@openagent/ai"
import { KNOWN_PROVIDERS, validateProviderBaseURL, validateCustomProviderId, validateCustomBaseProvider,
  validateKeyId, validateModelPermissions } from "./bifrost/index.ts"
import type { ProviderConnectionInput, ProviderConnectionRecord, CredentialRef } from "./connection-contracts.ts"

const simple = new Set(["openai", "anthropic", "gemini", "deepseek", "groq", "mistral", "openrouter", "xai",
  "cerebras", "cohere", "perplexity", "fireworks", "huggingface", "minimax"])

export class InvalidConnection extends Error {}
function check(ok: unknown): asserts ok {
  if (!ok) throw new InvalidConnection("Invalid connection")
}
function object(value: unknown, fields: string[]): asserts value is Record<string, unknown> {
  check(value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).every(key => fields.includes(key)))
}

export function parseApiKey(value: unknown): Secret {
  check(typeof value === "string" && value.trim() && value.length <= 8192 && !/[\r\n]/.test(value))
  return Secret.make(value.trim())
}

function identity(v: Record<string, unknown>) {
  const { providerId, displayName, baseURL, customBaseProvider } = v
  check(typeof providerId === "string" && typeof displayName === "string" &&
    displayName.trim() && displayName.length <= 100 && !/[\x00-\x1f]/.test(displayName))
  check(baseURL === undefined || (typeof baseURL === "string" && baseURL.length <= 2048))
  const common = { providerId, displayName: displayName.trim(), ...(baseURL ? { baseURL: validateProviderBaseURL(baseURL) } : {}) }
  if (KNOWN_PROVIDERS.some(([id]) => id === providerId)) {
    check(simple.has(providerId) && customBaseProvider === undefined)
    return { ...common, kind: "builtin" as const }
  }
  validateCustomProviderId(providerId)
  check(baseURL)
  return { ...common, kind: "custom" as const, customBaseProvider: validateCustomBaseProvider(customBaseProvider) }
}

const fields = ["providerId", "displayName", "baseURL", "customBaseProvider"]
export function parseConnection(value: unknown): ProviderConnectionInput {
  object(value, [...fields, "apiKey"])
  try {
    const apiKey = parseApiKey(value.apiKey)
    const data = identity(value)
    check(![data.providerId, data.displayName, data.baseURL].some(s => s?.includes(Secret.value(apiKey))))
    return { ...data, apiKey }
  } catch { throw new InvalidConnection() }
}

const refs = ["upstreamKeyName", "upstreamKeyId", "virtualKeyId"]
function credential(v: Record<string, unknown>): CredentialRef {
  const { upstreamKeyName, upstreamKeyId, virtualKeyId } = v
  check(typeof upstreamKeyName === "string" && /^openagent-[a-f0-9-]{36}$/.test(upstreamKeyName))
  check(upstreamKeyId === undefined || typeof upstreamKeyId === "string")
  check(virtualKeyId === undefined || (upstreamKeyId && typeof virtualKeyId === "string"))
  return { upstreamKeyName, ...(upstreamKeyId !== undefined ? { upstreamKeyId: validateKeyId(upstreamKeyId) } : {}),
    ...(virtualKeyId !== undefined ? { virtualKeyId: validateKeyId(virtualKeyId) } : {}) }
}

export function parseRecord(v: unknown): ProviderConnectionRecord {
  object(v, [...fields, ...refs, "id", "kind", "status", "modelIds", "createdAt", "updatedAt", "pending", "stale"])
  const { id, status, modelIds, createdAt, updatedAt, pending, stale } = v
  const data = identity(v)
  check(v.kind === data.kind && typeof id === "string" && /^[a-f0-9-]{36}$/.test(id))
  check(status === "connecting" || status === "connected" || status === "disconnecting" ||
    status === "disconnected" || status === "recovery-required")
  check(typeof createdAt === "number" && typeof updatedAt === "number" && Array.isArray(modelIds))
  check(status !== "connected" || (v.virtualKeyId && v.upstreamKeyId))
  if (pending !== undefined) object(pending, refs)
  check(stale === undefined || typeof stale === "boolean")
  return { ...data, ...credential(v), id, status, createdAt, updatedAt,
    modelIds: validateModelPermissions(modelIds, true), ...(stale ? { stale } : {}),
    ...(pending ? { pending: credential(pending) } : {}) }
}
