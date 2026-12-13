import { Button } from "@astryxdesign/core/Button"
import { ChatComposer, ChatSendButton } from "@astryxdesign/core/Chat"
import { Icon } from "@astryxdesign/core/Icon"
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl"
import { Stack } from "@astryxdesign/core/Stack"
import { StatusDot } from "@astryxdesign/core/StatusDot"
import { Text } from "@astryxdesign/core/Text"
import { TextArea } from "@astryxdesign/core/TextArea"
import { useEffect, useRef, useState } from "react"
import { formatTokenUsage } from "../transcript.ts"
import type { ChatSession, EffectiveChatTarget } from "../contracts.ts"
import { deriveWorkbenchStatus } from "../status.ts"
import type { Catalogs, LoadCatalog, ProviderRosterEntry } from "../../providers/index.ts"
import { isMacPlatform } from "../../../platform/index.ts"
import type { SidecarIpcBridge } from "../../../transport/index.ts"
import type { ProviderLoadStatus, SidecarStatus } from "../../../contracts/index.ts"
import { ChatView } from "./ChatView.tsx"
import { ComposerModelPicker } from "./ComposerModelPicker.tsx"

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
  readonly onOpenModelSettings: () => void
  readonly onOpenSidecarSettings?: (() => void) | undefined
  readonly ipc: SidecarIpcBridge
  readonly isPreview: boolean
  readonly isRuntimeReady: boolean
  readonly sidecarStatus: SidecarStatus
  readonly isRestarting: boolean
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
  onOpenModelSettings,
  onOpenSidecarSettings,
  ipc,
  isPreview,
  isRuntimeReady,
  sidecarStatus,
  isRestarting,
}: ChatPanelProps): React.JSX.Element {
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

  const latestRef = useRef({
    roster,
    isModelPickerOpen,
    isRuntimeReady,
    session,
    target,
    onOpenModelSettings,
  })
  latestRef.current = {
    roster,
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
        if (latest.roster.some(p => p.status === "connected")) setIsModelPickerOpen((open) => !open)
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
              <StatusDot variant={status.variant} label={status.label} isPulsing={status.isPulsing} />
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
            <StatusDot variant={status.variant} label={status.label} isPulsing={status.isPulsing} />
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
                placeholder={
                  isPreview
                    ? "Composer disabled in browser preview"
                    : target
                      ? "Ask OpenAgent…"
                      : "Configure a provider in Settings to begin"
                }
                isDisabled={!canSend}
                controlClassName="border-0! bg-transparent! shadow-none! [&_textarea]:max-h-25 [&_textarea]:resize-none [&_textarea]:[field-sizing:content] px-4 pt-3 pb-2 text-sm leading-normal text-ink placeholder:text-metadata"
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
          <Text size="xsm" color="secondary" className="oa-composer-hint text-center">
            {session.mode === "agent" ? "Agent mode can use tools. Review its output before relying on it." : "AI responses may be inaccurate. Verify important information."}
          </Text>
        </Stack>
      </Stack>
    </Stack>
  )
}
