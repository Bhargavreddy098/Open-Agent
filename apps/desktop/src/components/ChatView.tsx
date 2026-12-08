import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Heading } from "@astryxdesign/core/Heading"
import { Icon } from "@astryxdesign/core/Icon"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Markdown } from "@astryxdesign/core/Markdown"
import { Spinner } from "@astryxdesign/core/Spinner"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useRef, useState } from "react"
import type { EffectiveChatTarget, ProviderRosterEntry } from "../chat-session.ts"
import { escapeShortcutLabel } from "../design-tokens.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { ChatMessage, ProviderLoadStatus } from "../types/sidecar.ts"
import { TerminalGlyph } from "./Icons.tsx"

interface ChatViewProps {
  readonly messages: ReadonlyArray<ChatMessage>
  readonly target: EffectiveChatTarget | undefined
  readonly roster?: ReadonlyArray<ProviderRosterEntry> | undefined
  readonly providerLoadStatus?: ProviderLoadStatus | undefined
  readonly providerLoadError?: string | undefined
  readonly onRetryProviders?: (() => void) | undefined
  readonly isPreview: boolean
  readonly ipc: SidecarIpcBridge
  readonly onOpenModelSettings: () => void
}

export function ChatView({
  messages,
  target,
  roster = [],
  providerLoadStatus = "idle",
  providerLoadError,
  onRetryProviders,
  isPreview,
  ipc,
  onOpenModelSettings,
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
          className="mx-auto w-full max-w-transcript flex-1 px-6 py-8 text-center"
        >
          {isPreview && (
            <Banner
              status="info"
              title="Browser preview"
              description="Native desktop controls and live provider requests are disabled outside Tauri."
              elevation="none"
            />
          )}

          <div className="flex size-10 items-center justify-center rounded-[2px] border border-line bg-pane">
            <Icon icon={TerminalGlyph} size="md" />
          </div>

          <Heading level={2}>Start a chat</Heading>

          {target ? (
            <>
              <Text type="code" size="sm" color="secondary">
                {target.provider.displayName} / {target.model}
              </Text>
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
              <div role="alert" className="w-full">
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
              </div>
            </Stack>
          ) : (
            <Stack gap={3} align="center" paddingBlockStart={1}>
              <Text type="supporting" size="sm" color="secondary">
                Connect a provider and select a model in Settings before sending prompts.
              </Text>
              <Button
                label="Set up a provider"
                variant="primary"
                size="sm"
                endContent={<Icon icon="chevronRight" size="sm" />}
                onClick={onOpenModelSettings}
              />
            </Stack>
          )}
        </Stack>
      ) : (
        <Stack gap={6} className="mx-auto w-full max-w-transcript px-6 py-8">
          {messages.map((message) =>
            message.role === "user" ? (
              <Stack
                key={message.id}
                as="article"
                aria-label="You"
                padding={3}
                className="max-w-full self-end rounded-[2px] border border-line bg-pane px-4 py-3"
              >
                <Text className="whitespace-pre-wrap wrap-anywhere text-[14px] leading-relaxed text-ink">
                  {message.content}
                </Text>
              </Stack>
            ) : (
              (message.content || message.isStreaming || message.error) && (
                <Stack key={message.id} as="article" aria-label="OpenAgent" gap={2} width="100%">
                  {message.metadata && (
                    <Text type="code" size="xsm" color="secondary">
                      {(roster.find((p) => p.providerId === message.metadata?.providerId)
                        ?.displayName ?? message.metadata.providerId) +
                        " / " +
                        message.metadata.modelId}
                    </Text>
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
                  {message.isStreaming && (
                    <Stack direction="horizontal" gap={2} align="center" aria-live="polite">
                      <Spinner size="sm" />
                      <Text type="supporting" size="sm" color="secondary">
                        {message.content ? "Streaming reply" : "Waiting for reply"}
                      </Text>
                    </Stack>
                  )}
                  {message.error && (
                    <div role="alert">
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
                    </div>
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
