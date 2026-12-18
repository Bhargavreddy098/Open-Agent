import type { AgentRunManager } from "../agent/runtime.ts"
import { readJsonObject, sendError, sendJson } from "../http/respond.ts"
import type { LifecycleStore } from "./store.ts"
import { formatSseFrame } from "../http/sse.ts"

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

const handleSessionRoutes = async (
  request: Request,
  id: string | undefined,
  action: string | undefined,
  headers: Record<string, string>,
  store: LifecycleStore,
): Promise<Response | null> => {
  const { method } = request

  if (id === undefined) {
    if (method === "GET") {
      return sendJson(200, store.sessions(), headers)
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

  if (action === undefined && method === "DELETE") {
    return store.deleteSession(id)
      ? new Response(null, { status: 204, headers })
      : sendError(409, "SESSION_BUSY", "Session has unfinished runs", headers)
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
): Promise<Response | null> => {
  const segments = url.pathname.split("/")
  const [, version, collection, id, action] = segments
  if (version !== "v1" || segments.length > 5) {
    return null
  }

  switch (collection) {
    case "sessions":
      return handleSessionRoutes(request, id, action, headers, store)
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
