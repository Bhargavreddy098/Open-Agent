import { useCallback, useEffect, useRef, useState } from "react"
import type { Catalogs } from "./model-catalogs.ts"
import {
  SidecarHttpError,
  SidecarStreamReadError,
  type SidecarClient,
} from "./transport/sidecar-client.ts"
import type {
  AssistantMessageMetadata,
  AuthMode,
  ChatMessage,
  DiscoveredModelCatalog,
  ProviderConnectionStatus,
  ProviderSummary,
  SidecarSseError,
} from "./types/sidecar.ts"

export interface ChatTarget {
  readonly providerId: string
  readonly model: string
}

export interface ChatModelSelection {
  readonly provider: string
  readonly model: string
}

export type ChatStreamStatus = "idle" | "streaming"

export interface TokenUsage {
  readonly inputTokens?: number
  readonly outputTokens?: number
  readonly totalTokens?: number
}

export type ChatStopReason = "user" | "navigation" | "reset" | "restart" | "unmount"

export interface ChatSessionState {
  readonly messages: ReadonlyArray<ChatMessage>
  readonly draft: string
  readonly usage: TokenUsage | undefined
  readonly status: ChatStreamStatus
  readonly activeRequestId: string | undefined
  readonly controller: AbortController | undefined
  readonly activeAssistantMessageId: string | undefined
}

export interface ChatSession extends ChatSessionState {
  readonly setDraft: (value: string) => void
  readonly send: (target: ChatTarget | undefined, prompt: string) => Promise<void>
  readonly stop: (reason?: ChatStopReason) => void
  readonly reset: () => void
}

export type ProviderSource = "builtin" | "compatible" | "plugin"

export interface ProviderRosterEntry {
  readonly providerId: string
  readonly canonicalName: string
  readonly displayName: string
  readonly source: ProviderSource
  readonly status: ProviderConnectionStatus
  readonly statusLabel: string
  readonly supportedAuthModes: ReadonlyArray<Exclude<AuthMode, "none">>
  readonly authMode: AuthMode
  readonly baseURL?: string
  readonly defaultModel?: string
  readonly modelCount: number
  readonly lastError?: string
}

export interface EffectiveChatTarget {
  readonly provider: ProviderRosterEntry
  readonly model: string
  readonly catalog?: DiscoveredModelCatalog
}

const INITIAL_SESSION_STATE: ChatSessionState = {
  messages: [],
  draft: "",
  usage: undefined,
  status: "idle",
  activeRequestId: undefined,
  controller: undefined,
  activeAssistantMessageId: undefined,
}

const PROVIDER_STATUS_LABELS: Readonly<Record<ProviderConnectionStatus, string>> = {
  disconnected: "Not configured",
  connecting: "Connecting",
  connected: "Connected",
  error: "Error",
  expired: "Expired",
}

const BUILTIN_DEFAULTS: ReadonlyArray<{
  readonly id: string
  readonly name: string
  readonly source: ProviderSource
  readonly baseURL: string
  readonly supportedAuthModes: ReadonlyArray<Exclude<AuthMode, "none">>
}> = [
  {
    id: "openai",
    name: "OpenAI",
    source: "builtin",
    baseURL: "https://api.openai.com/v1",
    supportedAuthModes: ["apiKey", "oauthPkce", "deviceCode"],
  },
  {
    id: "anthropic",
    name: "Anthropic",
    source: "builtin",
    baseURL: "https://api.anthropic.com/v1",
    supportedAuthModes: ["apiKey", "oauthPkce"],
  },
  {
    id: "google",
    name: "Google Gemini",
    source: "builtin",
    baseURL: "https://generativelanguage.googleapis.com/v1beta",
    supportedAuthModes: ["apiKey"],
  },
  {
    id: "openai-compatible",
    name: "OpenAI Compatible",
    source: "compatible",
    baseURL: "http://localhost:8080/v1",
    supportedAuthModes: ["apiKey"],
  },
  {
    id: "anthropic-compatible",
    name: "Anthropic Compatible",
    source: "compatible",
    baseURL: "http://localhost:8080/v1",
    supportedAuthModes: ["apiKey"],
  },
]

const COMPATIBLE_IDS = new Set(["openai-compatible", "anthropic-compatible"])

function resolveProviderDisplayName(
  providerId: string,
  canonicalName: string,
  aliases?: Readonly<Record<string, string>>,
): string {
  const alias = aliases?.[providerId]?.trim()
  return alias && alias.length > 0 ? alias : canonicalName
}

export function buildProviderRoster(
  providers: ReadonlyArray<ProviderSummary>,
  catalogs: Catalogs,
  aliases?: Readonly<Record<string, string>>,
  options?: { readonly includeBuiltinDefaults?: boolean },
): ReadonlyArray<ProviderRosterEntry> {
  const includeDefaults = options?.includeBuiltinDefaults ?? false
  const byId = new Map<string, ProviderSummary>()
  for (const p of providers) byId.set(p.providerId, p)

  const seen = new Set<string>()
  const entries: Array<ProviderRosterEntry> = []

  const toEntry = (
    providerId: string,
    canonicalName: string,
    source: ProviderSource,
    summary: ProviderSummary | undefined,
    fallbackBaseURL?: string,
    fallbackModes?: ReadonlyArray<Exclude<AuthMode, "none">>,
  ): ProviderRosterEntry => {
    const status = summary?.status ?? "disconnected"
    const modes = (summary?.supportedAuthModes ?? fallbackModes ?? []).filter(
      (m): m is Exclude<AuthMode, "none"> => m !== "none",
    )
    const catalogCount = catalogs[providerId]?.catalog?.models.length ?? 0
    const resolvedBaseUrl = summary?.baseURL ?? fallbackBaseURL
    return {
      providerId,
      canonicalName,
      displayName: resolveProviderDisplayName(providerId, canonicalName, aliases),
      source: summary ? (summary.source === "plugin" ? "plugin" : COMPATIBLE_IDS.has(providerId) ? "compatible" : "builtin") : source,
      status,
      statusLabel: PROVIDER_STATUS_LABELS[status],
      supportedAuthModes: modes.length > 0 ? modes : [...(fallbackModes ?? [])],
      authMode: summary?.authMode ?? "none",
      ...(resolvedBaseUrl !== undefined ? { baseURL: resolvedBaseUrl } : {}),
      ...(summary?.defaultModel ? { defaultModel: summary.defaultModel } : {}),
      modelCount: catalogCount,
      ...(summary?.lastError ? { lastError: summary.lastError } : {}),
    }
  }

  // Ordered built-ins & compatibles first (matching Data Model §7 ordering)
  for (const def of BUILTIN_DEFAULTS) {
    const summary = byId.get(def.id)
    if (!summary && !includeDefaults) continue
    seen.add(def.id)
    entries.push(
      toEntry(
        def.id,
        summary?.name ?? def.name,
        def.source,
        summary,
        def.baseURL,
        def.supportedAuthModes,
      ),
    )
  }

  // Remaining providers sorted by displayName then canonical providerId (plugins + any custom builtins)
  const remaining = providers
    .filter((p) => !seen.has(p.providerId))
    .map((summary) =>
      toEntry(
        summary.providerId,
        summary.name,
        summary.source === "plugin" ? "plugin" : "builtin",
        summary,
      ),
    )
    .sort((a, b) => {
      const byName = a.displayName.localeCompare(b.displayName)
      return byName !== 0 ? byName : a.providerId.localeCompare(b.providerId)
    })

  return [...entries, ...remaining]
}

function firstUsableModelForProvider(
  entry: ProviderRosterEntry,
  catalog: DiscoveredModelCatalog | undefined,
  preferredModel?: string,
): string | undefined {
  const models = catalog?.models ?? []
  if (preferredModel) {
    if (models.some((m) => m.id === preferredModel)) return preferredModel
    if (models.length === 0 && entry.defaultModel === preferredModel) return preferredModel
  }
  if (models[0]?.id) return models[0].id
  if (entry.defaultModel) return entry.defaultModel
  return undefined
}

/**
 * Derives the active chat target from connected roster entries, explicit App selection, and loaded catalogs.
 */
export function resolveEffectiveChatTarget(
  roster: ReadonlyArray<ProviderRosterEntry>,
  selection: ChatModelSelection | undefined,
  catalogs: Catalogs,
): EffectiveChatTarget | undefined {
  const connected = roster.filter((entry) => entry.status === "connected")
  if (connected.length === 0) return undefined

  if (selection) {
    const matching = connected.find((entry) => entry.providerId === selection.provider)
    if (matching) {
      const catalog = catalogs[matching.providerId]?.catalog
      const model = firstUsableModelForProvider(matching, catalog, selection.model)
      if (model) {
        return {
          provider: matching,
          model,
          ...(catalog ? { catalog } : {}),
        }
      }
    }
  }

  for (const entry of connected) {
    const catalog = catalogs[entry.providerId]?.catalog
    const model = firstUsableModelForProvider(entry, catalog)
    if (model) {
      return {
        provider: entry,
        model,
        ...(catalog ? { catalog } : {}),
      }
    }
  }

  return undefined
}

export function formatTokenUsage(usage: TokenUsage | undefined): string | undefined {
  if (!usage) return undefined
  const total =
    usage.totalTokens ??
    (usage.inputTokens != null && usage.outputTokens != null
      ? usage.inputTokens + usage.outputTokens
      : undefined)
  if (total != null) return `${total.toLocaleString()} tokens`
  const parts: Array<string> = []
  if (usage.inputTokens != null) parts.push(`${usage.inputTokens.toLocaleString()} in`)
  if (usage.outputTokens != null) parts.push(`${usage.outputTokens.toLocaleString()} out`)
  return parts.length > 0 ? parts.join(" / ") : undefined
}

function parseTokenUsage(raw: unknown): TokenUsage | undefined {
  if (typeof raw !== "object" || raw === null) return undefined
  const candidate = raw as Record<string, unknown>
  const inputTokens = typeof candidate.inputTokens === "number" ? candidate.inputTokens : undefined
  const outputTokens = typeof candidate.outputTokens === "number" ? candidate.outputTokens : undefined
  const totalTokens = typeof candidate.totalTokens === "number" ? candidate.totalTokens : undefined
  if (inputTokens === undefined && outputTokens === undefined && totalTokens === undefined) {
    return undefined
  }
  return {
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(totalTokens !== undefined ? { totalTokens } : {}),
  }
}

export function useChatSession(deps: {
  readonly client: () => SidecarClient | undefined
  readonly onStreamError?: (error: SidecarSseError) => void
}): ChatSession {
  const [state, setState] = useState<ChatSessionState>(INITIAL_SESSION_STATE)
  const clientRef = useRef(deps.client)
  const onStreamErrorRef = useRef(deps.onStreamError)
  clientRef.current = deps.client
  onStreamErrorRef.current = deps.onStreamError

  const messagesRef = useRef<ReadonlyArray<ChatMessage>>(state.messages)
  const statusRef = useRef<ChatStreamStatus>(state.status)
  const activeRequestIdRef = useRef<string | undefined>(state.activeRequestId)
  const controllerRef = useRef<AbortController | undefined>(state.controller)

  messagesRef.current = state.messages

  const setDraft = useCallback((value: string): void => {
    setState((prev) => ({ ...prev, draft: value }))
  }, [])

  const stop = useCallback((reason: ChatStopReason = "user"): void => {
    const controller = controllerRef.current
    const assistantId = activeRequestIdRef.current
    if (!controller && statusRef.current === "idle") return

    controllerRef.current = undefined
    activeRequestIdRef.current = undefined
    statusRef.current = "idle"

    setState((prev) => ({
      ...prev,
      status: "idle",
      activeRequestId: undefined,
      activeAssistantMessageId: undefined,
      controller: undefined,
      messages: prev.messages.map((message) => {
        if (message.id !== assistantId) return message
        if (reason === "restart") {
          return {
            ...message,
            isStreaming: false,
            error: {
              kind: "restart",
              message: "Response stopped while the local runtime restarted",
              isRetryable: true,
            },
          }
        }
        return { ...message, isStreaming: false }
      }),
    }))

    controller?.abort()
  }, [])

  const reset = useCallback((): void => {
    const controller = controllerRef.current
    controllerRef.current = undefined
    activeRequestIdRef.current = undefined
    statusRef.current = "idle"
    controller?.abort()
    setState(INITIAL_SESSION_STATE)
  }, [])

  useEffect(() => {
    return () => {
      const controller = controllerRef.current
      controllerRef.current = undefined
      activeRequestIdRef.current = undefined
      statusRef.current = "idle"
      controller?.abort()
    }
  }, [])

  const send = useCallback(async (target: ChatTarget | undefined, prompt: string): Promise<void> => {
    const trimmed = prompt.trim()
    const activeClient = clientRef.current()
    if (
      !target ||
      !target.providerId ||
      !target.model ||
      !trimmed ||
      statusRef.current !== "idle" ||
      !activeClient
    ) {
      return
    }

    const history = messagesRef.current
      .filter((message) => message.content.trim() !== "" && message.isStreaming !== true)
      .map((message) => ({ role: message.role, content: message.content }))

    const requestId = crypto.randomUUID()
    const metadata: AssistantMessageMetadata = {
      providerId: target.providerId,
      modelId: target.model,
      requestId,
      startedAt: Date.now(),
    }
    const userMessage: ChatMessage = {
      id: crypto.randomUUID(),
      role: "user",
      content: trimmed,
    }
    const assistantMessage: ChatMessage = {
      id: requestId,
      role: "assistant",
      content: "",
      isStreaming: true,
      metadata,
    }
    const controller = new AbortController()

    controllerRef.current = controller
    activeRequestIdRef.current = requestId
    statusRef.current = "streaming"

    const nextMessages = [...messagesRef.current, userMessage, assistantMessage]
    messagesRef.current = nextMessages

    setState({
      messages: nextMessages,
      draft: "",
      usage: undefined,
      status: "streaming",
      activeRequestId: requestId,
      activeAssistantMessageId: requestId,
      controller,
    })

    let receivedFinish = false
    let receivedStreamError = false

    const isCurrentRequest = (): boolean =>
      controllerRef.current === controller &&
      activeRequestIdRef.current === requestId &&
      !controller.signal.aborted

    try {
      await activeClient.streamChat(
        {
          provider: target.providerId,
          model: target.model,
          ...(history.length > 0
            ? { messages: [...history, { role: "user" as const, content: trimmed }] }
            : { prompt: trimmed }),
        },
        {
          signal: controller.signal,
          onEvent: (event) => {
            if (!isCurrentRequest()) return

            if (event.type === "text-delta" && typeof event.text === "string") {
              const delta = event.text
              setState((prev) => ({
                ...prev,
                messages: prev.messages.map((message) =>
                  message.id === requestId ? { ...message, content: message.content + delta } : message,
                ),
              }))
            } else if (event.type === "finish") {
              receivedFinish = true
              const parsedUsage = parseTokenUsage(event.usage)
              controllerRef.current = undefined
              activeRequestIdRef.current = undefined
              statusRef.current = "idle"
              setState((prev) => ({
                ...prev,
                usage: parsedUsage,
                status: "idle",
                activeRequestId: undefined,
                activeAssistantMessageId: undefined,
                controller: undefined,
                messages: prev.messages.map((message) =>
                  message.id === requestId ? { ...message, isStreaming: false } : message,
                ),
              }))
            } else if (event.type === "error" && event.error && typeof event.error === "object") {
              receivedStreamError = true
              const sseError = event.error as SidecarSseError
              controllerRef.current = undefined
              activeRequestIdRef.current = undefined
              statusRef.current = "idle"
              setState((prev) => ({
                ...prev,
                status: "idle",
                activeRequestId: undefined,
                activeAssistantMessageId: undefined,
                controller: undefined,
                messages: prev.messages.map((message) =>
                  message.id === requestId
                    ? { ...message, error: sseError, isStreaming: false }
                    : message,
                ),
              }))
              onStreamErrorRef.current?.(sseError)
            }
          },
        },
      )

      if (isCurrentRequest() && !receivedFinish && !receivedStreamError) {
        const interrupted: SidecarSseError = {
          kind: "transport",
          code: "STREAM_INTERRUPTED",
          message: "Response stream ended unexpectedly before completion",
          isRetryable: true,
        }
        controllerRef.current = undefined
        activeRequestIdRef.current = undefined
        statusRef.current = "idle"
        setState((prev) => ({
          ...prev,
          status: "idle",
          activeRequestId: undefined,
          activeAssistantMessageId: undefined,
          controller: undefined,
          messages: prev.messages.map((message) =>
            message.id === requestId
              ? { ...message, error: interrupted, isStreaming: false }
              : message,
          ),
        }))
        onStreamErrorRef.current?.(interrupted)
      }
    } catch (error: unknown) {
      if (controllerRef.current === controller && activeRequestIdRef.current === requestId) {
        if (!controller.signal.aborted && !receivedFinish && !receivedStreamError) {
          const failure: SidecarSseError =
            error instanceof SidecarHttpError
              ? {
                  kind: "sidecar",
                  message: error.message,
                  code: error.code,
                  status: error.status,
                  isRetryable: error.status === 429 || error.status >= 500,
                }
              : error instanceof SidecarStreamReadError
                ? {
                    kind: "transport",
                    code: "STREAM_INTERRUPTED",
                    message: "Response stream ended unexpectedly before completion",
                    isRetryable: true,
                  }
                : {
                    kind: "transport",
                    message:
                      error instanceof Error ? error.message : "Could not reach the local runtime",
                    isRetryable: true,
                  }
          setState((prev) => ({
            ...prev,
            messages: prev.messages.map((message) =>
              message.id === requestId ? { ...message, error: failure, isStreaming: false } : message,
            ),
          }))
          onStreamErrorRef.current?.(failure)
        }
      }
    } finally {
      if (controllerRef.current === controller && activeRequestIdRef.current === requestId) {
        controllerRef.current = undefined
        activeRequestIdRef.current = undefined
        statusRef.current = "idle"
        setState((prev) => ({
          ...prev,
          status: "idle",
          activeRequestId: undefined,
          activeAssistantMessageId: undefined,
          controller: undefined,
          messages: prev.messages.map((message) =>
            message.id === requestId ? { ...message, isStreaming: false } : message,
          ),
        }))
      }
    }
  }, [])

  return {
    ...state,
    setDraft,
    send,
    stop,
    reset,
  }
}
