import { useCallback, useRef, useState } from "react"

export const PROVIDER_ALIASES_STORAGE_KEY = "openagent.provider-aliases.v1"
export const MAX_ALIAS_LENGTH = 80

export interface ProviderDisplayAliases {
  readonly version: 1
  readonly aliases: Readonly<Record<string, string>>
}

export type AliasValidationResult =
  | { readonly ok: true; readonly alias: string }
  | { readonly ok: false; readonly error: string }

const CONTROL_CHAR_REGEX = /[\u0000-\u001F\u007F]/

export function validateAliasInput(raw: string): AliasValidationResult {
  const trimmed = raw.trim()
  if (CONTROL_CHAR_REGEX.test(trimmed)) {
    return { ok: false, error: "Provider name cannot contain control characters" }
  }
  if (trimmed.length > MAX_ALIAS_LENGTH) {
    return {
      ok: false,
      error: `Provider name must be ${MAX_ALIAS_LENGTH} characters or fewer`,
    }
  }
  return { ok: true, alias: trimmed }
}

function sanitizeAliasMap(raw: unknown): Record<string, string> {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) {
    return {}
  }
  const clean: Record<string, string> = {}
  for (const [key, value] of Object.entries(raw)) {
    if (typeof key !== "string" || typeof value !== "string") continue
    const validation = validateAliasInput(value)
    if (validation.ok && validation.alias.length > 0) {
      clean[key] = validation.alias
    }
  }
  return clean
}

export function loadProviderAliases(): Readonly<Record<string, string>> {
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
  } catch (error: unknown) {
    void error
    return {}
  }
}

export function saveProviderAliases(aliases: Readonly<Record<string, string>>): boolean {
  try {
    if (typeof globalThis.localStorage === "undefined") return false
    const envelope: ProviderDisplayAliases = {
      version: 1,
      aliases: sanitizeAliasMap(aliases),
    }
    globalThis.localStorage.setItem(PROVIDER_ALIASES_STORAGE_KEY, JSON.stringify(envelope))
    return true
  } catch (error: unknown) {
    void error
    return false
  }
}

export function useProviderAliases() {
  const [aliases, setAliases] = useState<Readonly<Record<string, string>>>(() => loadProviderAliases())
  const [persistenceWarning, setPersistenceWarning] = useState<string>()
  const aliasesRef = useRef(aliases)
  aliasesRef.current = aliases

  const commitAlias = useCallback(
    (providerId: string, rawValue: string): AliasValidationResult => {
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
    },
    [],
  )

  const clearPersistenceWarning = useCallback(() => {
    setPersistenceWarning(undefined)
  }, [])

  return { aliases, persistenceWarning, commitAlias, clearPersistenceWarning }
}
