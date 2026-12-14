import { Button } from "@astryxdesign/core/Button"
import { ChatComposer, ChatSendButton } from "@astryxdesign/core/Chat"
import { Icon } from "@astryxdesign/core/Icon"
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextArea } from "@astryxdesign/core/TextArea"
import { useEffect, useRef, useState } from "react"
import type { ChatSession, EffectiveChatTarget } from "../chatTypes.ts"
import { deriveWorkbenchStatus, formatTokenUsage } from "../chatHelpers.ts"
import type { Catalogs, LoadCatalog, ProviderRosterEntry } from "../../providers/index.ts"
import { isMacPlatform } from "../../../platform/index.ts"
import type { SidecarIpcBridge } from "../../../transport/index.ts"
import type { ProviderLoadStatus, SidecarStatus } from "../../../contracts/index.ts"
import { ChatView } from "./ChatView.tsx"
import { ComposerModelPicker } from "./ComposerModelPicker.tsx"

export interface ChatPanelProps {
  session: ChatSession
  target: EffectiveChatTarget | undefined
  roster: ReadonlyArray<ProviderRosterEntry>
  catalogs: Catalogs
  loadCatalog: LoadCatalog
  providerLoadStatus?: ProviderLoadStatus | undefined
  providerLoadError?: string | undefined
  onRetryProviders?: (() => void) | undefined
  onSelectModel: (providerId: string, modelId: string) => void
  onOpenModelSettings: () => void
  onOpenSidecarSettings?: (() => void) | undefined
  ipc: SidecarIpcBridge
  isPreview: boolean
  isRuntimeReady: boolean
  sidecarStatus: SidecarStatus
  isRestarting: boolean
}

export const ChatPanel = ({
  session,
  target,
  roster,
  catalogs,
  loadCatalog,
  providerLoadStatus = "idle",
  providerLoadError,
  onRetryProviders,
  onSelectModel,
  onOpenModelSettings,
  onOpenSidecarSettings,
  ipc,
  isPreview,
  isRuntimeReady,
  sidecarStatus,
  isRestarting,
}: ChatPanelProps) => {
  const [isModelPickerOpen, setIsModelPickerOpen] = useState(false)
  const inputRef = useRef<HTMLTextAreaElement>(null)

  const isStreaming = session.status === "streaming"
  const canSend = isRuntimeReady && Boolean(target)
  const tokenLabel = formatTokenUsage(session.usage)
  const status = deriveWorkbenchStatus({
    sidecarStatus,
    isRestarting,
    isPreview,
    sessionStatus: session.status,
  })

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return

      const modifierPressed = isMacPlatform() ? event.metaKey : event.ctrlKey
      if (modifierPressed && event.key === "/" && isRuntimeReady && session.status === "idle") {
        event.preventDefault()
        const hasConnectedProvider = roster.some((provider) => provider.status === "connected")
        if (hasConnectedProvider) {
          setIsModelPickerOpen((prev) => !prev)
        } else {
          onOpenModelSettings()
        }
        return
      }

      if (event.key === "Escape" && !isModelPickerOpen && session.status === "streaming") {
        event.preventDefault()
        session.stop("user")
        inputRef.current?.focus()
      }
    }

    window.addEventListener("keydown", handleKeyDown)
    return () => window.removeEventListener("keydown", handleKeyDown)
  }, [isRuntimeReady, session, roster, isModelPickerOpen, onOpenModelSettings])

  const handleSubmitPrompt = (promptText: string) => {
    if (!canSend || !target || isStreaming) return
    setIsModelPickerOpen(false)
    void session.send(
      { providerId: target.provider.providerId, model: target.model },
      promptText,
    )
  }

  const handleStopStreaming = () => {
    session.stop("user")
    inputRef.current?.focus()
  }

  const handleModelPickerOpenChange = (open: boolean) => {
    if (!isStreaming) {
      setIsModelPickerOpen(open)
    }
  }

  const handleSelectModel = (providerId: string, modelId: string) => {
    onSelectModel(providerId, modelId)
    setIsModelPickerOpen(false)
    inputRef.current?.focus()
  }

  const handleModeChange = (value: string) => {
    if (value === "chat" || value === "agent") {
      session.setMode(value)
    }
  }

  const handlePromptKeyDown = (event: React.KeyboardEvent<HTMLTextAreaElement>) => {
    const isPlainEnter =
      event.key === "Enter" &&
      !event.shiftKey &&
      !event.nativeEvent.isComposing &&
      event.keyCode !== 229

    if (isPlainEnter) {
      event.preventDefault()
      handleSubmitPrompt(session.draft)
    }
  }

  let composerPlaceholder = "Configure a provider in Settings to begin"
  if (isPreview) {
    composerPlaceholder = "Composer disabled in browser preview"
  } else if (target) {
    composerPlaceholder = "Ask OpenAgent…"
  }

  const composerHint =
    session.mode === "agent"
      ? "Agent mode can use tools. Review its output before relying on it."
      : "AI responses may be inaccurate. Verify important information."

  return (
    <Stack as="section" aria-label="Chat" height="100%" className="min-h-0 min-w-0 flex-1 bg-panel">
      <Stack
        as="header"
        direction="horizontal"
        align="center"
        gap={3}
        className="oa-chat-header h-topbar shrink-0 border-b border-header-rule px-6"
      >
        <Text type="label" weight="medium" className="truncate">
          Chat
        </Text>

        {sidecarStatus.state === "error" && !isPreview && onOpenSidecarSettings ? (
          <Button
            size="sm"
            variant="ghost"
            label={status.label}
            tooltip="Open Sidecar diagnostics"
            onClick={onOpenSidecarSettings}
            className="oa-runtime-pill oa-runtime-pill-action h-auto min-h-0 px-2 py-0.5"
          >
            <Stack direction="horizontal" align="center" gap={1.5}>
              <StatusDot
                variant={status.variant}
                label={status.label}
                isPulsing={status.isPulsing}
              />
              <Text type="supporting" size="xsm" color="secondary">
                {status.label}
              </Text>
            </Stack>
          </Button>
        ) : (
          <Stack
            direction="horizontal"
            align="center"
            gap={1.5}
            className="oa-runtime-pill shrink-0 rounded-control bg-status px-2 py-0.5"
          >
            <StatusDot
              variant={status.variant}
              label={status.label}
              isPulsing={status.isPulsing}
            />
            <Text type="supporting" size="xsm" color="secondary">
              {status.label}
            </Text>
          </Stack>
        )}

        {tokenLabel && (
          <Text
            type="code"
            size="xsm"
            color="secondary"
            hasTabularNumbers
            className="ml-auto shrink-0"
          >
            {tokenLabel}
          </Text>
        )}
      </Stack>

      <ChatView
        messages={session.messages}
        target={target}
        roster={roster}
        providerLoadStatus={providerLoadStatus}
        providerLoadError={providerLoadError}
        onRetryProviders={onRetryProviders}
        isPreview={isPreview}
        sidecarStatus={sidecarStatus}
        ipc={ipc}
        onOpenModelSettings={onOpenModelSettings}
        onOpenSidecarSettings={onOpenSidecarSettings}
      />

      <Stack className="oa-composer-area shrink-0 px-6 pb-3.5">
        <Stack gap={2} className="mx-auto w-full max-w-transcript">
          <div className={canSend ? "oa-composer-shell" : "oa-composer-shell oa-composer-shell--disabled"}>
            <ChatComposer
              value={session.draft}
              onChange={session.setDraft}
              onSubmit={handleSubmitPrompt}
              onStop={handleStopStreaming}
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
                    onOpenChange={handleModelPickerOpenChange}
                    isDisabled={!isRuntimeReady || isStreaming}
                    onSelect={handleSelectModel}
                  />
                  <SegmentedControl
                    size="sm"
                    label="Execution mode"
                    value={session.mode}
                    onChange={handleModeChange}
                    isDisabled={isStreaming}
                  >
                    <SegmentedControlItem value="chat" label="Chat" />
                    <SegmentedControlItem value="agent" label="Agent" />
                  </SegmentedControl>
                </Stack>
              }
              sendButton={<ChatSendButton size="sm" />}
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
                  placeholder={composerPlaceholder}
                  isDisabled={!canSend}
                  controlClassName="border-0! bg-transparent! shadow-none! [&_textarea]:max-h-25 [&_textarea]:resize-none [&_textarea]:[field-sizing:content] px-4 pt-3 pb-2 text-sm leading-normal text-ink placeholder:text-metadata"
                  onKeyDown={handlePromptKeyDown}
                />
              }
            />
          </div>

          <Text size="xsm" color="secondary" className="oa-composer-hint text-center">
            {composerHint}
          </Text>
        </Stack>
      </Stack>
    </Stack>
  )
}
