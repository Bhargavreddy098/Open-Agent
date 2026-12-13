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
import type { EffectiveChatTarget } from "../contracts.ts"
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
  SidecarStatus,
} from "../../../contracts/index.ts"

const AGENT_TERMINAL_STATUS_UI: Readonly<
  Record<AgentRunTerminalStatus, { readonly label: string; readonly variant: StatusDotVariant }>
> = {
  completed: { label: "Completed", variant: "success" },
  max_turns: { label: "Max turns reached", variant: "warning" },
  timeout: { label: "Timed out", variant: "warning" },
  cancelled: { label: "Cancelled", variant: "neutral" },
  error: { label: "Failed", variant: "error" },
}

function isActiveAgentStatus(
  status: AgentRunStatus,
): status is "starting" | "running_model" | "running_tools" {
  return status === "starting" || status === "running_model" || status === "running_tools"
}

function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.max(0, Math.round(ms))}ms`
  return `${(ms / 1000).toFixed(1)}s`
}

function formatAgentRunStatus(agentRun: AgentRunMetadata): string {
  const turnLabel =
    agentRun.turn > 0
      ? agentRun.maxTurns !== undefined
        ? `Turn ${agentRun.turn}/${agentRun.maxTurns}`
        : `Turn ${agentRun.turn}`
      : undefined
  const durationLabel = agentRun.durationMs !== undefined ? formatDuration(agentRun.durationMs) : undefined

  if (agentRun.status === "starting") {
    return "Starting agent run"
  }
  if (agentRun.status === "running_model") {
    return [turnLabel, "Running model"].filter(Boolean).join(" · ")
  }
  if (agentRun.status === "running_tools") {
    return [turnLabel, "Running tools"].filter(Boolean).join(" · ")
  }
  const terminalLabel = AGENT_TERMINAL_STATUS_UI[agentRun.status].label
  return [terminalLabel, turnLabel, durationLabel].filter(Boolean).join(" · ")
}

function formatToolPayload(value: unknown): string {
  if (typeof value === "string") return value
  if (value === undefined) return ""
  try {
    return JSON.stringify(value, null, 2) ?? String(value)
  } catch (err: unknown) {
    void err
    return String(value)
  }
}

function extractToolErrorMessage(output: unknown): string | undefined {
  if (typeof output === "string" && output.trim().length > 0) return output
  if (typeof output === "object" && output !== null) {
    const obj = output as { readonly error?: unknown; readonly message?: unknown }
    if (typeof obj.error === "string" && obj.error.trim().length > 0) return obj.error
    if (typeof obj.message === "string" && obj.message.trim().length > 0) return obj.message
  }
  return undefined
}

function toChatToolCallItem(entry: AgentToolCallEntry): ChatToolCallItem {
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

interface ChatViewProps {
  readonly messages: ReadonlyArray<ChatMessage>
  readonly target: EffectiveChatTarget | undefined
  readonly roster?: ReadonlyArray<ProviderRosterEntry> | undefined
  readonly providerLoadStatus?: ProviderLoadStatus | undefined
  readonly providerLoadError?: string | undefined
  readonly onRetryProviders?: (() => void) | undefined
  readonly isPreview: boolean
  readonly sidecarStatus?: SidecarStatus | undefined
  readonly ipc: SidecarIpcBridge
  readonly onOpenModelSettings: () => void
  readonly onOpenSidecarSettings?: (() => void) | undefined
}

export function ChatView({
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
}: ChatViewProps): React.JSX.Element {
  const viewport = useRef<HTMLElement>(null)
  const followStream = useRef(true)
  const [linkError, setLinkError] = useState<string>()

  useEffect(() => {
    const element = viewport.current
    if (messages.length === 0) {
      followStream.current = true
      setLinkError(undefined)
    }
    if (element && followStream.current) {
      element.scrollTop = element.scrollHeight
    }
  }, [messages])

  const openLink = async (href: string): Promise<void> => {
    try {
      const parsed = new URL(href)
      if (parsed.protocol !== "https:") {
        throw new Error("Only https:// links can be opened externally")
      }
      if (!ipc.openExternalUrl) return
      await ipc.openExternalUrl(parsed.toString())
      setLinkError(undefined)
    } catch (error: unknown) {
      setLinkError(error instanceof Error ? error.message : "Could not open the link")
    }
  }

  return (
    <Stack
      as="section"
      aria-label="Conversation"
      ref={viewport}
      className="min-h-0 flex-1 overflow-y-auto overscroll-contain"
      onScroll={(event) => {
        const element = event.currentTarget
        followStream.current =
          element.scrollHeight - element.scrollTop - element.clientHeight < 64
      }}
    >
      {messages.length === 0 ? (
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

          <div className="oa-welcome-mark"><img src={markUrl} alt="" draggable={false} /></div>
          <div className="oa-welcome-heading"><Heading level={2}>Start a chat</Heading></div>

          {target ? (
            <>
              <Text size="sm" color="secondary">
                Ready with the active model below. Press Enter to send.
              </Text>
              <div className="oa-active-model">
                <ProviderLogo providerId={target.provider.brandId} name={target.provider.displayName} size="sm" />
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
          ) : providerLoadStatus === "error" ? (
            <Stack gap={3} align="center" paddingBlockStart={1} className="w-full max-w-md text-left">
              <Stack role="alert" width="100%">
                <Banner
                  status="error"
                  elevation="none"
                  title="Could not load providers"
                  description={
                    providerLoadError ??
                    "The local runtime returned an error while loading providers."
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
          ) : !isPreview && sidecarStatus?.state === "error" ? (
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
          ) : (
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
          )}
        </Stack>
      ) : (
        <Stack className="mx-auto w-full max-w-transcript gap-message-gap px-6 pt-messages-top pb-6">
          {messages.map((message) =>
            message.role === "user" ? (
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
            ) : (
              (message.content ||
                message.isStreaming ||
                message.error ||
                message.agentRun ||
                (message.toolCalls && message.toolCalls.length > 0)) && (
                <Stack key={message.id} as="article" aria-label="OpenAgent" gap={2} width="100%">
                  {message.metadata && (
                    <div className="oa-message-provenance">
                      <ProviderLogo providerId={roster.find(p => p.providerId === message.metadata?.providerId)?.brandId}
                        name={roster.find(p => p.providerId === message.metadata?.providerId)?.displayName ?? message.metadata.providerId} size="sm" />
                      <Text type="code" size="xsm" color="secondary" className="min-w-0 break-all">
                        {(roster.find((p) => p.providerId === message.metadata?.providerId)
                          ?.displayName ?? message.metadata.providerId) + " / " + message.metadata.modelId}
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
                  {message.toolCalls && message.toolCalls.length > 0 && (
                    <ChatToolCalls
                      defaultIsExpanded
                      calls={message.toolCalls.map((tc) => toChatToolCallItem(tc))}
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
                        void openLink(href)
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
                        title={
                          message.error.status === 429 || message.error.kind === "rate-limit"
                            ? "Rate limit reached"
                            : message.error.kind === "restart"
                              ? "Runtime restarted"
                              : "Reply interrupted"
                        }
                        description={[
                          message.error.message,
                          message.error.code ? `Code ${message.error.code}` : "",
                          message.error.status ? `HTTP ${message.error.status}` : "",
                          message.error.isRetryable ? "Retry available" : "",
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      />
                    </Stack>
                  )}
                </Stack>
              )
            ),
          )}
          {linkError && <Banner status="error" elevation="none" title={linkError} />}
        </Stack>
      )}
    </Stack>
  )
}
