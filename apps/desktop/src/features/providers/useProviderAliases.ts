import { useRef, useState } from "react"

export const PROVIDER_ALIASES_STORAGE_KEY = "openagent.provider-aliases.v1"
export const MAX_ALIAS_LENGTH = 80

export interface ProviderDisplayAliases {
  version: 1
  aliases: Readonly<Record<string, string>>
}

export type AliasValidationResult =
  | { ok: true; alias: string }
  | { ok: false; error: string }

const CONTROL_CHAR_REGEX = /[\u0000-\u001F\u007F]/

export const validateAliasInput = (raw: string): AliasValidationResult => {
  const trimmed = raw.trim()
  if (CONTROL_CHAR_REGEX.test(trimmed)) {
    return { ok: false, error: "Provider name cannot contain control characters" }
  }
  if (trimmed.length > MAX_ALIAS_LENGTH) {
    return { ok: false, error: `Provider name must be ${MAX_ALIAS_LENGTH} characters or fewer` }
  }
  return { ok: true, alias: trimmed }
}

const sanitizeAliasMap = (raw: unknown): Record<string, string> => {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return {}
  const clean: Record<string, string> = {}
  for (const [key, value] of Object.entries(raw)) {
    if (typeof key !== "string" || typeof value !== "string") continue
    const check = validateAliasInput(value)
    if (check.ok && check.alias.length > 0) {
      clean[key] = check.alias
    }
  }
  return clean
}

export const loadProviderAliases = (): Readonly<Record<string, string>> => {
  try {
    if (typeof globalThis.localStorage === "undefined") return {}
    const raw = globalThis.localStorage.getItem(PROVIDER_ALIASES_STORAGE_KEY)
    if (!raw) return {}
    const parsed = JSON.parse(raw) as unknown
    if (
      typeof parsed !== "object" ||
      parsed === null ||
      (parsed as Partial<ProviderDisplayAliases>).version !== 1
    ) {
      return {}
    }
    return sanitizeAliasMap((parsed as Partial<ProviderDisplayAliases>).aliases)
  } catch (err) {
    console.debug("Failed to read provider aliases:", err)
    return {}
  }
}

export const saveProviderAliases = (aliases: Readonly<Record<string, string>>): boolean => {
  try {
    if (typeof globalThis.localStorage === "undefined") return false
    const envelope: ProviderDisplayAliases = {
      version: 1,
      aliases: sanitizeAliasMap(aliases),
    }
    globalThis.localStorage.setItem(PROVIDER_ALIASES_STORAGE_KEY, JSON.stringify(envelope))
    return true
  } catch (err) {
    console.debug("Failed to save provider aliases:", err)
    return false
  }
}

export const useProviderAliases = () => {
  const [aliases, setAliases] = useState<Readonly<Record<string, string>>>(() =>
    loadProviderAliases(),
  )
  const [persistenceWarning, setPersistenceWarning] = useState<string>()
  const aliasesRef = useRef(aliases)
  aliasesRef.current = aliases

  const commitAlias = (providerId: string, rawValue: string): AliasValidationResult => {
    const validation = validateAliasInput(rawValue)
    if (!validation.ok) return validation

    const next = { ...aliasesRef.current }
    if (validation.alias.length === 0) {
      delete next[providerId]
    } else {
      next[providerId] = validation.alias
    }
    aliasesRef.current = next
    setAliases(next)

    const saved = saveProviderAliases(next)
    setPersistenceWarning(
      saved
        ? undefined
        : "Could not save provider display name locally; changes apply for this session only.",
    )
    return validation
  }

  const clearPersistenceWarning = () => {
    setPersistenceWarning(undefined)
  }

  return { aliases, persistenceWarning, commitAlias, clearPersistenceWarning }
}
