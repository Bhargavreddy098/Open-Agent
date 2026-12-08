import { Badge } from "@astryxdesign/core/Badge"
import { Button } from "@astryxdesign/core/Button"
import { ChatComposer } from "@astryxdesign/core/Chat"
import { Divider } from "@astryxdesign/core/Divider"
import { Icon } from "@astryxdesign/core/Icon"
import { IconButton } from "@astryxdesign/core/IconButton"
import { List, ListItem } from "@astryxdesign/core/List"
import { Popover } from "@astryxdesign/core/Popover"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextArea } from "@astryxdesign/core/TextArea"
import { TextInput } from "@astryxdesign/core/TextInput"
import { useEffect, useRef, useState, type ReactNode } from "react"
import type { ChatModelSelection } from "../App.tsx"
import { CATALOG_LABELS, type Catalogs, type LoadCatalog } from "../model-catalogs.ts"
import { SidecarHttpError, type SidecarClient } from "../transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { ChatMessage, ProviderSummary, SidecarSseError } from "../types/sidecar.ts"
import { ChatView } from "./ChatView.tsx"
import { ChevronUpIcon } from "./Icons.tsx"

type TokenUsage = {
  readonly inputTokens?: number
  readonly outputTokens?: number
  readonly totalTokens?: number
}

export interface ChatPanelProps {
  readonly client: SidecarClient
  readonly ipc: SidecarIpcBridge
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly selection?: ChatModelSelection | undefined
  readonly onSelectModel?: (providerId: string, modelId: string) => void
  readonly isWorkbenchOpen: boolean
  readonly isRailOpen: boolean
  readonly onToggleRail: () => void
  readonly onOpenProviders: () => void
  readonly footer?: ReactNode
  readonly resetVersion: number
  readonly isReady: boolean
}

export function ChatPanel({
  client,
  ipc,
  providers,
  catalogs,
  loadCatalog,
  selection,
  onSelectModel,
  isWorkbenchOpen,
  isRailOpen,
  onToggleRail,
  onOpenProviders,
  footer,
  resetVersion,
  isReady,
}: ChatPanelProps): React.JSX.Element {
  const [prompt, setPrompt] = useState("")
  const [messages, setMessages] = useState<ReadonlyArray<ChatMessage>>([])
  const [localSelection, setLocalSelection] = useState<ChatModelSelection | undefined>()
  const [isStreaming, setIsStreaming] = useState(false)
  const [isModelPickerOpen, setIsModelPickerOpen] = useState(false)
  const [usage, setUsage] = useState<TokenUsage>()
  const controllerRef = useRef<AbortController | null>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const isMac =
    typeof navigator !== "undefined" && navigator.platform.toUpperCase().indexOf("MAC") >= 0

  const activeSelection = selection ?? localSelection
  const connected = providers.filter((provider) => provider.status === "connected")
  const provider =
    connected.find((item) => item.providerId === activeSelection?.provider) ?? connected[0]
  const providerId = provider?.providerId
  const models = providerId ? catalogs[providerId]?.catalog?.models : undefined
  const model =
    models?.find((item) => activeSelection?.provider === providerId && item.id === activeSelection?.model)
      ?.id ??
    models?.find((item) => item.id === provider?.defaultModel)?.id ??
    models?.[0]?.id ??
    provider?.defaultModel

  const applySelection = (nextProvider: string, nextModel: string): void => {
    setLocalSelection({ provider: nextProvider, model: nextModel })
    onSelectModel?.(nextProvider, nextModel)
  }

  useEffect(() => {
    setMessages([])
    setPrompt("")
    setUsage(undefined)
    setIsStreaming(false)
    if (resetVersion > 0) inputRef.current?.focus()
    return () => {
      const controller = controllerRef.current
      controllerRef.current = null
      controller?.abort()
    }
  }, [resetVersion, client])

  useEffect(() => {
    if (isWorkbenchOpen) setIsModelPickerOpen(false)
    const onKeyDown = (event: KeyboardEvent): void => {
      if (isWorkbenchOpen || event.defaultPrevented || event.isComposing) return
      const modifier = isMac ? event.metaKey : event.ctrlKey
      if (modifier && event.key === "/" && isReady) {
        event.preventDefault()
        if (providerId) setIsModelPickerOpen((open) => !open)
        else onOpenProviders()
      } else if (event.key === "Escape" && !isModelPickerOpen && controllerRef.current) {
        event.preventDefault()
        controllerRef.current.abort()
        inputRef.current?.focus()
      }
    }
    window.addEventListener("keydown", onKeyDown)
    return () => window.removeEventListener("keydown", onKeyDown)
  }, [isWorkbenchOpen, isModelPickerOpen, providerId, isReady, onOpenProviders, isMac])

  const submit = async (value: string): Promise<void> => {
    const content = value.trim()
    if (!content || !providerId || !isReady || controllerRef.current) return
    const controller = new AbortController()
    controllerRef.current = controller
    const user: ChatMessage = { id: crypto.randomUUID(), role: "user", content }
    const assistant: ChatMessage = {
      id: crypto.randomUUID(),
      role: "assistant",
      content: "",
      isStreaming: true,
    }
    const history = messages
      .filter((message) => message.content.trim())
      .map(({ role, content: text }) => ({ role, content: text }))

    const updateAssistant = (update: (message: ChatMessage) => ChatMessage): void => {
      setMessages((previous) =>
        previous.map((message) => (message.id === assistant.id ? update(message) : message)),
      )
    }
    const showError = (error: SidecarSseError): void => {
      updateAssistant((message) => ({ ...message, error, isStreaming: false }))
    }

    setMessages((previous) => [...previous, user, assistant])
    setPrompt("")
    setUsage(undefined)
    setIsStreaming(true)

    try {
      await client.streamChat(
        {
          provider: providerId,
          ...(model ? { model } : {}),
          ...(history.length
            ? { messages: [...history, { role: user.role, content }] }
            : { prompt: content }),
        },
        {
          signal: controller.signal,
          onEvent: (event) => {
            if (controllerRef.current !== controller || controller.signal.aborted) return
            if (event.type === "text-delta" && typeof event.text === "string") {
              const delta = event.text
              updateAssistant((message) => ({ ...message, content: message.content + delta }))
            } else if (event.type === "finish" && event.usage && typeof event.usage === "object") {
              setUsage(event.usage as TokenUsage)
            } else if (event.type === "error" && event.error && typeof event.error === "object") {
              showError(event.error as SidecarSseError)
            }
          },
        },
      )
    } catch (error: unknown) {
      if (!controller.signal.aborted) {
        showError(
          error instanceof SidecarHttpError
            ? {
                kind: "http",
                message: error.message,
                code: error.code,
                status: error.status,
                isRetryable: error.status === 429 || error.status >= 500,
              }
            : {
                kind: "transport",
                message: error instanceof Error ? error.message : "Could not stream the response",
                isRetryable: false,
              },
        )
      }
    } finally {
      if (controllerRef.current === controller) {
        controllerRef.current = null
        updateAssistant((message) => ({ ...message, isStreaming: false }))
        setIsStreaming(false)
      }
    }
  }

  const total =
    usage?.totalTokens ??
    (usage?.inputTokens != null && usage.outputTokens != null
      ? usage.inputTokens + usage.outputTokens
      : undefined)
  const tokenLabel =
    total != null
      ? total.toLocaleString() + " tokens"
      : [
          usage?.inputTokens != null ? usage.inputTokens.toLocaleString() + " in" : "",
          usage?.outputTokens != null ? usage.outputTokens.toLocaleString() + " out" : "",
        ]
          .filter(Boolean)
          .join(" / ")

  return (
    <Stack as="main" height="100%" className="min-h-0 min-w-0 flex-1 bg-canvas">
      <Stack
        as="header"
        direction="horizontal"
        align="center"
        justify="between"
        gap={2}
        className="h-12 shrink-0 border-b border-line px-4"
      >
        <Stack direction="horizontal" align="center" gap={2} className="min-w-0">
          <IconButton
            size="sm"
            variant="ghost"
            label={isRailOpen ? "Hide sidebar" : "Show sidebar"}
            icon={<Icon icon="viewColumns" size="sm" />}
            onClick={onToggleRail}
          />
          {providerId && model ? (
            <ModelPickerTrigger
              providers={connected}
              catalogs={catalogs}
              loadCatalog={loadCatalog}
              selectedProvider={providerId}
              selectedModel={model}
              isOpen={isModelPickerOpen}
              onOpenChange={setIsModelPickerOpen}
              onSelect={(nextProvider, nextModel) => {
                applySelection(nextProvider, nextModel)
                setIsModelPickerOpen(false)
                inputRef.current?.focus()
              }}
              onOpenSettings={onOpenProviders}
            />
          ) : (
            <Button
              variant="secondary"
              size="sm"
              label="Configure model"
              endContent={<Icon icon="chevronRight" size="xsm" />}
              onClick={onOpenProviders}
            >
              No model selected · Configure
            </Button>
          )}
        </Stack>
        <Stack direction="horizontal" align="center" gap={2} className="shrink-0">
          {footer}
          {tokenLabel && (
            <Text type="code" size="xsm" color="secondary" hasTabularNumbers>
              {tokenLabel}
            </Text>
          )}
        </Stack>
      </Stack>

      <ChatView
        messages={messages}
        model={model}
        hasProvider={!!provider}
        ipc={ipc}
        onOpenProviders={onOpenProviders}
      />

      <Stack className="mx-auto w-full max-w-transcript shrink-0 px-6 pb-6 pt-2">
        <div className="rounded-composer border border-border-control bg-canvas shadow-composer transition-[border-color,box-shadow] duration-150 focus-within:border-accent focus-within:ring-[3px] focus-within:ring-black/[0.06]">
          <ChatComposer
            value={prompt}
            onChange={setPrompt}
            onSubmit={(value) => void submit(value)}
            onStop={() => {
              controllerRef.current?.abort()
              inputRef.current?.focus()
            }}
            density="compact"
            elevation="none"
            isDisabled={!isReady || !provider}
            isStopShown={isStreaming}
            input={
              <TextArea
                ref={inputRef}
                label="Prompt"
                isLabelHidden
                size="sm"
                width="100%"
                rows={2}
                value={prompt}
                onChange={setPrompt}
                placeholder={provider ? "Ask OpenAgent…" : "Message"}
                isDisabled={!isReady || !provider}
                controlClassName="border-0! bg-transparent! shadow-none! [&_textarea]:max-h-44 [&_textarea]:resize-none [&_textarea]:[field-sizing:content] px-4 pt-3 pb-2 text-[14px] leading-relaxed text-ink placeholder:text-tertiary"
                onKeyDown={(event) => {
                  if (
                    event.key === "Enter" &&
                    !event.shiftKey &&
                    !event.nativeEvent.isComposing &&
                    event.keyCode !== 229
                  ) {
                    event.preventDefault()
                    void submit(prompt)
                  }
                }}
              />
            }
          />
        </div>
      </Stack>
    </Stack>
  )
}

function ModelPickerTrigger({
  providers,
  catalogs,
  loadCatalog,
  selectedProvider,
  selectedModel,
  isOpen,
  onOpenChange,
  onSelect,
  onOpenSettings,
}: {
  readonly providers: ReadonlyArray<ProviderSummary>
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly selectedProvider: string | undefined
  readonly selectedModel: string | undefined
  readonly isOpen: boolean
  readonly onOpenChange: (open: boolean) => void
  readonly onSelect: (providerId: string, modelId: string) => void
  readonly onOpenSettings: () => void
}): React.JSX.Element {
  const [query, setQuery] = useState("")

  const search = query.trim().toLowerCase()
  const groups = providers
    .map((provider) => {
      const entry = catalogs[provider.providerId]
      const ids =
        entry?.catalog?.models.map(({ id }) => id) ??
        (provider.defaultModel ? [provider.defaultModel] : [])
      const models = ids.filter((id) =>
        (provider.name + " " + provider.providerId + " " + id).toLowerCase().includes(search),
      )
      return { provider, entry, models }
    })
    .filter(({ models }) => !search || models.length > 0)

  const providerNames: Record<string, string> = {
    openai: "OpenAI",
    anthropic: "Anthropic",
    google: "Google Gemini",
  }

  const popoverContent = (
    <Stack gap={0} className="max-h-[420px] overflow-hidden">
      <div className="p-2">
        <TextInput
          type="search"
          label="Search models"
          placeholder="Search models"
          size="sm"
          startIcon="search"
          isLabelHidden
          hasAutoFocus
          value={query}
          onChange={setQuery}
          onEnter={() => {
            const [group] = groups
            const first = group?.models[0]
            if (first && groups.reduce((count, item) => count + item.models.length, 0) === 1) {
              onSelect(group.provider.providerId, first)
              setQuery("")
            }
          }}
        />
      </div>
      <Stack className="max-h-[360px] overflow-y-auto overscroll-contain">
        {!groups.length && (
          <Stack padding={3}>
            <Text size="sm" color="secondary">
              No matching models
            </Text>
          </Stack>
        )}
        {groups.map(({ provider, entry, models }) => (
          <Stack key={provider.providerId} gap={0} className="border-t border-line">
            <Stack
              direction="horizontal"
              align="center"
              justify="between"
              gap={2}
              paddingInline={3}
              paddingBlock={2}
            >
              <Stack direction="horizontal" align="center" gap={2}>
                <StatusDot
                  variant={provider.status === "connected" ? "success" : "neutral"}
                  label={provider.status}
                />
                <Text type="label" size="sm" weight="semibold">
                  {providerNames[provider.providerId] ?? provider.name}
                </Text>
                {entry?.catalog && (
                  <Badge
                    variant={entry.catalog.source === "remote" ? "success" : "warning"}
                    label={CATALOG_LABELS[entry.catalog.source]}
                  />
                )}
              </Stack>
              <IconButton
                size="sm"
                variant="ghost"
                label={"Refresh models for " + provider.name}
                isLoading={entry?.isLoading ?? false}
                icon={<Icon icon="arrowsUpDown" size="sm" />}
                onClick={() => void loadCatalog(provider.providerId, true)}
              />
            </Stack>
            {entry?.error && (
              <Stack paddingInline={3} paddingBlockEnd={2}>
                <Text size="sm" color="secondary">
                  {entry.error}
                </Text>
              </Stack>
            )}
            {!models.length && (
              <Stack paddingInline={3} paddingBlockEnd={2}>
                <Text size="sm" color="secondary">
                  {entry?.isLoading ? "Loading models…" : "No models returned"}
                </Text>
              </Stack>
            )}
            <List density="compact" edge="flush">
              {models.map((id) => (
                <ListItem
                  key={id}
                  itemKey={id}
                  label={
                    <Text type="code" size="sm">
                      {id}
                    </Text>
                  }
                  isSelected={selectedProvider === provider.providerId && selectedModel === id}
                  endContent={
                    selectedProvider === provider.providerId && selectedModel === id ? (
                      <StatusDot variant="success" label="Active model" />
                    ) : undefined
                  }
                  onClick={() => {
                    onSelect(provider.providerId, id)
                    setQuery("")
                  }}
                />
              ))}
            </List>
          </Stack>
        ))}
        <Divider />
        <Stack padding={2}>
          <Button
            variant="ghost"
            size="sm"
            width="100%"
            label="Configure providers & models"
            icon={<Icon icon="wrench" size="sm" />}
            onClick={() => {
              setQuery("")
              onOpenChange(false)
              onOpenSettings()
            }}
          />
        </Stack>
      </Stack>
    </Stack>
  )

  const triggerButton = (
    <Button
      variant="secondary"
      size="sm"
      label="Select model"
      icon={
        <StatusDot
          variant={selectedProvider ? "success" : "neutral"}
          label={selectedProvider ? "Selected" : "None"}
        />
      }
      endContent={<Icon icon={isOpen ? ChevronUpIcon : "chevronDown"} size="xsm" />}
    >
      <Text type="code" size="xsm" maxLines={1}>
        {selectedModel ?? "Select model"}
      </Text>
    </Button>
  )

  return (
    <Popover
      label="Select model and provider"
      placement="above"
      width="320px"
      padding={0}
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) setQuery("")
        onOpenChange(open)
      }}
      content={popoverContent}
    >
      {triggerButton}
    </Popover>
  )
}
