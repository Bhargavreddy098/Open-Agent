import { Badge } from "@astryxdesign/core/Badge"
import { Banner } from "@astryxdesign/core/Banner"
import { Button } from "@astryxdesign/core/Button"
import { Card } from "@astryxdesign/core/Card"
import { Divider } from "@astryxdesign/core/Divider"
import { Heading } from "@astryxdesign/core/Heading"
import { Kbd } from "@astryxdesign/core/Kbd"
import { Spinner } from "@astryxdesign/core/Spinner"
import { Text } from "@astryxdesign/core/Text"
import { useEffect, useRef, useState } from "react"
import type { ChatStreamState } from "../types/sidecar.ts"

interface ChatViewProps {
  readonly state: ChatStreamState
  readonly isEmpty: boolean
  readonly activeModel?: string
  readonly onCopyCode: (code: string) => void
}

export function ChatView({
  state,
  isEmpty,
  activeModel,
  onCopyCode,
}: ChatViewProps): React.JSX.Element {
  const messagesEndRef = useRef<HTMLDivElement>(null)
  const [copiedCodeId, setCopiedCodeId] = useState<string | null>(null)

  useEffect(() => {
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" })
  }, [state.messages, state.status])

  const copyToClipboard = async (code: string, id: string): Promise<void> => {
    onCopyCode(code)
    try {
      await navigator.clipboard.writeText(code)
      setCopiedCodeId(id)
      setTimeout(() => setCopiedCodeId(null), 2000)
    } catch (err: unknown) {
      void err
    }
  }

  const renderMarkdown = (content: string): React.ReactNode => {
    const parts = content.split(/(`{3}[\s\S]*?`{3}|`[^`]+`)/g)

    return parts.map((part, index): React.ReactNode => {
      if (part.startsWith("```")) {
        const lines = part.split("\n")
        const language = (lines[0] ?? "").slice(3).trim()
        const code = lines.slice(1, -1).join("\n")
        const codeId = `code-${index}-${lines.length}`

        return (
          <div key={index} className="my-2">
            <Card padding={0} variant="muted">
              <div className="flex items-center justify-between px-3 py-1.5">
                <Text type="code" size="xsm" color="secondary">
                  {language || "text"}
                </Text>
                <Button
                  size="sm"
                  variant={copiedCodeId === codeId ? "primary" : "ghost"}
                  label={copiedCodeId === codeId ? "Copied" : "Copy"}
                  onClick={() => {
                    void copyToClipboard(code, codeId)
                  }}
                />
              </div>
              <Divider />
              <pre className="p-3 overflow-x-auto">
                <code className={`font-mono text-[12px] leading-relaxed ${language ? `language-${language}` : ""}`}>
                  {code}
                </code>
              </pre>
            </Card>
          </div>
        )
      }

      if (part.startsWith("`") && part.endsWith("`")) {
        return (
          <Text key={index} type="code" size="xsm">
            {part.slice(1, -1)}
          </Text>
        )
      }

      if (part.trim()) {
        return (
          <Text key={index} as="p" display="block" type="body">
            <span className="whitespace-pre-wrap">{part}</span>
          </Text>
        )
      }

      return null
    })
  }

  if (isEmpty) {
    return (
      <div className="flex flex-1 items-center justify-center px-6">
        <div className="text-center max-w-md space-y-3">
          {activeModel ? (
            <>
              <div className="flex justify-center">
                <Badge variant="neutral" label={activeModel} />
              </div>
              <Heading level={2}>Ready to help</Heading>
              <Text as="p" display="block" color="secondary" size="sm">
                Start a conversation with your selected model.
              </Text>
              <div className="flex items-center justify-center gap-3 pt-2 text-xs text-[var(--color-ink-subtle)]">
                <Kbd keys="Enter" />
                <Text type="supporting" size="xsm" color="secondary">Send</Text>
                <Kbd keys="Shift+Enter" />
                <Text type="supporting" size="xsm" color="secondary">Newline</Text>
                <Kbd keys="Esc" />
                <Text type="supporting" size="xsm" color="secondary">Stop</Text>
              </div>
            </>
          ) : (
            <>
              <Heading level={2}>Connect a provider to start</Heading>
              <div className="flex items-center justify-center gap-1.5">
                <Text color="secondary" size="sm">
                  No providers connected. Open
                </Text>
                <Kbd keys="⌘," />
                <Text color="secondary" size="sm">
                  to configure.
                </Text>
              </div>
            </>
          )}
        </div>
      </div>
    )
  }

  return (
    <div className="flex-1 overflow-y-auto px-6 pb-4">
      <div className="max-w-3xl mx-auto w-full space-y-5 pt-4">
        {state.messages.map((message) => (
          <div
            key={message.id}
            className={`flex ${message.role === "user" ? "justify-end" : "justify-start"}`}
          >
            <div className={`max-w-[85%] ${message.role === "user" ? "text-right" : "text-left"}`}>
              <div
                className={`mb-1 flex items-center gap-2 ${
                  message.role === "user" ? "justify-end" : "justify-start"
                }`}
              >
                <Text type="supporting" size="xsm" weight="medium" color="secondary">
                  {message.role === "assistant" ? "Assistant" : "You"}
                </Text>
                {message.role === "assistant" && message.isStreaming && (
                  <Spinner size="sm" aria-label="Streaming response" />
                )}
              </div>
              <Card
                padding={3}
                variant={message.role === "user" ? "muted" : "default"}
              >
                {message.role === "assistant" ? (
                  <div className="space-y-2 text-sm leading-relaxed">
                    {renderMarkdown(message.content)}
                  </div>
                ) : (
                  <Text as="div" display="block">
                    <span className="whitespace-pre-wrap">{message.content}</span>
                  </Text>
                )}
              </Card>
            </div>
          </div>
        ))}

        {state.status === "error" && state.error && (
          <div role="alert" className="flex justify-start">
            <div className="max-w-[85%] w-full">
              <Banner
                status="error"
                title="Error"
                description={state.error.message}
                endContent={
                  <div className="flex items-center gap-1.5">
                    {state.error.code && <Badge variant="error" label={state.error.code} />}
                    {state.error.isRetryable && <Badge variant="warning" label="Retryable" />}
                  </div>
                }
              />
            </div>
          </div>
        )}

        <div ref={messagesEndRef} />
      </div>
    </div>
  )
}