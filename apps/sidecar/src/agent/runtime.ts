import { Message, type AssistantMessage, type ModelRecord, type Usage } from "@openagent/ai"
import {
  AgentToolRegistry,
  createAbortError,
  type ToolAuthorizationCheck,
} from "./tools.ts"
import { TOOL_PERMISSION_VERSION, type PermissionEngine } from "../permissions/index.ts"
import {
  mergeUsage,
  type LiveModelRepinControl,
  type LiveSteeringQueueControl,
  type SteeringDeliveryResult,
  type AgentExecutionEngine,
} from "./engine.ts"
import {
  isAgentRunTerminalStatus,
  resolveAgentRuntimeLimits,
  type AgentRunActiveStatus,
  type AgentRunCancelResponse,
  type AgentRunFinishEvent,
  type AgentRunStartEvent,
  type AgentRunTerminalStatus,
  type AgentRuntimeLimits,
  type AgentTurnFinishEvent,
} from "./types.ts"
import type { LifecycleStore } from "../sessions/store.ts"
import type { SandboxManager } from "../sandbox/manager.ts"
import {
  SandboxError,
  SandboxErrorCode,
  type ApprovedWorkspaceApply,
  type WorkspaceDiff,
  type WorkspaceFileChange,
} from "../sandbox/backend.ts"
import type { WorkspaceSnapshotStore } from "../sessions/workspace-snapshots.ts"
import { SidecarRequestError } from "../http/errors.ts"
import { formatSseFrame, normalizeSseError, type SidecarSseError } from "../http/sse.ts"

const MAX_TERMINAL_STATUS_CACHE = 256

interface ActiveAgentRun {
  readonly runId: string
  sessionId?: string
  status: AgentRunActiveStatus
  readonly abortController: AbortController
  abortCause?: "cancelled" | "timeout" | "disconnect"
  readonly completionPromise: Promise<void>
  liveQueue?: LiveSteeringQueueControl | undefined
  modelRepin?: LiveModelRepinControl | undefined
  readonly steeringDispatched: Set<string>
  readonly steeringQueueIds: Map<string, string | null>
}

export interface AgentRunSandbox {
  readonly manager: SandboxManager
  readonly workspacePath: string
}

export interface RuntimeSkillSource {
  resolveForModel(): ReadonlyArray<{ readonly name: string; readonly description: string }>
  load(name: string): { readonly name: string; readonly description: string; readonly body: string }
}

export interface AgentRunManagerOptions {
  readonly engine: AgentExecutionEngine
  readonly toolRegistry: AgentToolRegistry
  readonly limits?: Partial<AgentRuntimeLimits>
  readonly lifecycle?: LifecycleStore
  readonly sandbox?: AgentRunSandbox
  readonly permissions?: PermissionEngine
  readonly workspaceSnapshots?: WorkspaceSnapshotStore
  readonly skills?: RuntimeSkillSource
}

export interface StartAgentRunOptions {
  readonly sessionId?: string
  readonly model: ModelRecord<"language", Record<string, unknown>>
  readonly messages: ReadonlyArray<Message>
  readonly system?: string
  readonly maxTurns?: number
  readonly maxDurationMs?: number
  readonly tools?: ReadonlyArray<string>
  readonly requestSignal: AbortSignal
}

/**
 * Sidecar-owned application run lifecycle: run identity, session association,
 * limits, timers, cancellation, SSE delivery, persistence and terminal status.
 * Model/tool orchestration lives behind the injected execution engine.
 */
export class AgentRunManager {
  private readonly engine: AgentExecutionEngine
  readonly toolRegistry: AgentToolRegistry
  readonly limits: AgentRuntimeLimits
  private readonly activeRuns = new Map<string, ActiveAgentRun>()
  private readonly terminalStatuses = new Map<string, AgentRunTerminalStatus>()

  private readonly lifecycle: LifecycleStore | undefined
  private readonly sandbox: AgentRunSandbox | undefined
  private readonly permissions: PermissionEngine | undefined
  private readonly workspaceSnapshots: WorkspaceSnapshotStore | undefined
  private readonly skills: RuntimeSkillSource | undefined

  constructor(options: AgentRunManagerOptions) {
    this.lifecycle = options.lifecycle
    this.engine = options.engine
    this.toolRegistry = options.toolRegistry
    this.limits = resolveAgentRuntimeLimits(options.limits)
    this.sandbox = options.sandbox
    this.permissions = options.permissions
    this.workspaceSnapshots = options.workspaceSnapshots
    this.skills = options.skills
  }

  get activeRunCount(): number {
    return this.activeRuns.size
  }

  getRunStatus(runId: string): AgentRunActiveStatus | AgentRunTerminalStatus | undefined {
    return this.activeRuns.get(runId)?.status ?? this.terminalStatuses.get(runId)
  }

  private recordTerminalStatus(runId: string, status: AgentRunTerminalStatus): void {
    if (this.terminalStatuses.has(runId)) {
      this.terminalStatuses.delete(runId)
    }
    this.terminalStatuses.set(runId, status)
    while (this.terminalStatuses.size > MAX_TERMINAL_STATUS_CACHE) {
      const oldestKey = this.terminalStatuses.keys().next().value
      if (oldestKey === undefined) {
        break
      }
      this.terminalStatuses.delete(oldestKey)
    }
  }

  private finalizeRun(runId: string, status: AgentRunTerminalStatus): void {
    this.activeRuns.delete(runId)
    this.recordTerminalStatus(runId, status)
  }

  private triggerAbort(
    activeRun: ActiveAgentRun,
    cause: "cancelled" | "timeout" | "disconnect",
  ): void {
    if (activeRun.abortCause === undefined) {
      activeRun.abortCause = cause
    }
    try {
      if (activeRun.abortCause === "cancelled" && activeRun.status !== "cancelling" &&
        !isAgentRunTerminalStatus(activeRun.status)) {
        this.lifecycle?.transition(activeRun.runId, "cancelling")
        activeRun.status = "cancelling"
      }
    } finally {
      if (!activeRun.abortController.signal.aborted) {
        activeRun.abortController.abort(createAbortError(`Agent run ${cause}`))
      }
      if (this.sandbox !== undefined) {
        void this.sandbox.manager.cancelRun(activeRun.runId).catch((cleanupError: unknown) => {
          const message = cleanupError instanceof Error ? cleanupError.message : String(cleanupError)
          console.error(`Sandbox cancellation failed for run ${activeRun.runId}: ${message}`)
        })
      }
    }
  }

  private async captureWorkspaceSnapshot(
    runId: string,
    runScope: { readonly sessionId: string } | undefined,
    phase: "before" | "after",
  ): Promise<void> {
    if (this.workspaceSnapshots === undefined || this.sandbox === undefined || runScope === undefined) {
      return
    }
    try {
      await this.workspaceSnapshots.capture({
        sessionId: runScope.sessionId,
        runId,
        phase,
        workspaceDir: this.sandbox.workspacePath,
      })
    } catch (snapshotError: unknown) {
      const message = snapshotError instanceof Error ? snapshotError.message : "unknown error"
      console.error(`Workspace snapshot (${phase}) failed for run ${runId}: ${message}`)
    }
  }

  private findActiveSessionRun(sessionId: string): ActiveAgentRun | undefined {
    for (const active of this.activeRuns.values()) {
      if (active.sessionId === sessionId) return active
    }
    return undefined
  }

  async repinLiveModel(sessionId: string, model: string, reasoningEffort?: string): Promise<"repinned" | "none"> {
    if (typeof model !== "string" || model.trim().length === 0 || model.trim().length > 200) {
      throw new SidecarRequestError(400, "INVALID_REQUEST", "Model must be a bounded non-empty string")
    }
    if (
      reasoningEffort !== undefined
      && (typeof reasoningEffort !== "string" || reasoningEffort.trim().length === 0 || reasoningEffort.trim().length > 32)
    ) {
      throw new SidecarRequestError(400, "INVALID_REQUEST", "Reasoning effort must be a bounded non-empty string")
    }
    const active = this.findActiveSessionRun(sessionId)
    const control = active?.modelRepin
    if (active === undefined || control === undefined) return "none"
    try {
      await control.repin(model.trim(), reasoningEffort === undefined ? undefined : reasoningEffort.trim())
      return "repinned"
    } catch (error: unknown) {
      const message = error instanceof Error ? error.message : "unknown error"
      console.error(`Live model re-pin failed for session ${sessionId}: ${message.slice(0, 160)}`)
      throw new SidecarRequestError(409, "MODEL_REPIN_REJECTED", "The live Freehand session rejected the model switch")
    }
  }

  async mirrorQueueEdit(
    sessionId: string,
    id: string,
    text: string,
    mode?: "steer" | "queue",
  ): Promise<"mirrored" | "none"> {
    const active = this.findActiveSessionRun(sessionId)
    const control = active?.liveQueue
    const acpQueueId = active?.steeringQueueIds.get(id)
    if (active === undefined || control === undefined || acpQueueId === undefined || acpQueueId === null) {
      return "none"
    }
    try {
      await control.edit(acpQueueId, text, mode)
      return "mirrored"
    } catch (error: unknown) {
      const message = error instanceof Error ? error.message : "unknown error"
      if (/already|read|delivered|unknown|not found|no active/i.test(message)) {
        this.lifecycle?.settleQueuedMessage(sessionId, id, "delivered")
        active.steeringQueueIds.delete(id)
      }
      throw new SidecarRequestError(409, "QUEUE_MIRROR_REJECTED", "The live Freehand queue rejected the edit")
    }
  }

  async mirrorQueueWithdraw(sessionId: string, id: string): Promise<"mirrored" | "none"> {
    const active = this.findActiveSessionRun(sessionId)
    const control = active?.liveQueue
    const acpQueueId = active?.steeringQueueIds.get(id)
    if (active === undefined || control === undefined || acpQueueId === undefined || acpQueueId === null) {
      return "none"
    }
    try {
      await control.withdraw(acpQueueId)
      return "mirrored"
    } catch (error: unknown) {
      const message = error instanceof Error ? error.message : "unknown error"
      if (/already|read|delivered|unknown|not found|no active/i.test(message)) {
        this.lifecycle?.settleQueuedMessage(sessionId, id, "delivered")
        active.steeringQueueIds.delete(id)
      }
      throw new SidecarRequestError(409, "QUEUE_MIRROR_REJECTED", "The live Freehand queue rejected the withdrawal")
    }
  }

  startRun(options: StartAgentRunOptions): {
    readonly runId: string
    readonly stream: ReadableStream<Uint8Array>
  } {
    const runId = crypto.randomUUID()
    const effectiveMaxTurns = Math.min(
      Math.max(1, options.maxTurns ?? this.limits.defaultMaxTurns),
      this.limits.maxAllowedTurns,
    )
    const effectiveMaxDurationMs = Math.min(
      Math.max(1, options.maxDurationMs ?? this.limits.defaultMaxDurationMs),
      this.limits.maxAllowedDurationMs,
    )
    const toolDefinitions = this.toolRegistry.toToolDefinitions(options.tools)
    const allowedToolNames = new Set(toolDefinitions.map((tool) => tool.name))
    const skills = this.skills
    let systemPrompt = options.system
    if (skills !== undefined) {
      const available = skills.resolveForModel()
      if (available.length > 0) {
        const indexLines = available.slice(0, 50)
          .map((entry) => `- ${entry.name}: ${entry.description}`)
          .join("\n")
        const block = `Available skills (invoke with /skill <name>):\n${indexLines}`
        systemPrompt = systemPrompt === undefined ? block : `${systemPrompt}\n\n${block}`
      }
    }
    const expandUserText = (text: string): Message => {
      const trimmed = text.trim()
      if (!trimmed.startsWith("/skill")) return Message.user(text)
      const match = /^\/skill\s+([a-z0-9][a-z0-9-]{0,63})(?:\s+([\s\S]*))?$/.exec(trimmed)
      if (match === null) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "Use /skill <name>")
      }
      if (skills === undefined) {
        throw new SidecarRequestError(404, "SKILL_NOT_FOUND", "Skill not found or not trusted")
      }
      const loaded = skills.load(match[1] ?? "")
      const args = (match[2] ?? "").trim()
      const content = args.length > 0
        ? `# Skill: ${loaded.name}\n\n${loaded.body}\n\nUser arguments: ${args}`
        : `# Skill: ${loaded.name}\n\n${loaded.body}`
      return Message.user(content)
    }
    const preparedMessages: ReadonlyArray<Message> = options.messages.map((message) =>
      message.role === "user" ? expandUserText(Message.text(message)) : message)

    const abortController = new AbortController()
    let resolveCompletion!: () => void
    const completionPromise = new Promise<void>((resolve) => {
      resolveCompletion = resolve
    })

    const activeRun: ActiveAgentRun = {
      runId,
      status: "queued",
      abortController,
      completionPromise,
      steeringDispatched: new Set(),
      steeringQueueIds: new Map(),
    }

    const lifecycle = this.lifecycle
    let runScope: { readonly sessionId: string; readonly workspaceId: string } | undefined
    let runMessages: ReadonlyArray<Message> = preparedMessages
    if (lifecycle) {
      const sessionId = options.sessionId ?? lifecycle.createSession("local").id
      const session = lifecycle.session(sessionId)
      if (!session) throw new SidecarRequestError(404, "SESSION_NOT_FOUND", "Session not found")
      if (session.state !== "active" && session.state !== "starting") {
        throw new SidecarRequestError(409, "SESSION_INACTIVE", "Session is not active")
      }
      runScope = { sessionId, workspaceId: session.workspaceId }
      activeRun.sessionId = sessionId
      if (session.state === "starting") lifecycle.transitionSession(sessionId, "active")
      const queued = lifecycle.queuedMessages(sessionId)
      if (queued.length > 0) {
        runMessages = [...preparedMessages, ...queued.map((entry) => expandUserText(entry.text))]
      }
      const parameters = {
        model: options.model.id, provider: options.model.provider,
        maxTurns: effectiveMaxTurns, maxDurationMs: effectiveMaxDurationMs,
        tools: [...allowedToolNames],
      }
      lifecycle.createRun(sessionId, runId, parameters, runMessages
        .filter(message => message.role === "user" || message.role === "assistant")
        .map(message => ({ role: message.role, content: Message.text(message) })))
      for (const entry of queued) {
        lifecycle.settleQueuedMessage(sessionId, entry.id, "delivered")
      }
      lifecycle.transition(runId, "queued")
    }
    this.activeRuns.set(runId, activeRun)

    let streamClosed = false
    let durationTimer: ReturnType<typeof setTimeout> | undefined
    let onRequestAbort: (() => void) | undefined

    const cleanupResources = (): void => {
      if (durationTimer !== undefined) {
        clearTimeout(durationTimer)
        durationTimer = undefined
      }
      if (onRequestAbort !== undefined) {
        options.requestSignal.removeEventListener("abort", onRequestAbort)
        onRequestAbort = undefined
      }
    }

    onRequestAbort = (): void => {
      this.triggerAbort(activeRun, "disconnect")
    }
    if (options.requestSignal.aborted) {
      this.triggerAbort(activeRun, "disconnect")
    } else {
      options.requestSignal.addEventListener("abort", onRequestAbort, { once: true })
    }

    durationTimer = setTimeout(() => {
      this.triggerAbort(activeRun, "timeout")
    }, effectiveMaxDurationMs)

    const stream = new ReadableStream<Uint8Array>({
      start: async (controller): Promise<void> => {
        const safeEnqueue = (eventName: string, data: unknown): void => {
          if (streamClosed || options.requestSignal.aborted) {
            return
          }
          try {
            controller.enqueue(formatSseFrame(eventName, data))
          } catch (enqueueError: unknown) {
            void enqueueError
          }
        }

        const startedAt = Date.now()
        let currentTurn = 0
        let lastFinish: AgentTurnFinishEvent["finish"] | undefined
        let lastMessage: AssistantMessage | undefined
        let totalUsage: Usage | undefined
        let terminalStatus: AgentRunTerminalStatus | undefined
        let terminalError: SidecarSseError | undefined

        try {
          const runStartEvent: AgentRunStartEvent = {
            type: "run-start",
            runId,
            status: "running_model",
            maxTurns: effectiveMaxTurns,
            maxDurationMs: effectiveMaxDurationMs,
            startedAt,
            tools: toolDefinitions.map((tool) => tool.name),
          }
          safeEnqueue("run-start", runStartEvent)

          if (this.sandbox !== undefined) {
            await this.captureWorkspaceSnapshot(runId, runScope, "before")
            await this.sandbox.manager.provisionRun(runId, this.sandbox.workspacePath)
          }
          if (abortController.signal.aborted) {
            throw createAbortError(requestSignalReason(abortController.signal))
          }

          const permissions = this.permissions
          const scope = runScope
          const authorizeToolCall: ToolAuthorizationCheck | undefined =
            permissions !== undefined && scope !== undefined
              ? async (call, tool, parsedInput, signal) => {
                  const decision = await permissions.authorize({
                    workspaceId: scope.workspaceId,
                    sessionId: scope.sessionId,
                    runId,
                    toolCallId: call.id,
                    toolName: tool.name,
                    version: TOOL_PERMISSION_VERSION,
                    capabilityKind: tool.capability.kind,
                    arguments: parsedInput,
                  }, signal, {
                    onApprovalRequested: (approval) => {
                      safeEnqueue("approval-requested", { type: "approval-requested", ...approval })
                    },
                  })
                  return decision === "allow"
                    ? { allow: true }
                    : { allow: false, reason: `Tool "${tool.name}" was not approved` }
                }
              : undefined

          const outcome = await this.engine.run(
            {
              runId,
              ...(runScope !== undefined ? { sessionId: runScope.sessionId } : {}),
              model: options.model,
              messages: runMessages,
              ...(systemPrompt !== undefined ? { system: systemPrompt } : {}),
              maxTurns: effectiveMaxTurns,
              toolDefinitions,
              allowedToolNames,
              signal: abortController.signal,
              ...(authorizeToolCall !== undefined ? { authorizeToolCall } : {}),
              ...(runScope !== undefined && lifecycle !== undefined
                ? {
                    consumeSteering: () => {
                      const steering = lifecycle.queuedMessages(runScope.sessionId)
                        .filter((entry) => entry.mode === "steer")
                      const delivered: Array<Message> = []
                      for (const entry of steering) {
                        if (!lifecycle.settleQueuedMessage(runScope.sessionId, entry.id, "delivered")) continue
                        delivered.push(expandUserText(entry.text))
                      }
                      return delivered
                    },
                    consumeSteeringEntries: () => {
                      const entries = lifecycle.queuedMessages(runScope.sessionId)
                        .filter((entry) => entry.mode === "steer" && !activeRun.steeringDispatched.has(entry.id))
                      for (const entry of entries) activeRun.steeringDispatched.add(entry.id)
                      return entries.map((entry) => ({ id: entry.id, text: entry.text }))
                    },
                    reportSteeringResult: (id: string, result: SteeringDeliveryResult) => {
                      if (result.status === "started") {
                        lifecycle.settleQueuedMessage(runScope.sessionId, id, "delivered")
                        activeRun.steeringQueueIds.delete(id)
                        return
                      }
                      if (result.status === "queued") {
                        activeRun.steeringQueueIds.set(id, result.acpQueueId)
                        return
                      }
                      activeRun.steeringQueueIds.delete(id)
                    },
                    registerLiveQueue: (control: LiveSteeringQueueControl | null) => {
                      activeRun.liveQueue = control ?? undefined
                    },
                    registerModelRepin: (control: LiveModelRepinControl | null) => {
                      activeRun.modelRepin = control ?? undefined
                    },
                  }
                : {}),
            },
            {
              emit: (eventName, data) => {
                safeEnqueue(eventName, data)
              },
              onStatus: (status) => {
                lifecycle?.transition(runId, status)
                activeRun.status = status
              },
              onTurnStart: (turn) => {
                currentTurn = turn
              },
              onTurnResolved: (resolution) => {
                totalUsage = mergeUsage(totalUsage, resolution.usage)
                lastFinish = resolution.finish
                lastMessage = resolution.message
              },
              recordAssistantMessage: (message) => {
                lifecycle?.recordMessage(runId, {
                  role: "assistant",
                  content: Message.text(message),
                })
              },
              saveCheckpoint: (checkpoint) => {
                if (!lifecycle) {
                  return
                }
                lifecycle.saveCheckpoint(runId, {
                  turn: checkpoint.turn,
                  conversation: checkpoint.conversation
                    .filter(message => message.role === "user" || message.role === "assistant")
                    .map(message => ({ role: message.role, content: Message.text(message) })),
                  toolResults: lifecycle.toolResults(runId),
                })
              },
              recordToolResult: (result) => {
                lifecycle?.recordTool(runId, result.id, result.name, result.isError ?? false)
              },
              ...(runScope !== undefined
                ? {
                    onExternalSessionId: (externalSessionId: string) => {
                      if (!lifecycle) return
                      try {
                        lifecycle.bindFreehandSession(runScope.sessionId, externalSessionId)
                      } catch (bindError: unknown) {
                        const message = bindError instanceof Error ? bindError.message : "unknown error"
                        console.error(`Freehand session binding failed for ${runId}: ${message}`)
                      }
                    },
                  }
                : {}),
            },
          )
          if (outcome.terminalStatus !== undefined) {
            terminalStatus = outcome.terminalStatus
          }
        } catch (error: unknown) {
          if (abortController.signal.aborted) {
            terminalStatus = activeRun.abortCause === "timeout" ? "timeout" : "cancelled"
          } else {
            terminalStatus = "error"
            terminalError = normalizeSseError(error)
          }
        } finally {
          cleanupResources()

          let sandboxCleanupError: unknown
          if (this.sandbox !== undefined) {
            try {
              await this.sandbox.manager.disposeRun(runId)
              await this.captureWorkspaceSnapshot(runId, runScope, "after")
            } catch (error: unknown) {
              sandboxCleanupError = error
            }
          }
          if (sandboxCleanupError !== undefined) {
            terminalStatus = "error"
            terminalError = normalizeSseError(sandboxCleanupError)
          }

          if (terminalStatus === undefined) {
            if (abortController.signal.aborted) {
              terminalStatus = activeRun.abortCause === "timeout" ? "timeout" : "cancelled"
            } else {
              terminalStatus = "error"
              terminalError = {
                kind: "stream-error",
                message: "Agent run terminated unexpectedly",
                isRetryable: false,
              }
            }
          }

          if (terminalStatus === "completed" || terminalStatus === "max_turns") {
            const sessionId = activeRun.sessionId
            if (lifecycle !== undefined && sessionId !== undefined) {
              for (const mirroredId of activeRun.steeringQueueIds.keys()) {
                lifecycle.settleQueuedMessage(sessionId, mirroredId, "delivered")
              }
            }
          }
          activeRun.liveQueue = undefined
          activeRun.modelRepin = undefined
          try {
            lifecycle?.transition(runId, terminalStatus, undefined, {
              turns: currentTurn,
              durationMs: Math.max(0, Date.now() - startedAt),
              ...(totalUsage === undefined ? {} : { usage: totalUsage }),
            })
          } catch {
            terminalStatus = "error"
            terminalError = { kind: "persistence-error", message: "Unable to record run status", isRetryable: false }
          }
          this.finalizeRun(runId, terminalStatus)

          const runFinishEvent: AgentRunFinishEvent = {
            type: "run-finish",
            runId,
            status: terminalStatus,
            turns: currentTurn,
            durationMs: Math.max(0, Date.now() - startedAt),
            ...(lastFinish !== undefined ? { finish: lastFinish } : {}),
            ...(totalUsage !== undefined ? { usage: totalUsage } : {}),
            ...(lastMessage !== undefined ? { message: lastMessage } : {}),
            ...(terminalError !== undefined ? { error: terminalError } : {}),
          }
          safeEnqueue("run-finish", runFinishEvent)

          if (!streamClosed) {
            try {
              controller.close()
            } catch (closeError: unknown) {
              void closeError
            }
          }
          resolveCompletion()
        }
      },
      cancel: (): void => {
        streamClosed = true
        this.triggerAbort(activeRun, "disconnect")
        cleanupResources()
      },
    })

    return { runId, stream }
  }

  interruptRun(runId: string): boolean {
    const run = this.activeRuns.get(runId)
    if (!run || run.abortCause || !this.lifecycle?.transition(runId, "interrupted", "requested")) return false
    this.triggerAbort(run, "disconnect")
    return true
  }

  cancelRun(runId: string): AgentRunCancelResponse {
    const activeRun = this.activeRuns.get(runId)
    if (activeRun !== undefined) {
      if (activeRun.abortCause === "timeout") {
        return {
          runId,
          cancelled: false,
          alreadyTerminal: true,
          status: "timeout",
        }
      }
      if (activeRun.abortCause === "disconnect") {
        return {
          runId,
          cancelled: false,
          alreadyTerminal: true,
          status: "cancelled",
        }
      }
      this.triggerAbort(activeRun, "cancelled")
      return {
        runId,
        cancelled: true,
        status: activeRun.status,
      }
    }

    const terminalStatus = this.terminalStatuses.get(runId)
    if (terminalStatus !== undefined) {
      return {
        runId,
        cancelled: false,
        alreadyTerminal: true,
        status: terminalStatus,
      }
    }

    throw new SidecarRequestError(404, "RUN_NOT_FOUND", `Agent run "${runId}" was not found`)
  }

  async disposeAll(): Promise<void> {
    const active = Array.from(this.activeRuns.values())
    for (const run of active) {
      this.triggerAbort(run, "cancelled")
    }
    if (active.length > 0) {
      await Promise.allSettled(active.map((run) => run.completionPromise))
    }
    if (this.sandbox !== undefined) {
      await this.sandbox.manager.reapLeakedContainers()
    }
  }

  async inspectWorkingCopyDiff(runId: string): Promise<WorkspaceDiff> {
    if (this.sandbox === undefined) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        "No sandbox is configured for working copy inspection",
        "AgentRunManager.inspectWorkingCopyDiff",
      )
    }
    return this.sandbox.manager.inspectWorkingCopyDiff(runId)
  }

  async applyApprovedWorkingCopyChanges(
    runId: string,
    approval: ApprovedWorkspaceApply,
  ): Promise<ReadonlyArray<WorkspaceFileChange>> {
    if (this.sandbox === undefined) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        "No sandbox is configured for working copy apply",
        "AgentRunManager.applyApprovedWorkingCopyChanges",
      )
    }
    return this.sandbox.manager.applyApprovedWorkingCopyChanges(runId, approval)
  }
}

const requestSignalReason = (signal: AbortSignal): unknown =>
  signal.reason ?? new Error("Agent run aborted")
