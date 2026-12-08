import { useEffect, useReducer, useRef, useState } from "react"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type {
  ChatMessage,
  ChatStreamState,
  DiscoveredModelRecord,
  ProviderSummary,
  SidecarSseError,
} from "../types/sidecar.ts"

export interface ChatPanelProps {
  readonly client: SidecarClient
  readonly providers?: ReadonlyArray<ProviderSummary>
}

type ChatAction =
  | { readonly type: "start"; readonly userId: string; readonly assistantId: string; readonly prompt: string }
  | { readonly type: "delta"; readonly assistantId: string; readonly text: string }
  | { readonly type: "finish"; readonly assistantId: string }
  | { readonly type: "cancel"; readonly assistantId: string }
  | { readonly type: "error"; readonly assistantId: string; readonly error: SidecarSseError }

const INITIAL_STATE: ChatStreamState = {
  status: "idle",
  messages: [],
  error: null,
}

const updateAssistantMessage = (
  messages: ReadonlyArray<ChatMessage>,
  assistantId: string,
  updater: (msg: ChatMessage) => ChatMessage,
): ReadonlyArray<ChatMessage> =>
  messages.map((msg) => (msg.id === assistantId ? updater(msg) : msg))

const chatReducer = (state: ChatStreamState, action: ChatAction): ChatStreamState => {
  switch (action.type) {
    case "start":
      return {
        status: "connecting",
        messages: [
          ...state.messages,
          { id: action.userId, role: "user", content: action.prompt },
          { id: action.assistantId, role: "assistant", content: "", isStreaming: true },
        ],
        error: null,
      }
    case "delta":
      return {
        status: "streaming",
        messages: updateAssistantMessage(state.messages, action.assistantId, (msg) => ({
          ...msg,
          content: `${msg.content}${action.text}`,
          isStreaming: true,
        })),
        error: null,
      }
    case "finish":
      return {
        status: "idle",
        messages: updateAssistantMessage(state.messages, action.assistantId, (msg) => ({
          ...msg,
          isStreaming: false,
        })),
        error: null,
      }
    case "cancel":
      return {
        status: "idle",
        messages: updateAssistantMessage(state.messages, action.assistantId, (msg) => ({
          ...msg,
          isStreaming: false,
        })),
        error: null,
      }
    case "error":
      return {
        status: "error",
        messages: updateAssistantMessage(state.messages, action.assistantId, (msg) => ({
          ...msg,
          isStreaming: false,
        })),
        error: {
          kind: action.error.kind,
          message: action.error.message,
          isRetryable: action.error.isRetryable,
        },
      }
  }
}

/**
 * Interactive prompt composer and incremental SSE streaming transcript view.
 */
export function ChatPanel({ client, providers = [] }: ChatPanelProps): React.JSX.Element {
  const [prompt, setPrompt] = useState("")
  const [selectedProvider, setSelectedProvider] = useState("")
  const [selectedModel, setSelectedModel] = useState("")
  const [availableModels, setAvailableModels] = useState<ReadonlyArray<DiscoveredModelRecord>>([])
  const [state, dispatch] = useReducer(chatReducer, INITIAL_STATE)
  const activeAbortRef = useRef<AbortController | null>(null)
  const messageCounterRef = useRef(0)

  const connectedProviders = providers.filter((p) => p.status === "connected")

  useEffect(() => {
    if (connectedProviders.length === 0) {
      if (selectedProvider !== "") {
        setSelectedProvider("")
        setSelectedModel("")
        setAvailableModels([])
      }
      return
    }
    const stillValid = connectedProviders.some((p) => p.providerId === selectedProvider)
    if (!stillValid) {
      const first = connectedProviders[0]
      if (first) {
        setSelectedProvider(first.providerId)
      }
    }
  }, [connectedProviders, selectedProvider])

  useEffect(() => {
    if (!selectedProvider) {
      setAvailableModels([])
      setSelectedModel("")
      return
    }
    let cancelled = false
    const loadModels = async (): Promise<void> => {
      try {
        const catalog = await client.listProviderModels(selectedProvider)
        if (!cancelled) {
          setAvailableModels(catalog.models)
          const matchedProvider = connectedProviders.find((p) => p.providerId === selectedProvider)
          const preferred =
            matchedProvider?.defaultModel ?? catalog.models[0]?.id ?? ""
          setSelectedModel((prev) =>
            catalog.models.some((m) => m.id === prev) ? prev : preferred,
          )
        }
      } catch (err: unknown) {
        void err
      }
    }
    void loadModels()
    return () => {
      cancelled = true
    }
  }, [client, selectedProvider])

  useEffect(() => {
    return () => {
      activeAbortRef.current?.abort()
      activeAbortRef.current = null
    }
  }, [])

  const isBusy = state.status === "connecting" || state.status === "streaming"

  const handleCancel = (): void => {
    activeAbortRef.current?.abort()
  }

  const handleSubmit = async (event: React.FormEvent<HTMLFormElement>): Promise<void> => {
    event.preventDefault()
    const trimmed = prompt.trim()
    if (trimmed.length === 0 || isBusy) {
      return
    }

    activeAbortRef.current?.abort()
    const controller = new AbortController()
    activeAbortRef.current = controller

    messageCounterRef.current += 1
    const seq = messageCounterRef.current
    const userId = `user-${seq}`
    const assistantId = `assistant-${seq}`

    setPrompt("")
    dispatch({ type: "start", userId, assistantId, prompt: trimmed })

    let sawStreamError = false

    try {
      await client.streamChat(
        {
          prompt: trimmed,
          ...(selectedProvider ? { provider: selectedProvider } : {}),
          ...(selectedModel ? { model: selectedModel } : {}),
        },
        {
          signal: controller.signal,
          onEvent: (streamEvent) => {
            if (streamEvent.type === "text-delta" && typeof streamEvent.text === "string") {
              dispatch({ type: "delta", assistantId, text: streamEvent.text })
            } else if (streamEvent.type === "error") {
              sawStreamError = true
              const errPayload = (
                "error" in streamEvent && typeof streamEvent.error === "object" && streamEvent.error !== null
                  ? streamEvent.error
                  : {
                      kind: "stream-error",
                      message: "Stream failed",
                      isRetryable: false,
                    }
              ) as SidecarSseError
              dispatch({ type: "error", assistantId, error: errPayload })
            } else if (streamEvent.type === "finish") {
              dispatch({ type: "finish", assistantId })
            }
          },
        },
      )

      if (controller.signal.aborted) {
        dispatch({ type: "cancel", assistantId })
      } else if (!sawStreamError) {
        dispatch({ type: "finish", assistantId })
      }
    } catch (error: unknown) {
      if (controller.signal.aborted) {
        dispatch({ type: "cancel", assistantId })
      } else {
        dispatch({
          type: "error",
          assistantId,
          error: {
            kind: "transport",
            message: error instanceof Error ? error.message : "Failed to stream response",
            isRetryable: false,
          },
        })
      }
    } finally {
      if (activeAbortRef.current === controller) {
        activeAbortRef.current = null
      }
    }
  }

  return (
    <section className="flex flex-1 flex-col gap-4">
      {connectedProviders.length > 0 ? (
        <div className="flex flex-wrap items-center gap-3 text-xs">
          <label className="flex items-center gap-1.5">
            <span className="text-[var(--color-ink-muted)]">Provider:</span>
            <select
              aria-label="Chat Provider"
              value={selectedProvider}
              onChange={(e) => setSelectedProvider(e.target.value)}
              className="rounded border border-[var(--color-border)] bg-[var(--color-surface-elevated)] px-2 py-1 text-xs"
            >
              {connectedProviders.map((p) => (
                <option key={p.providerId} value={p.providerId}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
          <label className="flex items-center gap-1.5">
            <span className="text-[var(--color-ink-muted)]">Model:</span>
            <select
              aria-label="Chat Model"
              value={selectedModel}
              onChange={(e) => setSelectedModel(e.target.value)}
              className="rounded border border-[var(--color-border)] bg-[var(--color-surface-elevated)] px-2 py-1 text-xs"
            >
              {availableModels.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name ?? m.id}
                </option>
              ))}
            </select>
          </label>
        </div>
      ) : null}

      <div className="flex-1 space-y-3 overflow-y-auto rounded-[var(--radius-card)] border border-[var(--color-border)] bg-[var(--color-surface-elevated)] p-4">
        {state.messages.length === 0 ? (
          <p className="text-sm text-[var(--color-ink-muted)]">
            Send a message to stream a response from the local OpenAgent sidecar.
          </p>
        ) : (
          state.messages.map((message) => (
            <div
              key={message.id}
              className={`rounded-lg p-3 text-sm ${
                message.role === "user"
                  ? "ml-auto max-w-[80%] bg-[var(--color-accent)]/20 text-[var(--color-ink)]"
                  : "mr-auto max-w-[85%] bg-[var(--color-surface-muted)] text-[var(--color-ink)]"
              }`}
            >
              <div className="mb-1 text-[11px] font-semibold uppercase tracking-wide text-[var(--color-ink-muted)]">
                {message.role}
              </div>
              <div className="whitespace-pre-wrap">{message.content}</div>
            </div>
          ))
        )}
      </div>

      {state.error !== null ? (
        <div
          role="alert"
          className="rounded-lg border border-[var(--color-danger)] bg-[var(--color-danger)]/10 px-4 py-2 text-sm text-[var(--color-danger)]"
        >
          {state.error.message}
        </div>
      ) : null}

      <form
        onSubmit={(e) => {
          void handleSubmit(e)
        }}
        className="flex items-end gap-3"
      >
        <div className="flex-1">
          <label htmlFor="chat-prompt" className="sr-only">
            Prompt
          </label>
          <textarea
            id="chat-prompt"
            aria-label="Prompt"
            rows={2}
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            placeholder="Ask OpenAgent..."
            className="w-full resize-none rounded-lg border border-[var(--color-border)] bg-[var(--color-surface-elevated)] p-3 text-sm text-[var(--color-ink)] placeholder:text-[var(--color-ink-muted)] focus:border-[var(--color-accent)] focus:outline-none"
          />
        </div>

        {isBusy ? (
          <button
            type="button"
            onClick={handleCancel}
            className="rounded-lg border border-[var(--color-danger)] bg-[var(--color-danger)]/20 px-4 py-2.5 text-sm font-medium text-[var(--color-danger)] hover:bg-[var(--color-danger)]/30"
          >
            Cancel
          </button>
        ) : (
          <button
            type="submit"
            disabled={prompt.trim().length === 0}
            className="rounded-lg bg-[var(--color-accent)] px-4 py-2.5 text-sm font-medium text-white hover:bg-[var(--color-accent-hover)] disabled:opacity-50"
          >
            Send
          </button>
        )}
      </form>
    </section>
  )
}
