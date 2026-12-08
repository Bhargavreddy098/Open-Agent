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
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { ChatMessage } from "../types/sidecar.ts"

interface ChatViewProps {
  readonly messages: ReadonlyArray<ChatMessage>
  readonly model: string | undefined
  readonly hasProvider: boolean
  readonly ipc: SidecarIpcBridge
  readonly onOpenProviders: () => void
}

export function ChatView({
  messages,
  model,
  hasProvider,
  ipc,
  onOpenProviders,
}: ChatViewProps): React.JSX.Element {
  const viewport = useRef<HTMLElement>(null)
  const followStream = useRef(true)
  const [linkError, setLinkError] = useState<string>()
  const isMac =
    typeof navigator !== "undefined" && navigator.platform.toUpperCase().indexOf("MAC") >= 0

  useEffect(() => {
    const element = viewport.current
    if (messages.length === 0) {
      followStream.current = true
      setLinkError(undefined)
    }
    if (element && followStream.current) element.scrollTop = element.scrollHeight
  }, [messages])

  const openLink = async (href: string): Promise<void> => {
    try {
      if (!ipc.openExternalUrl) return
      await ipc.openExternalUrl(href)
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
          <div className="flex size-11 items-center justify-center rounded-lg border border-line bg-pane">
            <Icon icon={TerminalGlyph} size="md" />
          </div>
          <Heading level={2}>Start a chat</Heading>
          {hasProvider ? (
            <>
              {model && (
                <Text type="code" size="sm" color="secondary">
                  {model}
                </Text>
              )}
              <Stack direction="horizontal" justify="center" wrap="wrap" gap={3}>
                <Text type="supporting" size="sm" color="secondary">
                  <Kbd keys="Enter" /> Send
                </Text>
                <Text type="supporting" size="sm" color="secondary">
                  <Kbd keys="Shift+Enter" /> New line
                </Text>
                <Text type="supporting" size="sm" color="secondary">
                  <Kbd keys={isMac ? "⎋" : "Esc"} /> Stop
                </Text>
              </Stack>
            </>
          ) : (
            <Stack gap={3} align="center" paddingBlockStart={1}>
              <Text type="supporting" size="sm" color="secondary">
                Connect a provider and fetch models to begin.
              </Text>
              <Button
                label="Open Model Settings"
                variant="primary"
                size="sm"
                endContent={<Icon icon="chevronRight" size="sm" />}
                onClick={onOpenProviders}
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
                className="max-w-full self-end rounded-xl border border-line bg-tint px-4 py-3"
              >
                <Text className="whitespace-pre-wrap wrap-anywhere text-[14px] leading-relaxed text-ink">
                  {message.content}
                </Text>
              </Stack>
            ) : (
              (message.content || message.isStreaming || message.error) && (
                <Stack key={message.id} as="article" aria-label="OpenAgent" gap={2} width="100%">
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
                    <Stack direction="horizontal" gap={2} align="center">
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
                        title={
                          message.error.status === 429 || message.error.kind === "rate-limit"
                            ? "Rate limit reached"
                            : "Reply interrupted"
                        }
                        description={[
                          message.error.message,
                          message.error.code ?? message.error.kind,
                          message.error.status ? "HTTP " + message.error.status : "",
                          message.error.isRetryable ? "Retry available" : "Not retryable",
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
          {linkError && (
            <Banner status="warning" title="Could not open the link" description={linkError} />
          )}
        </Stack>
      )}
    </Stack>
  )
}

export function TerminalGlyph(): React.JSX.Element {
  return (
    <svg
      viewBox="0 0 20 20"
      width="16"
      height="16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="m4 6 4 4-4 4m7 0h5" />
    </svg>
  )
}
