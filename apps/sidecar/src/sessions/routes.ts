import { randomUUID } from "node:crypto"
import type { AgentRunManager } from "../agent/runtime.ts"
import { readJsonObject, sendError, sendJson } from "../http/respond.ts"
import type { LifecycleStore } from "./store.ts"
import {
  WorkspaceRewindConflict,
  type WorkspaceSnapshotStore,
} from "./workspace-snapshots.ts"
import { formatSseFrame } from "../http/sse.ts"
import { SidecarRequestError } from "../http/errors.ts"

export interface SessionRewindDependencies {
  readonly snapshots: WorkspaceSnapshotStore
  readonly workspacePath: string
}

const UUID_PATTERN = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i

const isValidSessionState = (
  state: unknown,
): state is "active" | "paused" | "interrupted" | "completed" | "cancelled" | "error" => {
  return (
    state === "active" ||
    state === "paused" ||
    state === "interrupted" ||
    state === "completed" ||
    state === "cancelled" ||
    state === "error"
  )
}

const handleSessionEventsStream = (
  request: Request,
  sessionId: string,
  headers: Record<string, string>,
  store: LifecycleStore,
): Response => {
  const lastEventId = request.headers.get("Last-Event-ID")
  if (lastEventId !== null && !UUID_PATTERN.test(lastEventId)) {
    return sendError(400, "INVALID_CURSOR", "Invalid event ID", headers)
  }

  const startPosition = lastEventId === null ? 0 : store.cursor(sessionId, lastEventId)
  if (startPosition === null) {
    return sendError(409, "CURSOR_UNAVAILABLE", "Event ID is unavailable for this session", headers)
  }

  let cursor = startPosition
  let pollTimer: ReturnType<typeof setTimeout> | undefined
  let wakePoll: (() => void) | undefined
  let cancelled = false

  const stream = new ReadableStream<Uint8Array>({
    async pull(controller) {
      while (!cancelled && !request.signal.aborted && store.session(sessionId)) {
        const nextEvent = store.events(sessionId, cursor, 1)[0]
        if (nextEvent) {
          cursor = nextEvent.position
          controller.enqueue(formatSseFrame(nextEvent.type, nextEvent, nextEvent.eventId))
          return
        }

        await new Promise<void>((resolve) => {
          wakePoll = resolve
          pollTimer = setTimeout(resolve, 200)
        })
      }

      if (!cancelled) {
        controller.close()
      }
    },
    cancel() {
      cancelled = true
      if (pollTimer !== undefined) {
        clearTimeout(pollTimer)
      }
      wakePoll?.()
    },
  })

  return new Response(stream, {
    headers: {
      ...headers,
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-cache",
    },
  })
}

const mapRewindError = (error: unknown, headers: Record<string, string>): Response => {
  if (error instanceof WorkspaceRewindConflict) {
    return sendError(409, "REWIND_CONFLICT", "Rewind conflicts with workspace changes", headers, {
      files: error.files,
    })
  }
  const message = error instanceof Error ? error.message : "Unable to rewind session"
  if (message === "Session has unfinished runs") {
    return sendError(409, "SESSION_BUSY", message, headers)
  }
  if (message === "Session is trashed") {
    return sendError(409, "SESSION_TRASHED", message, headers)
  }
  if (message === "Checkpoint not found") {
    return sendError(404, "CHECKPOINT_NOT_FOUND", message, headers)
  }
  if (message === "No workspace snapshots found") {
    return sendError(409, "REWIND_UNAVAILABLE", message, headers)
  }
  return sendError(400, "INVALID_REQUEST", message, headers)
}

const handleSessionRoutes = async (
  request: Request,
  id: string | undefined,
  action: string | undefined,
  headers: Record<string, string>,
  store: LifecycleStore,
  agentRuns: AgentRunManager,
  rewindDeps?: SessionRewindDependencies,
): Promise<Response | null> => {
  const { method } = request

  if (id === undefined) {
    if (method === "GET") {
      const url = new URL(request.url)
      const query = url.searchParams.get("q")
      if (query !== null && query.length > 200) {
        return sendError(400, "INVALID_REQUEST", "Search query is too long", headers)
      }
      const archived = url.searchParams.get("archived")
      const trashed = url.searchParams.get("trashed")
      if ((archived !== null && archived !== "true" && archived !== "false") ||
        (trashed !== null && trashed !== "true" && trashed !== "false")) {
        return sendError(400, "INVALID_REQUEST", "Invalid session filter", headers)
      }
      return sendJson(200, store.sessions({
        ...(query !== null && query.trim().length > 0 ? { query } : {}),
        includeArchived: archived === "true",
        trashed: trashed === "true",
      }), headers)
    }
    if (method === "POST") {
      const payload = await readJsonObject(request)
      const workspaceId = payload?.workspaceId
      if (typeof workspaceId !== "string" || workspaceId.length === 0 || workspaceId.length > 256) {
        return sendError(400, "INVALID_REQUEST", "A workspace ID is required", headers)
      }
      return sendJson(201, store.createSession(workspaceId), headers)
    }
    return null
  }

  const session = store.session(id)
  if (!session) {
    return sendError(404, "SESSION_NOT_FOUND", "Session not found", headers)
  }

  if (action === undefined && method === "GET") {
    return sendJson(200, { ...session, messages: store.messages(id) }, headers)
  }

  if (action === undefined && method === "PATCH") {
    const payload = await readJsonObject(request)
    if (!payload) {
      return sendError(400, "INVALID_REQUEST", "A session metadata update is required", headers)
    }
    const keys = Object.keys(payload)
    if (keys.length === 0 || keys.some((key) => !["title", "pinned", "archived"].includes(key))) {
      return sendError(400, "INVALID_REQUEST", "Invalid session metadata update", headers)
    }
    if (payload.title !== undefined && payload.title !== null && typeof payload.title !== "string") {
      return sendError(400, "INVALID_REQUEST", "Session title must be a string or null", headers)
    }
    if (payload.pinned !== undefined && typeof payload.pinned !== "boolean") {
      return sendError(400, "INVALID_REQUEST", "Session pinned must be a boolean", headers)
    }
    if (payload.archived !== undefined && typeof payload.archived !== "boolean") {
      return sendError(400, "INVALID_REQUEST", "Session archived must be a boolean", headers)
    }
    try {
      const updated = store.updateSessionMetadata(id, {
        ...(payload.title !== undefined ? { title: payload.title } : {}),
        ...(payload.pinned !== undefined ? { pinned: payload.pinned } : {}),
        ...(payload.archived !== undefined ? { archived: payload.archived } : {}),
      })
      return sendJson(200, updated, headers)
    } catch (error) {
      const message = error instanceof Error ? error.message : "Invalid session metadata update"
      return sendError(400, "INVALID_REQUEST", message, headers)
    }
  }

  if (action === undefined && method === "DELETE") {
    if (session.trashedAt !== null && new URL(request.url).searchParams.get("confirm") !== "true") {
      return sendError(409, "DELETE_UNCONFIRMED", "Trashed session deletion requires confirm=true", headers)
    }
    return store.deleteSession(id)
      ? new Response(null, { status: 204, headers })
      : sendError(409, "SESSION_BUSY", "Session has unfinished runs", headers)
  }

  if (action === "fork" && method === "POST") {
    const payload = await readJsonObject(request)
    if (payload !== null &&
      Object.keys(payload).some((key) => !["title", "messageCount"].includes(key))) {
      return sendError(400, "INVALID_REQUEST", "Invalid fork request", headers)
    }
    const title = payload?.title
    const messageCount = payload?.messageCount
    if (title !== undefined && (typeof title !== "string" || title.trim().length === 0)) {
      return sendError(400, "INVALID_REQUEST", "Fork title must be a non-empty string", headers)
    }
    if (messageCount !== undefined &&
      (typeof messageCount !== "number" || !Number.isSafeInteger(messageCount) || messageCount < 0)) {
      return sendError(400, "INVALID_REQUEST", "Fork messageCount must be a non-negative integer", headers)
    }
    try {
      const forked = store.forkSession(id, {
        ...(typeof title === "string" ? { title } : {}),
        ...(typeof messageCount === "number" ? { messageCount } : {}),
      })
      return sendJson(201, forked, headers)
    } catch (error) {
      const message = error instanceof Error ? error.message : "Unable to fork session"
      if (message === "Session has unfinished runs") {
        return sendError(409, "SESSION_BUSY", message, headers)
      }
      if (message === "Session is trashed") {
        return sendError(409, "SESSION_TRASHED", message, headers)
      }
      return sendError(400, "INVALID_REQUEST", message, headers)
    }
  }

  if (action === "trash" && method === "POST") {
    const outcome = store.trashSession(id)
    if (outcome === "busy") {
      return sendError(409, "SESSION_BUSY", "Session has unfinished runs", headers)
    }
    return sendJson(200, store.session(id), headers)
  }

  if (action === "restore" && method === "POST") {
    const outcome = store.restoreSession(id)
    if (outcome === "not-trashed") {
      return sendError(409, "SESSION_NOT_TRASHED", "Session is not trashed", headers)
    }
    return sendJson(200, store.session(id), headers)
  }

  if (action === "rewind" && method === "POST") {
    const payload = await readJsonObject(request)
    if (payload !== null && Object.keys(payload).some((key) => !["checkpointId", "mode", "confirm"].includes(key))) {
      return sendError(400, "INVALID_REQUEST", "Invalid rewind request", headers)
    }
    const checkpointId = payload?.checkpointId
    const mode = payload?.mode ?? "conversation"
    const confirm = payload?.confirm
    if (checkpointId !== undefined && (typeof checkpointId !== "string" || checkpointId.length === 0)) {
      return sendError(400, "INVALID_REQUEST", "Invalid checkpoint id", headers)
    }
    if (mode !== "conversation" && mode !== "conversation-and-code") {
      return sendError(400, "INVALID_REQUEST", "Unsupported rewind mode", headers)
    }
    if (confirm !== undefined && typeof confirm !== "boolean") {
      return sendError(400, "INVALID_REQUEST", "Rewind confirm must be a boolean", headers)
    }
    const targetCheckpointId = typeof checkpointId === "string" ? checkpointId : undefined
    if (mode === "conversation-and-code") {
      if (rewindDeps === undefined) {
        return sendError(400, "INVALID_REQUEST", "Workspace rewind is unavailable", headers)
      }
      const resolvedCheckpointId = targetCheckpointId ?? store.latestCheckpointId(id)
      const checkpoint = resolvedCheckpointId === null ? null : store.checkpoint(resolvedCheckpointId)
      if (!checkpoint || store.run(checkpoint.runId)?.sessionId !== id) {
        return sendError(404, "CHECKPOINT_NOT_FOUND", "Checkpoint not found", headers)
      }
      try {
        const preview = await rewindDeps.snapshots.previewRewind(id, rewindDeps.workspacePath)
        if (!preview) {
          return sendError(409, "REWIND_UNAVAILABLE", "No workspace snapshots are available", headers)
        }
        if (preview.conflict && confirm !== true) {
          return sendError(
            409,
            "REWIND_CONFLICT",
            "Rewind conflicts with workspace changes",
            headers,
            { files: preview.files },
          )
        }
        const workspace = await rewindDeps.snapshots.rewind(id, rewindDeps.workspacePath, confirm === true)
        const result = store.rewindConversation(id, resolvedCheckpointId ?? undefined)
        return sendJson(200, { mode, workspace, ...result }, headers)
      } catch (error) {
        return mapRewindError(error, headers)
      }
    }
    try {
      const result = store.rewindConversation(id, targetCheckpointId)
      return sendJson(200, { mode, ...result }, headers)
    } catch (error) {
      return mapRewindError(error, headers)
    }
  }

  if (action === "queue" && method === "GET") {
    return sendJson(200, { messages: store.queuedMessages(id) }, headers)
  }

  if (action === "queue" && method === "POST") {
    const payload = await readJsonObject(request)
    if (payload === null) {
      return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", headers)
    }
    const unknown = Object.keys(payload).find((key) => key !== "text" && key !== "mode")
    if (unknown !== undefined) {
      return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`, headers)
    }
    const text = payload.text
    if (typeof text !== "string" || text.trim().length === 0 || text.length > 64_000) {
      return sendError(400, "INVALID_REQUEST", "Queued message text must be nonempty and bounded", headers)
    }
    const mode = payload.mode ?? "steer"
    if (mode !== "steer" && mode !== "queue") {
      return sendError(400, "INVALID_REQUEST", "Queued message mode must be steer or queue", headers)
    }
    if (session.trashedAt !== null) {
      return sendError(409, "SESSION_TRASHED", "Session is trashed", headers)
    }
    const record = store.enqueueQueuedMessage({ id: randomUUID(), sessionId: id, text, mode })
    return sendJson(201, record, headers)
  }

  if (action === "queue" && method === "PATCH") {
    const payload = await readJsonObject(request)
    if (payload === null) {
      return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", headers)
    }
    const unknown = Object.keys(payload).find((key) => key !== "id" && key !== "text" && key !== "mode")
    if (unknown !== undefined) {
      return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`, headers)
    }
    if (typeof payload.id !== "string" || !/^[A-Za-z0-9_-]{1,128}$/.test(payload.id)) {
      return sendError(400, "INVALID_REQUEST", "Invalid queued message id", headers)
    }
    if (typeof payload.text !== "string" || payload.text.trim().length === 0 || payload.text.length > 64_000) {
      return sendError(400, "INVALID_REQUEST", "Queued message text must be nonempty and bounded", headers)
    }
    if (payload.mode !== undefined && payload.mode !== "steer" && payload.mode !== "queue") {
      return sendError(400, "INVALID_REQUEST", "Queued message mode must be steer or queue", headers)
    }
    try {
      await agentRuns.mirrorQueueEdit(
        id,
        payload.id,
        payload.text,
        payload.mode as "steer" | "queue" | undefined,
      )
    } catch (error: unknown) {
      if (error instanceof SidecarRequestError) {
        return sendError(error.status, error.code, error.message, headers)
      }
      throw error
    }
    const updated = store.editQueuedMessage(id, payload.id, payload.text, payload.mode as "steer" | "queue" | undefined)
    if (updated === null) {
      return sendError(404, "QUEUED_MESSAGE_NOT_FOUND", "Queued message is not awaiting delivery", headers)
    }
    return sendJson(200, updated, headers)
  }

  if (action === "model" && method === "POST") {
    const payload = await readJsonObject(request)
    if (payload === null) {
      return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", headers)
    }
    const unknown = Object.keys(payload).find((key) => key !== "model" && key !== "reasoningEffort")
    if (unknown !== undefined) {
      return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`, headers)
    }
    if (typeof payload.model !== "string" || payload.model.trim().length === 0 || payload.model.trim().length > 200) {
      return sendError(400, "INVALID_REQUEST", "Model must be a bounded non-empty string", headers)
    }
    if (
      payload.reasoningEffort !== undefined
      && (typeof payload.reasoningEffort !== "string"
        || payload.reasoningEffort.trim().length === 0
        || payload.reasoningEffort.trim().length > 32)
    ) {
      return sendError(400, "INVALID_REQUEST", "Reasoning effort must be a bounded non-empty string", headers)
    }
    if (session.trashedAt !== null) {
      return sendError(409, "SESSION_TRASHED", "Session is trashed", headers)
    }
    try {
      const result = await agentRuns.repinLiveModel(
        id,
        payload.model,
        payload.reasoningEffort as string | undefined,
      )
      if (result === "none") {
        return sendError(409, "MODEL_REPIN_REJECTED", "No active run is available to re-pin", headers)
      }
      return sendJson(200, { repinned: true, model: payload.model.trim() }, headers)
    } catch (error: unknown) {
      if (error instanceof SidecarRequestError) {
        return sendError(error.status, error.code, error.message, headers)
      }
      throw error
    }
  }

  if (action === "queue" && method === "DELETE") {
    const messageId = new URL(request.url).searchParams.get("id")
    if (messageId !== null) {
      if (!/^[A-Za-z0-9_-]{1,128}$/.test(messageId)) {
        return sendError(400, "INVALID_REQUEST", "Invalid queued message id", headers)
      }
      try {
        await agentRuns.mirrorQueueWithdraw(id, messageId)
      } catch (error: unknown) {
        if (error instanceof SidecarRequestError) {
          return sendError(error.status, error.code, error.message, headers)
        }
        throw error
      }
      if (!store.settleQueuedMessage(id, messageId, "withdrawn")) {
        return sendError(404, "QUEUED_MESSAGE_NOT_FOUND", "Queued message is not awaiting delivery", headers)
      }
      return sendJson(200, { withdrawn: 1 }, headers)
    }
    return sendJson(200, { withdrawn: store.withdrawAllQueuedMessages(id) }, headers)
  }

  if (action === "state" && method === "PUT") {
    const payload = await readJsonObject(request)
    const nextState = payload?.state
    if (!isValidSessionState(nextState)) {
      return sendError(400, "INVALID_REQUEST", "Invalid session state", headers)
    }
    if (session.state !== nextState && !store.transitionSession(id, nextState)) {
      return sendError(
        409,
        "SESSION_TRANSITION_CONFLICT",
        "Session transition conflicts with stored state",
        headers,
      )
    }
    return sendJson(200, store.session(id), headers)
  }

  if (action === "draft" && method === "PUT") {
    const payload = await readJsonObject(request)
    if (typeof payload?.draft !== "string") {
      return sendError(400, "INVALID_REQUEST", "A draft is required", headers)
    }
    store.saveDraft(id, payload.draft)
    return new Response(null, { status: 204, headers })
  }

  if (action === "checkpoints" && method === "GET") {
    return sendJson(200, store.checkpoints(id), headers)
  }

  if (action === "checkpoints" && method === "POST") {
    const payload = await readJsonObject(request)
    if (typeof payload?.runId !== "string") {
      return sendError(400, "INVALID_REQUEST", "A run ID is required", headers)
    }
    if (store.run(payload.runId)?.sessionId !== id) {
      return sendError(404, "RUN_NOT_FOUND", "Run not found", headers)
    }
    try {
      return sendJson(201, store.saveCheckpoint(payload.runId, payload.state), headers)
    } catch (error) {
      if (error instanceof Error && error.message === "Invalid checkpoint payload") {
        return sendError(422, "CHECKPOINT_INVALID", "Invalid checkpoint payload", headers)
      }
      throw error
    }
  }

  if (action === "events" && method === "GET") {
    return handleSessionEventsStream(request, id, headers, store)
  }

  return null
}

const handleRunRoutes = async (
  request: Request,
  url: URL,
  id: string | undefined,
  action: string | undefined,
  headers: Record<string, string>,
  store: LifecycleStore,
  agentRuns: AgentRunManager,
): Promise<Response | null> => {
  const { method } = request

  if (id === undefined) {
    if (method !== "GET") return null

    const limit = Number(url.searchParams.get("limit") ?? 100)
    const offset = Number(url.searchParams.get("offset") ?? 0)
    const isValidPagination =
      Number.isSafeInteger(limit) &&
      limit >= 1 &&
      limit <= 100 &&
      Number.isSafeInteger(offset) &&
      offset >= 0

    if (!isValidPagination) {
      return sendError(400, "INVALID_REQUEST", "Invalid pagination", headers)
    }
    return sendJson(200, store.runs(limit, offset), headers)
  }

  const run = store.run(id)
  if (!run) {
    return sendError(404, "RUN_NOT_FOUND", "Run not found", headers)
  }

  if (action === undefined && method === "GET") {
    return sendJson(200, run, headers)
  }

  if (action === "interrupt" && method === "POST") {
    if (run.status === "interrupted") {
      return sendJson(200, run, headers)
    }
    if (!agentRuns.interruptRun(id)) {
      return sendError(409, "RUN_NOT_INTERRUPTIBLE", "Run cannot be interrupted", headers)
    }
    return sendJson(200, store.run(id), headers)
  }

  if (action === "recover" && method === "POST") {
    const payload = await readJsonObject(request)
    if (
      !payload ||
      (payload.checkpointId !== undefined && typeof payload.checkpointId !== "string")
    ) {
      return sendError(400, "INVALID_REQUEST", "Invalid recovery request", headers)
    }
    if (run.status !== "interrupted") {
      return sendError(409, "RUN_NOT_INTERRUPTED", "Run is not interrupted", headers)
    }
    const checkpointId =
      typeof payload.checkpointId === "string" ? payload.checkpointId : undefined
    const outcome = store.recover(id, checkpointId)
    return sendJson(outcome.recovered ? 200 : 422, outcome, headers)
  }

  return null
}

const handleCheckpointRoutes = (
  request: Request,
  id: string | undefined,
  action: string | undefined,
  headers: Record<string, string>,
  store: LifecycleStore,
): Response | null => {
  if (id === undefined || action !== undefined) {
    return null
  }

  if (request.method === "GET") {
    const checkpoint = store.checkpoint(id)
    return checkpoint
      ? sendJson(200, checkpoint, headers)
      : sendError(404, "CHECKPOINT_NOT_FOUND", "Checkpoint unavailable", headers)
  }

  if (request.method === "DELETE") {
    return store.deleteCheckpoint(id)
      ? new Response(null, { status: 204, headers })
      : sendError(404, "CHECKPOINT_NOT_FOUND", "Checkpoint unavailable", headers)
  }

  return null
}

const handleApprovalRoutes = async (
  request: Request,
  id: string | undefined,
  action: string | undefined,
  headers: Record<string, string>,
  store: LifecycleStore,
  agentRuns: AgentRunManager,
  fingerprintKey: Uint8Array,
): Promise<Response | null> => {
  const { method } = request

  if (id === undefined && method === "POST") {
    const payload = await readJsonObject(request)
    if (!payload) {
      return sendError(400, "INVALID_REQUEST", "Invalid approval request", headers)
    }

    const { workspaceId, sessionId, runId, toolCallId, toolName, riskLevel, expiresAt, version } = payload
    const hasInvalidFields =
      typeof workspaceId !== "string" ||
      typeof sessionId !== "string" ||
      typeof runId !== "string" ||
      typeof toolCallId !== "string" ||
      typeof toolName !== "string" ||
      (riskLevel !== "low" && riskLevel !== "medium" && riskLevel !== "high") ||
      (expiresAt !== undefined &&
        (typeof expiresAt !== "number" ||
          !Number.isSafeInteger(expiresAt) ||
          expiresAt <= Date.now())) ||
      (version !== undefined &&
        (typeof version !== "number" || !Number.isSafeInteger(version) || version < 1)) ||
      "inputHash" in payload ||
      "sanitizedInput" in payload

    if (hasInvalidFields) {
      return sendError(400, "INVALID_REQUEST", "Invalid approval fields", headers)
    }

    const tool = agentRuns.toolRegistry.get(toolName)
    const parsed = tool?.parseInput(payload.arguments)
    if (!parsed?.ok) {
      return sendError(422, "APPROVAL_INVALID", "Invalid tool or tool arguments", headers)
    }

    if (
      store.run(runId)?.sessionId !== sessionId ||
      store.session(sessionId)?.workspaceId !== workspaceId
    ) {
      return sendError(404, "RUN_NOT_FOUND", "Approval context not found", headers)
    }

    const binding = {
      workspaceId, sessionId, runId, toolCallId, toolName,
      ...(version !== undefined ? { version } : {}),
    }
    const created = store.requestApproval(
      binding,
      parsed.value,
      fingerprintKey,
      riskLevel,
      expiresAt,
    )
    return sendJson(201, created, headers)
  }

  if (id !== undefined && method === "GET" && action === undefined) {
    const approval = store.approval(id)
    return approval
      ? sendJson(200, approval, headers)
      : sendError(404, "APPROVAL_NOT_FOUND", "Approval not found", headers)
  }

  if (id !== undefined && method === "POST" && action === "decisions") {
    const payload = await readJsonObject(request)
    const decision = payload?.decision
    const scope = payload?.scope
    if (decision !== "approved" && decision !== "denied" && decision !== "cancelled") {
      return sendError(400, "INVALID_REQUEST", "Invalid approval decision", headers)
    }
    if (scope !== undefined && scope !== "session" && scope !== "workspace") {
      return sendError(400, "INVALID_REQUEST", "Invalid approval scope", headers)
    }
    if (scope !== undefined && decision !== "approved") {
      return sendError(400, "INVALID_REQUEST", "Only an approval can be scoped", headers)
    }

    if (!store.approval(id)) {
      return sendError(404, "APPROVAL_NOT_FOUND", "Approval not found", headers)
    }

    try {
      const resolved = decision === "approved" && scope !== undefined
        ? store.approveScoped(id, scope, "local")
        : store.decideApproval(id, decision, "local")
      return sendJson(200, resolved, headers)
    } catch (error) {
      if (
        error instanceof Error &&
        error.message === "Approval decision conflicts with stored state"
      ) {
        return sendError(409, "APPROVAL_CONFLICT", "Approval is already resolved", headers)
      }
      throw error
    }
  }

  return null
}

export const handleLifecycleRoutes = async (
  request: Request,
  url: URL,
  headers: Record<string, string>,
  store: LifecycleStore,
  agentRuns: AgentRunManager,
  fingerprintKey: Uint8Array,
  rewindDeps?: SessionRewindDependencies,
): Promise<Response | null> => {
  const segments = url.pathname.split("/")
  const [, version, collection, id, action] = segments
  if (version !== "v1" || segments.length > 5) {
    return null
  }

  switch (collection) {
    case "sessions":
      return handleSessionRoutes(request, id, action, headers, store, agentRuns, rewindDeps)
    case "runs":
      return handleRunRoutes(request, url, id, action, headers, store, agentRuns)
    case "checkpoints":
      return handleCheckpointRoutes(request, id, action, headers, store)
    case "approvals":
      return handleApprovalRoutes(request, id, action, headers, store, agentRuns, fingerprintKey)
    default:
      return null
  }
}
