import { Button } from "@astryxdesign/core/Button"
import { ChatComposer, ChatSendButton } from "@astryxdesign/core/Chat"
import { Icon } from "@astryxdesign/core/Icon"
import { IconButton } from "@astryxdesign/core/IconButton"
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl"
import { Stack } from "@astryxdesign/core/Stack"
import { Text } from "@astryxdesign/core/Text"
import { TextArea } from "@astryxdesign/core/TextArea"
import { useEffect, useRef, useState } from "react"
import {
  formatTokenUsage,
  type ChatSession,
  type EffectiveChatTarget,
  type ProviderRosterEntry,
} from "../chat-session.ts"
import { isMacPlatform } from "../design-tokens.ts"
import type { Catalogs, LoadCatalog } from "../model-catalogs.ts"
import type { SidecarIpcBridge } from "../transport/tauri-ipc.ts"
import type { ProviderLoadStatus } from "../types/sidecar.ts"
import { ChatView } from "./ChatView.tsx"
import { ComposerModelPicker } from "./ComposerModelPicker.tsx"
import { StopIcon } from "./Icons.tsx"

export interface ChatPanelProps {
  readonly session: ChatSession
  readonly target: EffectiveChatTarget | undefined
  readonly roster: ReadonlyArray<ProviderRosterEntry>
  readonly catalogs: Catalogs
  readonly loadCatalog: LoadCatalog
  readonly providerLoadStatus?: ProviderLoadStatus | undefined
  readonly providerLoadError?: string | undefined
  readonly onRetryProviders?: (() => void) | undefined
  readonly onSelectModel: (providerId: string, modelId: string) => void
  readonly isRailOpen: boolean
  readonly onToggleRail: () => void
  readonly onOpenModelSettings: () => void
  readonly ipc: SidecarIpcBridge
  readonly isPreview: boolean
  readonly isRuntimeReady: boolean
}

export function ChatPanel({
  session,
  target,
  roster,
  catalogs,
  loadCatalog,
  providerLoadStatus = "idle",
  providerLoadError,
  onRetryProviders,
  onSelectModel,
  isRailOpen,
  onToggleRail,
  onOpenModelSettings,
  ipc,
  isPreview,
  isRuntimeReady,
}: ChatPanelProps): React.JSX.Element {
  const [isModelPickerOpen, setIsModelPickerOpen] = useState(false)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const isStreaming = session.status === "streaming"
  const canSend = isRuntimeReady && Boolean(target)
  const tokenLabel = formatTokenUsage(session.usage)

  const latestRef = useRef({
    isModelPickerOpen,
    isRuntimeReady,
    session,
    target,
    onOpenModelSettings,
  })
  latestRef.current = {
    isModelPickerOpen,
    isRuntimeReady,
    session,
    target,
    onOpenModelSettings,
  }

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return
      const latest = latestRef.current
      const modifier = isMacPlatform() ? event.metaKey : event.ctrlKey
      if (
        modifier &&
        event.key === "/" &&
        latest.isRuntimeReady &&
        latest.session.status === "idle"
      ) {
        event.preventDefault()
        if (latest.target) setIsModelPickerOpen((open) => !open)
        else latest.onOpenModelSettings()
      } else if (
        event.key === "Escape" &&
        !latest.isModelPickerOpen &&
        latest.session.status === "streaming"
      ) {
        event.preventDefault()
        latest.session.stop("user")
        inputRef.current?.focus()
      }
    }
    window.addEventListener("keydown", onKeyDown)
    return () => window.removeEventListener("keydown", onKeyDown)
  }, [])

  useEffect(() => {
    if (isStreaming) {
      setIsModelPickerOpen(false)
    }
  }, [isStreaming])

  const submitPrompt = (value: string): void => {
    if (!canSend || !target || isStreaming) return
    setIsModelPickerOpen(false)
    void session.send(
      { providerId: target.provider.providerId, model: target.model },
      value,
    )
  }

  return (
    <Stack as="main" height="100%" className="min-h-0 min-w-0 flex-1 bg-canvas">
      <Stack
        as="header"
        direction="horizontal"
        align="center"
        justify="between"
        gap={2}
        className="h-topbar shrink-0 border-b border-line px-4"
      >
        <Stack direction="horizontal" align="center" gap={3} className="min-w-0">
          <IconButton
            size="sm"
            variant="ghost"
            label={isRailOpen ? "Hide sidebar" : "Show sidebar"}
            icon={<Icon icon="viewColumns" size="sm" />}
            onClick={onToggleRail}
          />
          <Text type="code" size="xsm" color={target ? "primary" : "secondary"}>
            {target ? `${target.provider.displayName} / ${target.model}` : "No active model"}
          </Text>
        </Stack>

        <Stack direction="horizontal" align="center" gap={2} className="shrink-0">
          {tokenLabel && (
            <Text type="code" size="xsm" color="secondary" hasTabularNumbers>
              {tokenLabel}
            </Text>
          )}
        </Stack>
      </Stack>

      <ChatView
        messages={session.messages}
        target={target}
        roster={roster}
        providerLoadStatus={providerLoadStatus}
        providerLoadError={providerLoadError}
        onRetryProviders={onRetryProviders}
        isPreview={isPreview}
        ipc={ipc}
        onOpenModelSettings={onOpenModelSettings}
      />

      <Stack className="w-full shrink-0 border-t border-line bg-canvas px-6 pb-6 pt-3">
        <div className="mx-auto w-full max-w-transcript rounded-[2px] border border-border-control bg-canvas">
          <ChatComposer
            value={session.draft}
            onChange={session.setDraft}
            onSubmit={submitPrompt}
            onStop={() => {
              session.stop("user")
              inputRef.current?.focus()
            }}
            density="compact"
            elevation="none"
            isDisabled={!canSend}
            isStopShown={isStreaming}
            footerActions={
              <Stack direction="horizontal" align="center" gap={2} wrap="wrap">
                <ComposerModelPicker
                  roster={roster}
                  catalogs={catalogs}
                  loadCatalog={loadCatalog}
                  target={target}
                  isOpen={isModelPickerOpen && !isStreaming}
                  onOpenChange={(open) => {
                    if (!isStreaming) setIsModelPickerOpen(open)
                  }}
                  isDisabled={!isRuntimeReady || isStreaming}
                  onSelect={(nextProvider, nextModel) => {
                    onSelectModel(nextProvider, nextModel)
                    setIsModelPickerOpen(false)
                    inputRef.current?.focus()
                  }}
                />
                <SegmentedControl
                  size="sm"
                  label="Execution mode"
                  value={session.mode}
                  onChange={(val) => {
                    if (val === "chat" || val === "agent") {
                      session.setMode(val)
                    }
                  }}
                  isDisabled={isStreaming}
                >
                  <SegmentedControlItem value="chat" label="Chat" />
                  <SegmentedControlItem value="agent" label="Agent" />
                </SegmentedControl>
              </Stack>
            }
            sendButton={
              isStreaming ? (
                <Button
                  size="sm"
                  variant="destructive"
                  label="Stop"
                  icon={<Icon icon={StopIcon} size="sm" />}
                  onClick={() => {
                    session.stop("user")
                    inputRef.current?.focus()
                  }}
                />
              ) : (
                <ChatSendButton size="sm" />
              )
            }
            input={
              <TextArea
                ref={inputRef}
                label="Prompt"
                isLabelHidden
                size="sm"
                width="100%"
                rows={2}
                value={session.draft}
                onChange={session.setDraft}
                placeholder={
                  isPreview
                    ? "Composer disabled in browser preview"
                    : target
                      ? "Ask OpenAgent…"
                      : "Configure a provider in Settings to begin"
                }
                isDisabled={!canSend}
                controlClassName="border-0! bg-transparent! shadow-none! [&_textarea]:max-h-44 [&_textarea]:resize-none [&_textarea]:[field-sizing:content] px-4 pt-3 pb-2 text-[14px] leading-relaxed text-ink placeholder:text-metadata"
                onKeyDown={(event) => {
                  if (
                    event.key === "Enter" &&
                    !event.shiftKey &&
                    !event.nativeEvent.isComposing &&
                    event.keyCode !== 229
                  ) {
                    event.preventDefault()
                    submitPrompt(session.draft)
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
