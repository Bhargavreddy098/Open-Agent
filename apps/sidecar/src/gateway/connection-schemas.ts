import { Secret } from "@openagent/ai"
import {
  KNOWN_PROVIDERS,
  validateCustomBaseProvider,
  validateCustomProviderId,
  validateKeyId,
  validateModelPermissions,
  validateProviderBaseURL,
} from "./bifrost/index.ts"
import type {
  CredentialRef,
  ProviderConnectionInput,
  ProviderConnectionRecord,
} from "./connection-contracts.ts"

const SIMPLE_API_KEY_PROVIDERS = new Set([
  "openai",
  "anthropic",
  "gemini",
  "deepseek",
  "groq",
  "mistral",
  "openrouter",
  "xai",
  "cerebras",
  "cohere",
  "perplexity",
  "fireworks",
  "huggingface",
  "minimax",
])

export class InvalidConnection extends Error {}

function assertValid(condition: unknown): asserts condition {
  if (!condition) {
    throw new InvalidConnection("Invalid connection")
  }
}

function assertAllowedObject(
  value: unknown,
  allowedFields: ReadonlyArray<string>,
): asserts value is Record<string, unknown> {
  assertValid(
    typeof value === "object" &&
      value !== null &&
      !Array.isArray(value) &&
      Object.keys(value).every((key) => allowedFields.includes(key)),
  )
}

export const parseApiKey = (value: unknown): Secret => {
  assertValid(
    typeof value === "string" &&
      value.trim().length > 0 &&
      value.length <= 8192 &&
      !/[\r\n]/.test(value),
  )
  return Secret.make(value.trim())
}

const parseProviderIdentity = (payload: Record<string, unknown>) => {
  const { providerId, displayName, baseURL, customBaseProvider } = payload

  assertValid(
    typeof providerId === "string" &&
      typeof displayName === "string" &&
      displayName.trim().length > 0 &&
      displayName.length <= 100 &&
      !/[\x00-\x1f]/.test(displayName),
  )
  assertValid(baseURL === undefined || (typeof baseURL === "string" && baseURL.length <= 2048))

  const common = {
    providerId,
    displayName: displayName.trim(),
    ...(baseURL ? { baseURL: validateProviderBaseURL(baseURL) } : {}),
  }

  const isKnownProvider = KNOWN_PROVIDERS.some(([id]) => id === providerId)
  if (isKnownProvider) {
    assertValid(SIMPLE_API_KEY_PROVIDERS.has(providerId) && customBaseProvider === undefined)
    return { ...common, kind: "builtin" as const }
  }

  validateCustomProviderId(providerId)
  assertValid(baseURL)
  return {
    ...common,
    kind: "custom" as const,
    customBaseProvider: validateCustomBaseProvider(customBaseProvider),
  }
}

const BASE_CONNECTION_FIELDS = ["providerId", "displayName", "baseURL", "customBaseProvider"]
const CREDENTIAL_REF_FIELDS = ["upstreamKeyName", "upstreamKeyId", "virtualKeyId"]

export const parseConnection = (value: unknown): ProviderConnectionInput => {
  assertAllowedObject(value, [...BASE_CONNECTION_FIELDS, "apiKey"])
  try {
    const apiKey = parseApiKey(value.apiKey)
    const identity = parseProviderIdentity(value)
    const rawSecret = Secret.value(apiKey)

    const leaksSecret = [identity.providerId, identity.displayName, identity.baseURL].some(
      (field) => field?.includes(rawSecret),
    )
    assertValid(!leaksSecret)

    return { ...identity, apiKey }
  } catch {
    throw new InvalidConnection()
  }
}

const parseCredentialRef = (payload: Record<string, unknown>): CredentialRef => {
  const { upstreamKeyName, upstreamKeyId, virtualKeyId } = payload
  assertValid(
    typeof upstreamKeyName === "string" && /^openagent-[a-f0-9-]{36}$/.test(upstreamKeyName),
  )
  assertValid(upstreamKeyId === undefined || typeof upstreamKeyId === "string")
  assertValid(
    virtualKeyId === undefined || (Boolean(upstreamKeyId) && typeof virtualKeyId === "string"),
  )

  return {
    upstreamKeyName,
    ...(upstreamKeyId !== undefined ? { upstreamKeyId: validateKeyId(upstreamKeyId) } : {}),
    ...(virtualKeyId !== undefined ? { virtualKeyId: validateKeyId(virtualKeyId) } : {}),
  }
}

export const parseRecord = (value: unknown): ProviderConnectionRecord => {
  assertAllowedObject(value, [
    ...BASE_CONNECTION_FIELDS,
    ...CREDENTIAL_REF_FIELDS,
    "id",
    "kind",
    "status",
    "modelIds",
    "createdAt",
    "updatedAt",
    "pending",
    "stale",
    "gatewayId",
  ])

  const { id, status, modelIds, createdAt, updatedAt, pending, stale, gatewayId } = value
  const identity = parseProviderIdentity(value)

  assertValid(value.kind === identity.kind && typeof id === "string" && /^[a-f0-9-]{36}$/.test(id))
  assertValid(
    status === "connecting" ||
      status === "connected" ||
      status === "disconnecting" ||
      status === "disconnected" ||
      status === "recovery-required",
  )
  assertValid(typeof createdAt === "number" && typeof updatedAt === "number" && Array.isArray(modelIds))
  assertValid(status !== "connected" || (Boolean(value.virtualKeyId) && Boolean(value.upstreamKeyId)))

  if (pending !== undefined) {
    assertAllowedObject(pending, CREDENTIAL_REF_FIELDS)
  }
  assertValid(stale === undefined || typeof stale === "boolean")
  assertValid(
    gatewayId === undefined ||
      (typeof gatewayId === "string" && /^[a-f0-9]{32}$/.test(gatewayId)),
  )

  return {
    ...identity,
    ...parseCredentialRef(value),
    id,
    status,
    createdAt,
    updatedAt,
    modelIds: validateModelPermissions(modelIds, true),
    ...(stale ? { stale } : {}),
    ...(gatewayId !== undefined ? { gatewayId } : {}),
    ...(pending ? { pending: parseCredentialRef(pending) } : {}),
  }
}
