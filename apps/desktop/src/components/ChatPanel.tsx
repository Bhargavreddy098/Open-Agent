import { Badge } from "@astryxdesign/core/Badge"
import { Button } from "@astryxdesign/core/Button"
import { Card } from "@astryxdesign/core/Card"
import { Divider } from "@astryxdesign/core/Divider"
import { IconButton } from "@astryxdesign/core/IconButton"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Text } from "@astryxdesign/core/Text"
import { TextArea } from "@astryxdesign/core/TextArea"
import { useEffect, useReducer, useRef, useState } from "react"
import type { SidecarClient } from "../transport/sidecar-client.ts"
import type {
  ChatMessage,
  ChatStreamState,
  DiscoveredModelRecord,
  ProviderSummary,
  SidecarSseError,
} from "../types/sidecar.ts"
import { ChatView } from "./ChatView.tsx"
import { ModelProviderPicker } from "./ModelProviderPicker.tsx"

export interface ChatPanelProps {
  readonly client: SidecarClient
  readonly providers?: ReadonlyArray<ProviderSummary>
  readonly onOpenProviders?: () => void
}

type ChatAction =
  | { readonly type: "start"; readonly userId: string; readonly assistantId: string; readonly prompt: string }
  | { readonly type: "delta"; readonly assistantId: string; readonly text: string }
  | { readonly type: "finish"; readonly assistantId: string }
  | { readonly type: "cancel"; readonly assistantId: string }
  | { readonly type: "error"; readonly assistantId: string; readonly error: SidecarSseError }
  | { readonly type: "clear" }
  | { readonly type: "setUsage"; readonly inputTokens: number; readonly outputTokens: number; readonly totalTokens: number }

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
          code: action.error.code ?? "",
          status: action.error.status ?? 0,
        },
      }
    case "clear":
      return INITIAL_STATE
    case "setUsage":
      return state
  }
}

/**
 * Interactive prompt composer and incremental SSE streaming transcript view.
 * Supports multi-turn conversation context by sending full message history.
 */
export function ChatPanel({ client, providers = [], onOpenProviders }: ChatPanelProps): React.JSX.Element {
  const [prompt, setPrompt] = useState("")
  const [selectedProvider, setSelectedProvider] = useState("")
  const [selectedModel, setSelectedModel] = useState("")
  const [, setAvailableModels] = useState<ReadonlyArray<DiscoveredModelRecord>>([])
  const [state, dispatch] = useReducer(chatReducer, INITIAL_STATE)
  const [isPickerOpen, setIsPickerOpen] = useState(false)
  const [tokenUsage, setTokenUsage] = useState<{ input: number; output: number; total: number } | null>(null)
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
    const onNewChatEvent = (): void => {
      activeAbortRef.current?.abort()
      dispatch({ type: "clear" })
      setTokenUsage(null)
    }
    window.addEventListener("openagent:new-chat", onNewChatEvent)
    return () => {
      window.removeEventListener("openagent:new-chat", onNewChatEvent)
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
    setTokenUsage(null)

    let sawStreamError = false

    try {
      // Build messages array for multi-turn context
      const messages = state.messages
        .filter((m) => !m.isStreaming)
        .map((m) => ({ role: m.role, content: m.content }))

      await client.streamChat(
        {
          prompt: trimmed,
          messages: messages.length > 0 ? messages : [],
          ...(selectedProvider ? { provider: selectedProvider } : {}),
          ...(selectedModel ? { model: selectedModel } : {}),
        },
        {
          signal: controller.signal,
          onEvent: (streamEvent) => {
            if (streamEvent.type === "text-delta" && typeof streamEvent.text === "string") {
              dispatch({ type: "delta", assistantId, text: streamEvent.text })
            } else if (streamEvent.type === "finish") {
              if (streamEvent.usage && typeof streamEvent.usage === "object") {
                const usage = streamEvent.usage as { readonly inputTokens?: number; readonly outputTokens?: number; readonly totalTokens?: number }
                setTokenUsage({
                  input: usage.inputTokens ?? 0,
                  output: usage.outputTokens ?? 0,
                  total: usage.totalTokens ?? 0,
                })
              }
              dispatch({ type: "finish", assistantId })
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

  const handleSelectProvider = (providerId: string): void => {
    setSelectedProvider(providerId)
  }

  const handleSelectModel = (modelId: string): void => {
    setSelectedModel(modelId)
  }

  const handleRefreshModels = async (providerId: string): Promise<void> => {
    try {
      const catalog = await client.listProviderModels(providerId, true)
      setAvailableModels(catalog.models)
    } catch (err: unknown) {
      void err
    }
  }

  return (
    <section className="flex flex-1 flex-col min-w-0">
      {/* Top Header */}
      <header className="h-11 shrink-0 flex items-center justify-between gap-3 border-b border-[var(--color-border)] px-4 bg-[var(--color-surface)]">
        <div className="flex items-center gap-3">
          <IconButton
            variant="ghost"
            size="sm"
            label="Toggle sidebar"
            onClick={() => {}}
            icon={
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                <path d="M4 5h8M4 8h8M4 11h8" />
              </svg>
            }
          />
          {connectedProviders.length > 0 && (
            <div className="flex items-center gap-2">
              <Badge variant="neutral" label={selectedProvider} />
              <Text type="supporting" size="xsm" color="secondary">/</Text>
              <Badge variant="neutral" label={selectedModel || "—"} />
            </div>
          )}
        </div>
        <div className="flex items-center gap-2">
          {tokenUsage && (
            <Badge variant="info" label={`${tokenUsage.total} tokens`} />
          )}
          <Button
            variant="secondary"
            size="sm"
            label="Providers & Plugins (⌘,)"
            onClick={() => (onOpenProviders ? onOpenProviders() : setIsPickerOpen(true))}
          >
            <Kbd keys="⌘," />
          </Button>
        </div>
      </header>

      {/* Message Viewport */}
      <ChatView
        state={state}
        isEmpty={state.messages.length === 0}
        activeModel={selectedModel}
        onCopyCode={() => {}}
      />

      {/* Composer */}
      <div className="shrink-0 border-t border-[var(--color-border)] bg-[var(--color-surface)] px-4 py-3">
        <form
          onSubmit={(e) => {
            void handleSubmit(e)
          }}
          className="max-w-3xl mx-auto"
        >
          <Card padding={0} variant="muted">
            <div
              className="flex items-start gap-3 p-3"
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey && !isBusy && prompt.trim()) {
                  e.preventDefault()
                  void handleSubmit(e as unknown as React.FormEvent<HTMLFormElement>)
                }
              }}
            >
              <div className="flex-1 min-w-0">
                <TextArea
                  label="Prompt"
                  isLabelHidden
                  rows={1}
                  width="100%"
                  value={prompt}
                  onChange={setPrompt}
                  placeholder={connectedProviders.length === 0 ? "Connect a provider to start (⌘,)" : "Ask OpenAgent..."}
                />
              </div>
              {isBusy ? (
                <Button
                  variant="destructive"
                  size="sm"
                  label="Stop streaming (Esc)"
                  onClick={handleCancel}
                >
                  <span className="inline-flex items-center gap-1.5">
                    <Kbd keys="Esc" />
                    <span>Stop</span>
                  </span>
                </Button>
              ) : (
                <Button
                  type="submit"
                  variant="primary"
                  size="sm"
                  label="Send (Enter)"
                  isDisabled={prompt.trim().length === 0}
                >
                  Send
                </Button>
              )}
            </div>

            <Divider />

            {/* Composer Footer */}
            <div className="px-3 py-2 flex items-center justify-between">
              <div className="flex items-center gap-2">
                <Button
                  variant="ghost"
                  size="sm"
                  label="Select model & provider (⌘/)"
                  onClick={() => setIsPickerOpen(true)}
                  icon={
                    <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                      <circle cx="7" cy="7" r="5" />
                      <path d="M7 3v4M7 10v.01" />
                    </svg>
                  }
                >
                  <span className="inline-flex items-center gap-1.5">
                    <Text type="code" size="xsm">
                      {selectedModel || "Select model"}
                    </Text>
                    <Kbd keys="⌘/" />
                  </span>
                </Button>
                {selectedProvider && (
                  <IconButton
                    variant="secondary"
                    size="sm"
                    label="Refresh models"
                    onClick={() => {
                      void handleRefreshModels(selectedProvider)
                    }}
                    icon={
                      <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                        <path d="M6 1a5 5 0 1 0 0 10 5 5 0 0 0 0-10z" strokeLinecap="round" />
                        <path d="M6 1v3" strokeLinecap="round" />
                      </svg>
                    }
                  />
                )}
              </div>
              <div className="flex items-center gap-1.5 text-[11px] text-[var(--color-ink-subtle)]">
                <Kbd keys="Enter" />
                <Text type="supporting" size="xsm" color="secondary">Send</Text>
                <Kbd keys="Shift+Enter" />
                <Text type="supporting" size="xsm" color="secondary">Newline</Text>
                {isBusy && (
                  <>
                    <Kbd keys="Esc" />
                    <Text type="supporting" size="xsm" color="secondary">Stop</Text>
                  </>
                )}
              </div>
            </div>
          </Card>
        </form>
      </div>

      {/* Model/Provider Picker Popover */}
      <ModelProviderPicker
        client={client}
        providers={providers}
        selectedProvider={selectedProvider}
        selectedModel={selectedModel}
        onSelectProvider={handleSelectProvider}
        onSelectModel={handleSelectModel}
        onRefreshModels={(providerId) => {
          void handleRefreshModels(providerId)
        }}
        isOpen={isPickerOpen}
        onClose={() => setIsPickerOpen(false)}
      />
    </section>
  )
}