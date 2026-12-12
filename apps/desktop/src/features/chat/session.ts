import { useCallback, useEffect, useRef, useState } from "react"
import {
  SidecarHttpError,
  SidecarStreamReadError,
  type SidecarClient,
} from "../../transport/index.ts"
import type {
  AgentToolCallEntry,
  AssistantMessageMetadata,
  ChatMessage,
  ExecutionMode,
  SidecarSseError,
} from "../../contracts/sidecar.ts"
import {
  INITIAL_SESSION_STATE,
  type ChatSession,
  type ChatSessionState,
  type ChatStopReason,
  type ChatStreamStatus,
  type ChatTarget,
} from "./contracts.ts"
import {
  isTerminalAgentStatus,
  parseAgentTerminalStatus,
  parseFinishReason,
  parseSidecarSseError,
  parseTokenUsage,
} from "./parsers.ts"
import {
  agentTerminalToolErrorLabel,
  finalizeInFlightToolCalls,
  markAgentRunErrored,
  turnTextSeparator,
} from "./transcript.ts"

export function useChatSession(deps: {
  readonly client: () => SidecarClient | undefined
  readonly onStreamError?: (error: SidecarSseError) => void
}): ChatSession {
  const [state, setState] = useState<ChatSessionState>(INITIAL_SESSION_STATE)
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

  const cancelActiveAgentRun = useCallback((runId: string | undefined): void => {
    if (!runId) return
    const activeClient = clientRef.current()
    if (!activeClient || typeof activeClient.cancelAgentRun !== "function") return
    void activeClient.cancelAgentRun(runId).catch((err: unknown) => {
      void err
    })
  }, [])

  const setMode = useCallback((nextMode: ExecutionMode): void => {
    if (statusRef.current !== "idle") return
    modeRef.current = nextMode
    setState((prev) => (prev.mode === nextMode ? prev : { ...prev, mode: nextMode }))
  }, [])

  const setDraft = useCallback((value: string): void => {
    setState((prev) => ({ ...prev, draft: value }))
  }, [])

  const stop = useCallback(
    (reason: ChatStopReason = "user"): void => {
      const controller = controllerRef.current
      const assistantId = activeRequestIdRef.current
      const runId = activeRunIdRef.current
      if (!controller && statusRef.current === "idle") return

      controllerRef.current = undefined
      activeRequestIdRef.current = undefined
      activeRunIdRef.current = undefined
      statusRef.current = "idle"

      setState((prev) => ({
        ...prev,
        status: "idle",
        activeRequestId: undefined,
        activeAssistantMessageId: undefined,
        controller: undefined,
        messages: prev.messages.map((message) => {
          if (message.id !== assistantId) return message
          const nextAgentRun =
            message.agentRun && !isTerminalAgentStatus(message.agentRun.status)
              ? { ...message.agentRun, status: "cancelled" as const }
              : message.agentRun
          const nextToolCalls = finalizeInFlightToolCalls(
            message.toolCalls,
            reason === "restart" ? "Interrupted by runtime restart" : "Cancelled",
          )
          if (reason === "restart") {
            return {
              ...message,
              isStreaming: false,
              ...(nextToolCalls ? { toolCalls: nextToolCalls } : {}),
              ...(nextAgentRun ? { agentRun: nextAgentRun } : {}),
              error: {
                kind: "restart",
                message: "Response stopped while the local runtime restarted",
                isRetryable: true,
              },
            }
          }
          return {
            ...message,
            isStreaming: false,
            ...(nextToolCalls ? { toolCalls: nextToolCalls } : {}),
            ...(nextAgentRun ? { agentRun: nextAgentRun } : {}),
          }
        }),
      }))

      controller?.abort()
      cancelActiveAgentRun(runId)
    },
    [cancelActiveAgentRun],
  )

  const reset = useCallback((): void => {
    const controller = controllerRef.current
    const runId = activeRunIdRef.current
    controllerRef.current = undefined
    activeRequestIdRef.current = undefined
    activeRunIdRef.current = undefined
    statusRef.current = "idle"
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
      controllerRef.current = undefined
      activeRequestIdRef.current = undefined
      activeRunIdRef.current = undefined
      statusRef.current = "idle"
      controller?.abort()
      cancelActiveAgentRun(runId)
    }
  }, [cancelActiveAgentRun])

  const send = useCallback(async (target: ChatTarget | undefined, prompt: string): Promise<void> => {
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

    const isCurrentRequest = (): boolean =>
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

    const handleEvent = (event: Parameters<Parameters<SidecarClient["streamChat"]>[1]["onEvent"]>[0]): void => {
      if (!isCurrentRequest()) return

      if (event.type === "text-delta" && typeof event.text === "string") {
        const delta = event.text
        const shouldInsertSeparator = requestMode === "agent" && !turnTextStarted && hasAnyText && delta.length > 0
        if (delta.length > 0) {
          turnTextStarted = true
          hasAnyText = true
        }
        setState((prev) => ({
          ...prev,
          messages: prev.messages.map((message) => {
            if (message.id !== requestId) return message
            const prefix = shouldInsertSeparator ? turnTextSeparator(message.content) : ""
            return { ...message, content: message.content + prefix + delta }
          }),
        }))
        return
      }

      if (requestMode === "agent") {
        if (event.type === "run-start" && typeof event.runId === "string") {
          const runId = event.runId
          activeRunIdRef.current = runId
          const maxTurns = typeof event.maxTurns === "number" ? event.maxTurns : undefined
          const maxDurationMs = typeof event.maxDurationMs === "number" ? event.maxDurationMs : undefined
          const startedAt = typeof event.startedAt === "number" ? event.startedAt : undefined
          setState((prev) => ({
            ...prev,
            messages: prev.messages.map((message) =>
              message.id === requestId
                ? {
                    ...message,
                    agentRun: {
                      ...(message.agentRun ?? { turn: 0 }),
                      runId,
                      status: "running_model",
                      ...(maxTurns !== undefined ? { maxTurns } : {}),
                      ...(maxDurationMs !== undefined ? { maxDurationMs } : {}),
                      ...(startedAt !== undefined ? { startedAt } : {}),
                    },
                  }
                : message,
            ),
          }))
          return
        }

        if (event.type === "turn-start" && typeof event.turn === "number") {
          const turn = event.turn
          const runId = typeof event.runId === "string" ? event.runId : undefined
          turnTextStarted = false
          setState((prev) => ({
            ...prev,
            messages: prev.messages.map((message) =>
              message.id === requestId
                ? {
                    ...message,
                    agentRun: {
                      ...(message.agentRun ?? { status: "running_model", turn }),
                      ...(runId !== undefined ? { runId } : {}),
                      status: "running_model",
                      turn,
                    },
                  }
                : message,
            ),
          }))
          return
        }

        if (event.type === "tool-call" && typeof event.id === "string" && typeof event.name === "string") {
          const toolId = event.id
          const toolName = event.name
          const explicitTurn = typeof event.turn === "number" ? event.turn : undefined
          const providerExecuted =
            typeof event.providerExecuted === "boolean" ? event.providerExecuted : undefined
          setState((prev) => ({
            ...prev,
            messages: prev.messages.map((message) => {
              if (message.id !== requestId) return message
              const resolvedTurn = explicitTurn ?? (message.agentRun && message.agentRun.turn > 0 ? message.agentRun.turn : 1)
              const toolEntry: AgentToolCallEntry = {
                id: toolId,
                turn: resolvedTurn,
                name: toolName,
                input: event.input,
                ...(providerExecuted !== undefined ? { providerExecuted } : {}),
                status: "running",
                startedAt: Date.now(),
              }
              const existing = message.toolCalls ?? []
              const alreadyPresent = existing.some(
                (tc) => tc.id === toolId && tc.turn === resolvedTurn,
              )
              const nextToolCalls = alreadyPresent
                ? existing.map((tc) =>
                    tc.id === toolId && tc.turn === resolvedTurn ? toolEntry : tc,
                  )
                : [...existing, toolEntry]
              return {
                ...message,
                toolCalls: nextToolCalls,
                agentRun: {
                  ...(message.agentRun ?? { turn: resolvedTurn }),
                  status: "running_tools",
                  turn: explicitTurn ?? message.agentRun?.turn ?? resolvedTurn,
                },
              }
            }),
          }))
          return
        }

        if (event.type === "tool-result" && typeof event.id === "string") {
          const toolId = event.id
          const toolName = typeof event.name === "string" ? event.name : "tool"
          const explicitTurn = typeof event.turn === "number" ? event.turn : undefined
          const isError = event.isError === true
          const output = event.output
          const finishedAt = Date.now()
          setState((prev) => ({
            ...prev,
            messages: prev.messages.map((message) => {
              if (message.id !== requestId) return message
              const existing = message.toolCalls ?? []
              const resolvedTurn =
                explicitTurn ?? (message.agentRun && message.agentRun.turn > 0 ? message.agentRun.turn : 1)
              let matchIndex = existing.findIndex(
                (tc) =>
                  tc.id === toolId &&
                  (explicitTurn !== undefined ? tc.turn === explicitTurn : tc.status === "running"),
              )
              if (matchIndex < 0 && explicitTurn === undefined) {
                for (let idx = existing.length - 1; idx >= 0; idx -= 1) {
                  if (existing[idx]?.id === toolId) {
                    matchIndex = idx
                    break
                  }
                }
              }
              const nextToolCalls: ReadonlyArray<AgentToolCallEntry> =
                matchIndex >= 0
                  ? existing.map((tc, idx) =>
                      idx === matchIndex
                        ? {
                            ...tc,
                            output,
                            ...(event.isError !== undefined ? { isError } : {}),
                            status: isError ? "error" : "complete",
                            finishedAt,
                          }
                        : tc,
                    )
                  : [
                      ...existing,
                      {
                        id: toolId,
                        turn: resolvedTurn,
                        name: toolName,
                        input: undefined,
                        output,
                        ...(event.isError !== undefined ? { isError } : {}),
                        status: isError ? "error" : "complete",
                        startedAt: finishedAt,
                        finishedAt,
                      },
                    ]
              const hasRunningTool = nextToolCalls.some((tc) => tc.status === "running")
              return {
                ...message,
                toolCalls: nextToolCalls,
                ...(message.agentRun
                  ? {
                      agentRun: {
                        ...message.agentRun,
                        status: hasRunningTool ? ("running_tools" as const) : ("running_model" as const),
                      },
                    }
                  : {}),
              }
            }),
          }))
          return
        }

        if (event.type === "turn-finish") {
          const turn = typeof event.turn === "number" ? event.turn : undefined
          setState((prev) => ({
            ...prev,
            messages: prev.messages.map((message) =>
              message.id === requestId && message.agentRun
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

        if (event.type === "run-finish") {
          receivedFinish = true
          const terminalStatus = parseAgentTerminalStatus(event.status)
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

          controllerRef.current = undefined
          activeRequestIdRef.current = undefined
          activeRunIdRef.current = undefined
          statusRef.current = "idle"

          setState((prev) => ({
            ...prev,
            usage: parsedUsage,
            status: "idle",
            activeRequestId: undefined,
            activeAssistantMessageId: undefined,
            controller: undefined,
            messages: prev.messages.map((message) => {
              if (message.id !== requestId) return message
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
      } else if (event.type === "finish") {
        receivedFinish = true
        const parsedUsage = parseTokenUsage(event.usage)
        controllerRef.current = undefined
        activeRequestIdRef.current = undefined
        statusRef.current = "idle"
        setState((prev) => ({
          ...prev,
          usage: parsedUsage,
          status: "idle",
          activeRequestId: undefined,
          activeAssistantMessageId: undefined,
          controller: undefined,
          messages: prev.messages.map((message) =>
            message.id === requestId ? { ...message, isStreaming: false } : message,
          ),
        }))
        return
      }

      if (event.type === "error" && event.error && typeof event.error === "object") {
        receivedStreamError = true
        const sseError = event.error as SidecarSseError
        controllerRef.current = undefined
        activeRequestIdRef.current = undefined
        activeRunIdRef.current = undefined
        statusRef.current = "idle"
        setState((prev) => ({
          ...prev,
          status: "idle",
          activeRequestId: undefined,
          activeAssistantMessageId: undefined,
          controller: undefined,
          messages: prev.messages.map((message) => {
            if (message.id !== requestId) return message
            const nextToolCalls = finalizeInFlightToolCalls(message.toolCalls, sseError.message)
            return {
              ...message,
              error: sseError,
              isStreaming: false,
              ...(nextToolCalls ? { toolCalls: nextToolCalls } : {}),
              ...(message.agentRun ? { agentRun: markAgentRunErrored(message.agentRun) } : {}),
            }
          }),
        }))
        onStreamErrorRef.current?.(sseError)
      }
    }

    try {
      if (requestMode === "agent") {
        await activeClient.runAgent(requestPayload, {
          signal: controller.signal,
          onEvent: handleEvent,
        })
      } else {
        await activeClient.streamChat(requestPayload, {
          signal: controller.signal,
          onEvent: handleEvent,
        })
      }

      if (isCurrentRequest() && !receivedFinish && !receivedStreamError) {
        const interrupted: SidecarSseError = {
          kind: "transport",
          code: "STREAM_INTERRUPTED",
          message: "Response stream ended unexpectedly before completion",
          isRetryable: true,
        }
        controllerRef.current = undefined
        activeRequestIdRef.current = undefined
        activeRunIdRef.current = undefined
        statusRef.current = "idle"
        setState((prev) => ({
          ...prev,
          status: "idle",
          activeRequestId: undefined,
          activeAssistantMessageId: undefined,
          controller: undefined,
          messages: prev.messages.map((message) => {
            if (message.id !== requestId) return message
            const nextToolCalls = finalizeInFlightToolCalls(message.toolCalls, interrupted.message)
            return {
              ...message,
              error: interrupted,
              isStreaming: false,
              ...(nextToolCalls ? { toolCalls: nextToolCalls } : {}),
              ...(message.agentRun ? { agentRun: markAgentRunErrored(message.agentRun) } : {}),
            }
          }),
        }))
        onStreamErrorRef.current?.(interrupted)
      }
    } catch (error: unknown) {
      if (controllerRef.current === controller && activeRequestIdRef.current === requestId) {
        if (!controller.signal.aborted && !receivedFinish && !receivedStreamError) {
          const failure: SidecarSseError =
            error instanceof SidecarHttpError
              ? {
                  kind: "sidecar",
                  message: error.message,
                  code: error.code,
                  status: error.status,
                  isRetryable: error.status === 429 || error.status >= 500,
                }
              : error instanceof SidecarStreamReadError
                ? {
                    kind: "transport",
                    code: "STREAM_INTERRUPTED",
                    message: "Response stream ended unexpectedly before completion",
                    isRetryable: true,
                  }
                : {
                    kind: "transport",
                    message:
                      error instanceof Error ? error.message : "Could not reach the local runtime",
                    isRetryable: true,
                  }
          setState((prev) => ({
            ...prev,
            messages: prev.messages.map((message) => {
              if (message.id !== requestId) return message
              const nextToolCalls = finalizeInFlightToolCalls(message.toolCalls, failure.message)
              return {
                ...message,
                error: failure,
                isStreaming: false,
                ...(nextToolCalls ? { toolCalls: nextToolCalls } : {}),
                ...(message.agentRun ? { agentRun: markAgentRunErrored(message.agentRun) } : {}),
              }
            }),
          }))
          onStreamErrorRef.current?.(failure)
        }
      }
    } finally {
      if (controllerRef.current === controller && activeRequestIdRef.current === requestId) {
        controllerRef.current = undefined
        activeRequestIdRef.current = undefined
        activeRunIdRef.current = undefined
        statusRef.current = "idle"
        setState((prev) => ({
          ...prev,
          status: "idle",
          activeRequestId: undefined,
          activeAssistantMessageId: undefined,
          controller: undefined,
          messages: prev.messages.map((message) =>
            message.id === requestId ? { ...message, isStreaming: false } : message,
          ),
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
