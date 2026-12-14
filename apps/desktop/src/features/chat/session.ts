import { useCallback, useEffect, useRef, useState } from "react"
import {
  SidecarHttpError,
  SidecarStreamReadError,
  type SidecarClient,
} from "../../transport/index.ts"
import type {
  AgentRunTerminalStatus,
  AgentToolCallEntry,
  AssistantMessageMetadata,
  ChatMessage,
  ExecutionMode,
  SidecarSseError,
  StreamEvent,
} from "../../contracts/sidecar.ts"
import {
  INITIAL_SESSION_STATE,
  type ChatSession,
  type ChatSessionState,
  type ChatStopReason,
  type ChatStreamStatus,
  type ChatTarget,
} from "./chatTypes.ts"
import {
  agentTerminalToolErrorLabel,
  finalizeInFlightToolCalls,
  isTerminalAgentStatus,
  markAgentRunErrored,
  parseAgentTerminalStatus,
  parseFinishReason,
  parseSidecarSseError,
  parseTokenUsage,
  turnTextSeparator,
} from "./chatHelpers.ts"

interface ToolCallPayload {
  id: string
  name: string
  turn: number | undefined
  input: unknown
  providerExecuted: boolean | undefined
}

interface ToolResultPayload {
  id: string
  name: string
  turn: number | undefined
  output: unknown
  hasIsError: boolean
  isError: boolean
}

const updateMessage = (
  messages: ReadonlyArray<ChatMessage>,
  messageId: string,
  updater: (message: ChatMessage) => ChatMessage,
): ReadonlyArray<ChatMessage> => {
  return messages.map((message) => (message.id === messageId ? updater(message) : message))
}

const applyToolCall = (message: ChatMessage, payload: ToolCallPayload): ChatMessage => {
  const currentTurn = message.agentRun && message.agentRun.turn > 0 ? message.agentRun.turn : 1
  const resolvedTurn = payload.turn ?? currentTurn

  const entry: AgentToolCallEntry = {
    id: payload.id,
    turn: resolvedTurn,
    name: payload.name,
    input: payload.input,
    ...(payload.providerExecuted !== undefined ? { providerExecuted: payload.providerExecuted } : {}),
    status: "running",
    startedAt: Date.now(),
  }

  const existing = message.toolCalls ?? []
  const alreadyExists = existing.some(
    (item) => item.id === payload.id && item.turn === resolvedTurn,
  )

  const nextToolCalls = alreadyExists
    ? existing.map((item) =>
        item.id === payload.id && item.turn === resolvedTurn ? entry : item,
      )
    : [...existing, entry]

  return {
    ...message,
    toolCalls: nextToolCalls,
    agentRun: {
      ...(message.agentRun ?? { turn: resolvedTurn }),
      status: "running_tools",
      turn: payload.turn ?? message.agentRun?.turn ?? resolvedTurn,
    },
  }
}

const applyToolResult = (message: ChatMessage, payload: ToolResultPayload): ChatMessage => {
  const finishedAt = Date.now()
  const existing = message.toolCalls ?? []
  const currentTurn = message.agentRun && message.agentRun.turn > 0 ? message.agentRun.turn : 1
  const resolvedTurn = payload.turn ?? currentTurn

  let matchIndex = existing.findIndex(
    (item) =>
      item.id === payload.id &&
      (payload.turn !== undefined ? item.turn === payload.turn : item.status === "running"),
  )

  if (matchIndex < 0 && payload.turn === undefined) {
    for (let i = existing.length - 1; i >= 0; i -= 1) {
      if (existing[i]?.id === payload.id) {
        matchIndex = i
        break
      }
    }
  }

  const nextToolCalls: ReadonlyArray<AgentToolCallEntry> =
    matchIndex >= 0
      ? existing.map((item, index) =>
          index === matchIndex
            ? {
                ...item,
                output: payload.output,
                ...(payload.hasIsError ? { isError: payload.isError } : {}),
                status: payload.isError ? "error" : "complete",
                finishedAt,
              }
            : item,
        )
      : [
          ...existing,
          {
            id: payload.id,
            turn: resolvedTurn,
            name: payload.name,
            input: undefined,
            output: payload.output,
            ...(payload.hasIsError ? { isError: payload.isError } : {}),
            status: payload.isError ? "error" : "complete",
            startedAt: finishedAt,
            finishedAt,
          },
        ]

  const hasRunningTool = nextToolCalls.some((item) => item.status === "running")

  return {
    ...message,
    toolCalls: nextToolCalls,
    ...(message.agentRun
      ? {
          agentRun: {
            ...message.agentRun,
            status: hasRunningTool ? "running_tools" : "running_model",
          },
        }
      : {}),
  }
}

const applyErrorToMessage = (message: ChatMessage, error: SidecarSseError): ChatMessage => {
  const nextToolCalls = finalizeInFlightToolCalls(message.toolCalls, error.message)
  return {
    ...message,
    error,
    isStreaming: false,
    ...(nextToolCalls ? { toolCalls: nextToolCalls } : {}),
    ...(message.agentRun ? { agentRun: markAgentRunErrored(message.agentRun) } : {}),
  }
}

const buildTransportError = (error: unknown): SidecarSseError => {
  if (error instanceof SidecarHttpError) {
    return {
      kind: "sidecar",
      message: error.message,
      code: error.code,
      status: error.status,
      isRetryable: error.status === 429 || error.status >= 500,
    }
  }

  if (error instanceof SidecarStreamReadError) {
    return {
      kind: "transport",
      code: "STREAM_INTERRUPTED",
      message: "Response stream ended unexpectedly before completion",
      isRetryable: true,
    }
  }

  return {
    kind: "transport",
    message: error instanceof Error ? error.message : "Could not reach the local runtime",
    isRetryable: true,
  }
}

export const useChatSession = (deps: {
  client: () => SidecarClient | undefined
  onStreamError?: (error: SidecarSseError) => void
}): ChatSession => {
  const [state, setState] = useState(INITIAL_SESSION_STATE)

  const clientRef = useRef(deps.client)
  const onStreamErrorRef = useRef(deps.onStreamError)
  clientRef.current = deps.client
  onStreamErrorRef.current = deps.onStreamError

  const modeRef = useRef<ExecutionMode>(state.mode)
  const messagesRef = useRef<ReadonlyArray<ChatMessage>>(state.messages)
  const statusRef = useRef<ChatStreamStatus>(state.status)
  const activeRequestIdRef = useRef<string | undefined>(state.activeRequestId)
  const activeRunIdRef = useRef<string | undefined>(undefined)
  const controllerRef = useRef<AbortController | undefined>(state.controller)

  modeRef.current = state.mode
  messagesRef.current = state.messages

  const cancelActiveAgentRun = useCallback((runId: string | undefined) => {
    if (!runId) return
    const activeClient = clientRef.current()
    if (!activeClient || typeof activeClient.cancelAgentRun !== "function") return

    void activeClient.cancelAgentRun(runId).catch((err: unknown) => {
      console.debug("Cancel agent run failed:", err)
    })
  }, [])

  const clearRefs = () => {
    controllerRef.current = undefined
    activeRequestIdRef.current = undefined
    activeRunIdRef.current = undefined
    statusRef.current = "idle"
  }

  const setMode = useCallback((nextMode: ExecutionMode) => {
    if (statusRef.current !== "idle") return
    modeRef.current = nextMode
    setState((prev) => (prev.mode === nextMode ? prev : { ...prev, mode: nextMode }))
  }, [])

  const setDraft = useCallback((value: string) => {
    setState((prev) => ({ ...prev, draft: value }))
  }, [])

  const stop = useCallback(
    (reason: ChatStopReason = "user") => {
      const controller = controllerRef.current
      const assistantId = activeRequestIdRef.current
      const runId = activeRunIdRef.current
      if (!controller && statusRef.current === "idle") return

      clearRefs()

      setState((prev) => ({
        ...prev,
        status: "idle",
        activeRequestId: undefined,
        activeAssistantMessageId: undefined,
        controller: undefined,
        messages: assistantId
          ? updateMessage(prev.messages, assistantId, (message) => {
              const nextAgentRun =
                message.agentRun && !isTerminalAgentStatus(message.agentRun.status)
                  ? { ...message.agentRun, status: "cancelled" as const }
                  : message.agentRun

              const nextToolCalls = finalizeInFlightToolCalls(
                message.toolCalls,
                reason === "restart" ? "Interrupted by runtime restart" : "Cancelled",
              )

              return {
                ...message,
                isStreaming: false,
                ...(nextToolCalls ? { toolCalls: nextToolCalls } : {}),
                ...(nextAgentRun ? { agentRun: nextAgentRun } : {}),
                ...(reason === "restart"
                  ? {
                      error: {
                        kind: "restart",
                        message: "Response stopped while the local runtime restarted",
                        isRetryable: true,
                      },
                    }
                  : {}),
              }
            })
          : prev.messages,
      }))

      controller?.abort()
      cancelActiveAgentRun(runId)
    },
    [cancelActiveAgentRun],
  )

  const reset = useCallback(() => {
    const controller = controllerRef.current
    const runId = activeRunIdRef.current
    clearRefs()
    messagesRef.current = []

    controller?.abort()
    cancelActiveAgentRun(runId)

    setState((prev) => ({
      ...INITIAL_SESSION_STATE,
      mode: prev.mode,
    }))
  }, [cancelActiveAgentRun])

  useEffect(() => {
    return () => {
      const controller = controllerRef.current
      const runId = activeRunIdRef.current
      clearRefs()
      controller?.abort()
      cancelActiveAgentRun(runId)
    }
  }, [cancelActiveAgentRun])

  const send = useCallback(async (target: ChatTarget | undefined, prompt: string) => {
    const trimmed = prompt.trim()
    const activeClient = clientRef.current()
    if (
      !target ||
      !target.providerId ||
      !target.model ||
      !trimmed ||
      statusRef.current !== "idle" ||
      !activeClient
    ) {
      return
    }

    const requestMode = modeRef.current
    const history = messagesRef.current
      .filter((message) => message.content.trim() !== "" && message.isStreaming !== true)
      .map((message) => ({ role: message.role, content: message.content }))

    const requestId = crypto.randomUUID()
    const metadata: AssistantMessageMetadata = {
      providerId: target.providerId,
      modelId: target.model,
      requestId,
      startedAt: Date.now(),
    }

    const userMessage: ChatMessage = {
      id: crypto.randomUUID(),
      role: "user",
      content: trimmed,
    }

    const assistantMessage: ChatMessage = {
      id: requestId,
      role: "assistant",
      content: "",
      isStreaming: true,
      metadata,
      ...(requestMode === "agent" ? { agentRun: { status: "starting", turn: 0 } } : {}),
    }

    const controller = new AbortController()
    controllerRef.current = controller
    activeRequestIdRef.current = requestId
    activeRunIdRef.current = undefined
    statusRef.current = "streaming"

    const nextMessages = [...messagesRef.current, userMessage, assistantMessage]
    messagesRef.current = nextMessages

    setState((prev) => ({
      ...prev,
      messages: nextMessages,
      draft: "",
      usage: undefined,
      status: "streaming",
      activeRequestId: requestId,
      activeAssistantMessageId: requestId,
      controller,
    }))

    let receivedFinish = false
    let receivedStreamError = false
    let turnTextStarted = false
    let hasAnyText = false

    const isCurrentRequest = () =>
      controllerRef.current === controller &&
      activeRequestIdRef.current === requestId &&
      !controller.signal.aborted

    const requestPayload = {
      connectionId: target.providerId,
      model: target.model,
      ...(history.length > 0
        ? { messages: [...history, { role: "user" as const, content: trimmed }] }
        : { prompt: trimmed }),
    }

    const failRequest = (failure: SidecarSseError) => {
      clearRefs()
      setState((prev) => ({
        ...prev,
        status: "idle",
        activeRequestId: undefined,
        activeAssistantMessageId: undefined,
        controller: undefined,
        messages: updateMessage(prev.messages, requestId, (message) =>
          applyErrorToMessage(message, failure),
        ),
      }))
      onStreamErrorRef.current?.(failure)
    }

    const handleStreamEvent = (event: StreamEvent) => {
      if (!isCurrentRequest()) return

      if (event.type === "text-delta" && typeof event.text === "string") {
        const delta = event.text
        const insertBreak = requestMode === "agent" && !turnTextStarted && hasAnyText && delta.length > 0

        if (delta.length > 0) {
          turnTextStarted = true
          hasAnyText = true
        }

        setState((prev) => ({
          ...prev,
          messages: updateMessage(prev.messages, requestId, (message) => {
            const prefix = insertBreak ? turnTextSeparator(message.content) : ""
            return { ...message, content: message.content + prefix + delta }
          }),
        }))
        return
      }

      if (event.type === "error" && event.error && typeof event.error === "object") {
        receivedStreamError = true
        failRequest(event.error as SidecarSseError)
        return
      }

      if (requestMode !== "agent") {
        if (event.type === "finish") {
          receivedFinish = true
          const parsedUsage = parseTokenUsage(event.usage)
          clearRefs()
          setState((prev) => ({
            ...prev,
            usage: parsedUsage,
            status: "idle",
            activeRequestId: undefined,
            activeAssistantMessageId: undefined,
            controller: undefined,
            messages: updateMessage(prev.messages, requestId, (message) => ({
              ...message,
              isStreaming: false,
            })),
          }))
        }
        return
      }

      switch (event.type) {
        case "run-start": {
          if (typeof event.runId !== "string") return
          const runId = event.runId
          activeRunIdRef.current = runId
          const maxTurns = typeof event.maxTurns === "number" ? event.maxTurns : undefined
          const maxDurationMs = typeof event.maxDurationMs === "number" ? event.maxDurationMs : undefined
          const startedAt = typeof event.startedAt === "number" ? event.startedAt : undefined

          setState((prev) => ({
            ...prev,
            messages: updateMessage(prev.messages, requestId, (message) => ({
              ...message,
              agentRun: {
                ...(message.agentRun ?? { turn: 0 }),
                runId,
                status: "running_model",
                ...(maxTurns !== undefined ? { maxTurns } : {}),
                ...(maxDurationMs !== undefined ? { maxDurationMs } : {}),
                ...(startedAt !== undefined ? { startedAt } : {}),
              },
            })),
          }))
          return
        }

        case "turn-start": {
          if (typeof event.turn !== "number") return
          const turn = event.turn
          const runId = typeof event.runId === "string" ? event.runId : undefined
          turnTextStarted = false

          setState((prev) => ({
            ...prev,
            messages: updateMessage(prev.messages, requestId, (message) => ({
              ...message,
              agentRun: {
                ...(message.agentRun ?? { status: "running_model", turn }),
                ...(runId !== undefined ? { runId } : {}),
                status: "running_model",
                turn,
              },
            })),
          }))
          return
        }

        case "tool-call": {
          if (typeof event.id !== "string" || typeof event.name !== "string") return
          const payload: ToolCallPayload = {
            id: event.id,
            name: event.name,
            turn: typeof event.turn === "number" ? event.turn : undefined,
            input: "input" in event ? event.input : undefined,
            providerExecuted:
              typeof event.providerExecuted === "boolean" ? event.providerExecuted : undefined,
          }
          setState((prev) => ({
            ...prev,
            messages: updateMessage(prev.messages, requestId, (message) =>
              applyToolCall(message, payload),
            ),
          }))
          return
        }

        case "tool-result": {
          if (typeof event.id !== "string") return
          const rawIsError = "isError" in event ? event.isError : undefined
          const payload: ToolResultPayload = {
            id: event.id,
            name: typeof event.name === "string" ? event.name : "tool",
            turn: typeof event.turn === "number" ? event.turn : undefined,
            output: "output" in event ? event.output : undefined,
            hasIsError: rawIsError !== undefined,
            isError: rawIsError === true,
          }
          setState((prev) => ({
            ...prev,
            messages: updateMessage(prev.messages, requestId, (message) =>
              applyToolResult(message, payload),
            ),
          }))
          return
        }

        case "turn-finish": {
          const turn = typeof event.turn === "number" ? event.turn : undefined
          setState((prev) => ({
            ...prev,
            messages: updateMessage(prev.messages, requestId, (message) =>
              message.agentRun
                ? {
                    ...message,
                    agentRun: {
                      ...message.agentRun,
                      ...(turn !== undefined ? { turn } : {}),
                    },
                  }
                : message,
            ),
          }))
          return
        }

        case "run-finish": {
          receivedFinish = true
          const terminalStatus: AgentRunTerminalStatus = parseAgentTerminalStatus(event.status)
          const parsedUsage = parseTokenUsage(event.usage)
          const finish = parseFinishReason(event.finish)
          const turns = typeof event.turns === "number" ? event.turns : undefined
          const durationMs = typeof event.durationMs === "number" ? event.durationMs : undefined
          const runId = typeof event.runId === "string" ? event.runId : undefined

          const runError =
            terminalStatus === "error"
              ? (parseSidecarSseError(event.error) ?? {
                  kind: "agent",
                  message: finish?.detail ?? "Agent run failed",
                  isRetryable: false,
                })
              : undefined

          clearRefs()

          setState((prev) => ({
            ...prev,
            usage: parsedUsage,
            status: "idle",
            activeRequestId: undefined,
            activeAssistantMessageId: undefined,
            controller: undefined,
            messages: updateMessage(prev.messages, requestId, (message) => {
              const nextToolCalls = finalizeInFlightToolCalls(
                message.toolCalls,
                runError?.message ?? agentTerminalToolErrorLabel(terminalStatus),
              )
              return {
                ...message,
                isStreaming: false,
                ...(nextToolCalls ? { toolCalls: nextToolCalls } : {}),
                ...(runError ? { error: runError } : {}),
                agentRun: {
                  ...(message.agentRun ?? { turn: turns ?? 0 }),
                  ...(runId !== undefined ? { runId } : {}),
                  status: terminalStatus,
                  turn: turns ?? message.agentRun?.turn ?? 0,
                  ...(durationMs !== undefined ? { durationMs } : {}),
                  ...(finish !== undefined ? { finish } : {}),
                },
              }
            }),
          }))

          if (runError) {
            onStreamErrorRef.current?.(runError)
          }
          return
        }
      }
    }

    try {
      if (requestMode === "agent") {
        await activeClient.runAgent(requestPayload, {
          signal: controller.signal,
          onEvent: handleStreamEvent,
        })
      } else {
        await activeClient.streamChat(requestPayload, {
          signal: controller.signal,
          onEvent: handleStreamEvent,
        })
      }

      if (isCurrentRequest() && !receivedFinish && !receivedStreamError) {
        failRequest({
          kind: "transport",
          code: "STREAM_INTERRUPTED",
          message: "Response stream ended unexpectedly before completion",
          isRetryable: true,
        })
      }
    } catch (error) {
      const stillCurrent =
        controllerRef.current === controller && activeRequestIdRef.current === requestId
      if (stillCurrent && !controller.signal.aborted && !receivedFinish && !receivedStreamError) {
        failRequest(buildTransportError(error))
      }
    } finally {
      if (controllerRef.current === controller && activeRequestIdRef.current === requestId) {
        clearRefs()
        setState((prev) => ({
          ...prev,
          status: "idle",
          activeRequestId: undefined,
          activeAssistantMessageId: undefined,
          controller: undefined,
          messages: updateMessage(prev.messages, requestId, (message) => ({
            ...message,
            isStreaming: false,
          })),
        }))
      }
    }
  }, [])

  return {
    ...state,
    setMode,
    setDraft,
    send,
    stop,
    reset,
  }
}
