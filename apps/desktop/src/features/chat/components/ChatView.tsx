import markUrl from "../../../assets/openagent-mark.svg"
import { ProviderLogo } from "../../../components/index.ts"
import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { ChatToolCalls, type ChatToolCallItem } from "@astryxdesign/core/Chat"
import { CodeBlock } from "@astryxdesign/core/CodeBlock"
import { Heading } from "@astryxdesign/core/Heading"
import { Icon } from "@astryxdesign/core/Icon"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Markdown } from "@astryxdesign/core/Markdown"
import { Spinner } from "@astryxdesign/core/Spinner"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot, type StatusDotVariant } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useRef, useState } from "react"
import type { EffectiveChatTarget } from "../chatTypes.ts"
import type { ProviderRosterEntry } from "../../providers/index.ts"
import { escapeShortcutLabel } from "../../../platform/index.ts"
import type { SidecarIpcBridge } from "../../../transport/index.ts"
import type {
  AgentRunMetadata,
  AgentRunStatus,
  AgentRunTerminalStatus,
  AgentToolCallEntry,
  ChatMessage,
  ProviderLoadStatus,
  SidecarSseError,
  SidecarStatus,
} from "../../../contracts/index.ts"

const AGENT_TERMINAL_STATUS_UI: Record<
  AgentRunTerminalStatus,
  { label: string; variant: StatusDotVariant }
> = {
  completed: { label: "Completed", variant: "success" },
  max_turns: { label: "Max turns reached", variant: "warning" },
  timeout: { label: "Timed out", variant: "warning" },
  cancelled: { label: "Cancelled", variant: "neutral" },
  error: { label: "Failed", variant: "error" },
}

const isActiveAgentStatus = (
  status: AgentRunStatus,
): status is "starting" | "running_model" | "running_tools" => {
  return status === "starting" || status === "running_model" || status === "running_tools"
}

const formatDuration = (ms: number): string => {
  if (ms < 1000) return `${Math.max(0, Math.round(ms))}ms`
  return `${(ms / 1000).toFixed(1)}s`
}

const formatTurnLabel = (agentRun: AgentRunMetadata): string | undefined => {
  if (agentRun.turn <= 0) return undefined
  if (agentRun.maxTurns !== undefined) {
    return `Turn ${agentRun.turn}/${agentRun.maxTurns}`
  }
  return `Turn ${agentRun.turn}`
}

const formatAgentRunStatus = (agentRun: AgentRunMetadata): string => {
  const turnLabel = formatTurnLabel(agentRun)
  const durationLabel =
    agentRun.durationMs !== undefined ? formatDuration(agentRun.durationMs) : undefined

  if (agentRun.status === "starting") return "Starting agent run"
  if (agentRun.status === "running_model") {
    return [turnLabel, "Running model"].filter(Boolean).join(" · ")
  }
  if (agentRun.status === "running_tools") {
    return [turnLabel, "Running tools"].filter(Boolean).join(" · ")
  }

  const terminalLabel = AGENT_TERMINAL_STATUS_UI[agentRun.status].label
  return [terminalLabel, turnLabel, durationLabel].filter(Boolean).join(" · ")
}

const formatToolPayload = (value: unknown): string => {
  if (typeof value === "string") return value
  if (value === undefined) return ""
  try {
    return JSON.stringify(value, null, 2) ?? String(value)
  } catch (err) {
    console.debug("Tool payload stringify error:", err)
    return String(value)
  }
}

const extractToolErrorMessage = (output: unknown): string | undefined => {
  if (typeof output === "string" && output.trim().length > 0) return output
  if (typeof output === "object" && output !== null) {
    const obj = output as { error?: unknown; message?: unknown }
    if (typeof obj.error === "string" && obj.error.trim().length > 0) return obj.error
    if (typeof obj.message === "string" && obj.message.trim().length > 0) return obj.message
  }
  return undefined
}

const toChatToolCallItem = (entry: AgentToolCallEntry): ChatToolCallItem => {
  const hasInput = entry.input !== undefined
  const hasOutput = entry.output !== undefined

  return {
    key: `${entry.turn}:${entry.id}`,
    name: entry.name,
    status: entry.status,
    ...(entry.finishedAt !== undefined
      ? { duration: formatDuration(entry.finishedAt - entry.startedAt) }
      : {}),
    ...(entry.status === "error"
      ? { errorMessage: extractToolErrorMessage(entry.output) ?? "Tool execution failed" }
      : {}),
    ...(hasInput || hasOutput
      ? {
          resultDetail: (
            <Stack gap={2}>
              {hasInput && (
                <Stack gap={1}>
                  <Text type="supporting" size="xsm" color="secondary">
                    Input
                  </Text>
                  <CodeBlock
                    code={formatToolPayload(entry.input)}
                    language="json"
                    size="sm"
                    width="100%"
                  />
                </Stack>
              )}
              {hasOutput && (
                <Stack gap={1}>
                  <Text type="supporting" size="xsm" color="secondary">
                    {entry.isError ? "Error output" : "Output"}
                  </Text>
                  <CodeBlock
                    code={formatToolPayload(entry.output)}
                    language={typeof entry.output === "string" ? "plaintext" : "json"}
                    size="sm"
                    width="100%"
                  />
                </Stack>
              )}
            </Stack>
          ),
        }
      : {}),
  }
}

const getErrorBannerTitle = (error: SidecarSseError): string => {
  if (error.status === 429 || error.kind === "rate-limit") return "Rate limit reached"
  if (error.kind === "restart") return "Runtime restarted"
  return "Reply interrupted"
}

const getErrorBannerDescription = (error: SidecarSseError): string => {
  return [
    error.message,
    error.code ? `Code ${error.code}` : "",
    error.status ? `HTTP ${error.status}` : "",
    error.isRetryable ? "Retry available" : "",
  ]
    .filter(Boolean)
    .join(" · ")
}

interface ChatEmptyStateProps {
  target: EffectiveChatTarget | undefined
  providerLoadStatus: ProviderLoadStatus
  providerLoadError: string | undefined
  onRetryProviders: (() => void) | undefined
  isPreview: boolean
  sidecarStatus: SidecarStatus | undefined
  onOpenModelSettings: () => void
  onOpenSidecarSettings: (() => void) | undefined
}

const ChatEmptyState = ({
  target,
  providerLoadStatus,
  providerLoadError,
  onRetryProviders,
  isPreview,
  sidecarStatus,
  onOpenModelSettings,
  onOpenSidecarSettings,
}: ChatEmptyStateProps) => {
  const renderWelcomeStatus = () => {
    if (target) {
      return (
        <>
          <Text size="sm" color="secondary">
            Ready with the active model below. Press Enter to send.
          </Text>
          <div className="oa-active-model">
            <ProviderLogo
              providerId={target.provider.brandId}
              name={target.provider.displayName}
              size="sm"
            />
            <Text type="code" size="sm" color="secondary" className="min-w-0 break-all">
              {target.provider.displayName} / {target.model}
            </Text>
          </div>
          <Stack direction="horizontal" justify="center" wrap="wrap" gap={4}>
            <Text type="supporting" size="sm" color="secondary">
              <Kbd keys="Enter" /> Send
            </Text>
            <Text type="supporting" size="sm" color="secondary">
              <Kbd keys="Shift+Enter" /> New line
            </Text>
            <Text type="supporting" size="sm" color="secondary">
              <Kbd keys={escapeShortcutLabel()} /> Stop
            </Text>
          </Stack>
        </>
      )
    }

    if (providerLoadStatus === "error") {
      return (
        <Stack gap={3} align="center" paddingBlockStart={1} className="w-full max-w-md text-left">
          <Stack role="alert" width="100%">
            <Banner
              status="error"
              elevation="none"
              title="Could not load providers"
              description={
                providerLoadError ?? "The local runtime returned an error while loading providers."
              }
              {...(onRetryProviders
                ? {
                    endContent: (
                      <Button
                        size="sm"
                        variant="secondary"
                        label="Retry"
                        onClick={onRetryProviders}
                      />
                    ),
                  }
                : {})}
            />
          </Stack>
        </Stack>
      )
    }

    if (!isPreview && sidecarStatus?.state === "error") {
      return (
        <Stack gap={3} align="center" paddingBlockStart={1} className="w-full max-w-md text-left">
          <Stack role="alert" width="100%">
            <Banner
              status="error"
              elevation="none"
              title="Local runtime unavailable"
              description={
                sidecarStatus.lastError ??
                "The local sidecar process is not running. Open Sidecar settings to inspect or restart it."
              }
              {...(onOpenSidecarSettings
                ? {
                    endContent: (
                      <Button
                        size="sm"
                        variant="secondary"
                        label="Open Sidecar"
                        onClick={onOpenSidecarSettings}
                      />
                    ),
                  }
                : {})}
            />
          </Stack>
        </Stack>
      )
    }

    return (
      <Stack gap={3} align="center">
        <Text size="sm" color="secondary">
          Connect a provider and choose a model in Settings to start chatting.
        </Text>
        <Button
          label="Choose a model"
          variant="secondary"
          size="md"
          endContent={<Icon icon="chevronRight" size="sm" />}
          onClick={onOpenModelSettings}
        />
      </Stack>
    )
  }

  return (
    <Stack
      align="center"
      justify="center"
      gap={3}
      className="oa-chat-welcome mx-auto w-full max-w-transcript flex-1 px-6 py-8 text-center"
    >
      {isPreview && (
        <Banner
          status="info"
          title="Browser preview"
          description="Native desktop controls and live provider requests are disabled outside Tauri."
          elevation="none"
        />
      )}

      <div className="oa-welcome-mark">
        <img src={markUrl} alt="" draggable={false} />
      </div>
      <div className="oa-welcome-heading">
        <Heading level={2}>Start a chat</Heading>
      </div>

      {renderWelcomeStatus()}
    </Stack>
  )
}

interface ChatViewProps {
  messages: ReadonlyArray<ChatMessage>
  target: EffectiveChatTarget | undefined
  roster?: ReadonlyArray<ProviderRosterEntry> | undefined
  providerLoadStatus?: ProviderLoadStatus | undefined
  providerLoadError?: string | undefined
  onRetryProviders?: (() => void) | undefined
  isPreview: boolean
  sidecarStatus?: SidecarStatus | undefined
  ipc: SidecarIpcBridge
  onOpenModelSettings: () => void
  onOpenSidecarSettings?: (() => void) | undefined
}

export const ChatView = ({
  messages,
  target,
  roster = [],
  providerLoadStatus = "idle",
  providerLoadError,
  onRetryProviders,
  isPreview,
  sidecarStatus,
  ipc,
  onOpenModelSettings,
  onOpenSidecarSettings,
}: ChatViewProps) => {
  const viewportRef = useRef<HTMLElement>(null)
  const shouldFollowStreamRef = useRef(true)
  const [linkError, setLinkError] = useState("")

  useEffect(() => {
    const element = viewportRef.current
    if (messages.length === 0) {
      shouldFollowStreamRef.current = true
    }
    if (element && shouldFollowStreamRef.current) {
      element.scrollTop = element.scrollHeight
    }
  }, [messages])

  const handleScroll = (event: React.UIEvent<HTMLElement>) => {
    const element = event.currentTarget
    shouldFollowStreamRef.current =
      element.scrollHeight - element.scrollTop - element.clientHeight < 64
  }

  const handleOpenExternalLink = async (href: string) => {
    try {
      const parsedUrl = new URL(href)
      if (parsedUrl.protocol !== "https:") {
        throw new Error("Only https:// links can be opened externally")
      }
      if (!ipc.openExternalUrl) return
      await ipc.openExternalUrl(parsedUrl.toString())
      setLinkError("")
    } catch (err) {
      setLinkError(err instanceof Error ? err.message : "Could not open the link")
    }
  }

  const visibleLinkError = messages.length === 0 ? "" : linkError

  return (
    <Stack
      as="section"
      aria-label="Conversation"
      ref={viewportRef}
      className="min-h-0 flex-1 overflow-y-auto overscroll-contain"
      onScroll={handleScroll}
    >
      {messages.length === 0 ? (
        <ChatEmptyState
          target={target}
          providerLoadStatus={providerLoadStatus}
          providerLoadError={providerLoadError}
          onRetryProviders={onRetryProviders}
          isPreview={isPreview}
          sidecarStatus={sidecarStatus}
          onOpenModelSettings={onOpenModelSettings}
          onOpenSidecarSettings={onOpenSidecarSettings}
        />
      ) : (
        <Stack className="mx-auto w-full max-w-transcript gap-message-gap px-6 pt-messages-top pb-6">
          {messages.map((message) => {
            if (message.role === "user") {
              return (
                <Stack
                  key={message.id}
                  as="article"
                  aria-label="You"
                  className="oa-message-user max-w-bubble self-end rounded-bubble bg-pane px-3 py-2 shadow-low"
                >
                  <Text className="whitespace-pre-wrap wrap-anywhere text-sm leading-normal text-ink">
                    {message.content}
                  </Text>
                </Stack>
              )
            }

            const hasToolCalls = Boolean(message.toolCalls && message.toolCalls.length > 0)
            const hasContent =
              Boolean(message.content) ||
              Boolean(message.isStreaming) ||
              Boolean(message.error) ||
              Boolean(message.agentRun) ||
              hasToolCalls

            if (!hasContent) return null

            const matchedProvider = message.metadata
              ? roster.find((entry) => entry.providerId === message.metadata?.providerId)
              : undefined
            const provenanceName = matchedProvider?.displayName ?? message.metadata?.providerId

            return (
              <Stack key={message.id} as="article" aria-label="OpenAgent" gap={2} width="100%">
                {message.metadata && provenanceName && (
                  <div className="oa-message-provenance">
                    <ProviderLogo
                      providerId={matchedProvider?.brandId}
                      name={provenanceName}
                      size="sm"
                    />
                    <Text type="code" size="xsm" color="secondary" className="min-w-0 break-all">
                      {`${provenanceName} / ${message.metadata.modelId}`}
                    </Text>
                  </div>
                )}

                {message.agentRun && (
                  <Stack direction="horizontal" gap={2} align="center" aria-live="polite">
                    {isActiveAgentStatus(message.agentRun.status) ? (
                      <Spinner size="sm" />
                    ) : (
                      <StatusDot
                        variant={AGENT_TERMINAL_STATUS_UI[message.agentRun.status].variant}
                        label={AGENT_TERMINAL_STATUS_UI[message.agentRun.status].label}
                      />
                    )}
                    <Text type="supporting" size="sm" color="secondary" hasTabularNumbers>
                      {formatAgentRunStatus(message.agentRun)}
                    </Text>
                  </Stack>
                )}

                {hasToolCalls && message.toolCalls && (
                  <ChatToolCalls
                    defaultIsExpanded
                    calls={message.toolCalls.map((entry) => toChatToolCallItem(entry))}
                  />
                )}

                {message.content && (
                  <Markdown
                    density="compact"
                    headingLevelStart={2}
                    contentWidth="100%"
                    isStreaming={message.isStreaming ?? false}
                    onLinkClick={(href, event) => {
                      event.preventDefault()
                      void handleOpenExternalLink(href)
                      return false
                    }}
                  >
                    {message.content}
                  </Markdown>
                )}

                {message.isStreaming && !message.agentRun && (
                  <Stack direction="horizontal" gap={2} align="center" aria-live="polite">
                    <Spinner size="sm" />
                    <Text type="supporting" size="sm" color="secondary">
                      {message.content ? "Streaming reply" : "Waiting for reply"}
                    </Text>
                  </Stack>
                )}

                {message.error && (
                  <Stack role="alert">
                    <Banner
                      status="error"
                      elevation="none"
                      title={getErrorBannerTitle(message.error)}
                      description={getErrorBannerDescription(message.error)}
                    />
                  </Stack>
                )}
              </Stack>
            )
          })}

          {visibleLinkError && <Banner status="error" elevation="none" title={visibleLinkError} />}
        </Stack>
      )}
    </Stack>
  )
}
