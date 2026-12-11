import type { AgentRunManager } from "./agent-runtime.ts"
import { formatSseFrame } from "./sse.ts"
import type { LifecycleStore } from "./lifecycle-store.ts"

const uuid = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i

async function body(request: Request): Promise<Record<string, unknown> | null> {
  try {
    const value: unknown = await request.json()
    return typeof value === "object" && value !== null && !Array.isArray(value)
      ? Object.fromEntries(Object.entries(value))
      : null
  } catch {
    return null
  }
}

export async function handleLifecycleRoutes(
  request: Request,
  url: URL,
  headers: Record<string, string>,
  store: LifecycleStore,
  agentRuns: AgentRunManager,
  fingerprintKey: Uint8Array,
): Promise<Response | null> {
  const json = (status: number, value: unknown): Response => Response.json(value, { status, headers })
  const fail = (status: number, code: string, message: string): Response => json(status, { error: { code, message } })
  const [, version, collection, id, action] = url.pathname.split("/")
  if (version !== "v1" || url.pathname.split("/").length > 5) return null
  const { method } = request
  if (collection === "sessions") {
    if (id === undefined && method === "GET") return json(200, store.sessions())
    if (id === undefined && method === "POST") {
      const payload = await body(request)
      if (typeof payload?.workspaceId !== "string" || payload.workspaceId.length === 0 || payload.workspaceId.length > 256) {
        return fail(400, "INVALID_REQUEST", "A workspace ID is required")
      }
      return json(201, store.createSession(payload.workspaceId))
    }
    if (id === undefined) return null
    const session = store.session(id)
    if (!session) return fail(404, "SESSION_NOT_FOUND", "Session not found")
    if (action === undefined && method === "GET") return json(200, { ...session, messages: store.messages(id) })
    if (action === undefined && method === "DELETE") {
      return store.deleteSession(id)
        ? new Response(null, { status: 204, headers })
        : fail(409, "SESSION_BUSY", "Session has unfinished runs")
    }
    if (action === "state" && method === "PUT") {
      const payload = await body(request)
      const state = payload?.state
      if (state !== "active" && state !== "paused" && state !== "interrupted" &&
        state !== "completed" && state !== "cancelled" && state !== "error") {
        return fail(400, "INVALID_REQUEST", "Invalid session state")
      }
      if (session.state !== state && !store.transitionSession(id, state)) {
        return fail(409, "SESSION_TRANSITION_CONFLICT", "Session transition conflicts with stored state")
      }
      return json(200, store.session(id))
    }
    if (action === "draft" && method === "PUT") {
      const payload = await body(request)
      if (typeof payload?.draft !== "string") return fail(400, "INVALID_REQUEST", "A draft is required")
      store.saveDraft(id, payload.draft)
      return new Response(null, { status: 204, headers })
    }
    if (action === "checkpoints" && method === "GET") return json(200, store.checkpoints(id))
    if (action === "checkpoints" && method === "POST") {
      const payload = await body(request)
      if (typeof payload?.runId !== "string") return fail(400, "INVALID_REQUEST", "A run ID is required")
      if (store.run(payload.runId)?.sessionId !== id) return fail(404, "RUN_NOT_FOUND", "Run not found")
      try {
        return json(201, store.saveCheckpoint(payload.runId, payload.state))
      } catch (error) {
        if (error instanceof Error && error.message === "Invalid checkpoint payload") {
          return fail(422, "CHECKPOINT_INVALID", "Invalid checkpoint payload")
        }
        throw error
      }
    }
    if (action === "events" && method === "GET") {
      const lastEventId = request.headers.get("Last-Event-ID")
      if (lastEventId !== null && !uuid.test(lastEventId)) return fail(400, "INVALID_CURSOR", "Invalid event ID")
      const position = lastEventId === null ? 0 : store.cursor(id, lastEventId)
      if (position === null) return fail(409, "CURSOR_UNAVAILABLE", "Event ID is unavailable for this session")
      let cursor = position
      let timer: ReturnType<typeof setTimeout> | undefined
      let wake: (() => void) | undefined
      let cancelled = false
      const stream = new ReadableStream<Uint8Array>({
        async pull(controller) {
          while (!cancelled && !request.signal.aborted && store.session(id)) {
            const next = store.events(id, cursor, 1)[0]
            if (next) {
              cursor = next.position
              controller.enqueue(formatSseFrame(next.type, next, next.eventId))
              return
            }
            await new Promise<void>(resolve => {
              wake = resolve
              timer = setTimeout(resolve, 200)
            })
          }
          if (!cancelled) controller.close()
        },
        cancel() {
          cancelled = true
          clearTimeout(timer)
          wake?.()
        },
      })
      return new Response(stream, { headers: { ...headers, "Content-Type": "text/event-stream", "Cache-Control": "no-cache" } })
    }
  }
  if (collection === "runs") {
    if (id === undefined && method === "GET") {
      const limit = Number(url.searchParams.get("limit") ?? 100)
      const offset = Number(url.searchParams.get("offset") ?? 0)
      if (!Number.isSafeInteger(limit) || limit < 1 || limit > 100 ||
        !Number.isSafeInteger(offset) || offset < 0) return fail(400, "INVALID_REQUEST", "Invalid pagination")
      return json(200, store.runs(limit, offset))
    }
    if (id === undefined) return null
    const run = store.run(id)
    if (!run) return fail(404, "RUN_NOT_FOUND", "Run not found")
    if (action === undefined && method === "GET") return json(200, run)
    if (action === "interrupt" && method === "POST") {
      if (run.status === "interrupted") return json(200, run)
      if (!agentRuns.interruptRun(id)) return fail(409, "RUN_NOT_INTERRUPTIBLE", "Run cannot be interrupted")
      return json(200, store.run(id))
    }
    if (action === "recover" && method === "POST") {
      const payload = await body(request)
      if (!payload || (payload.checkpointId !== undefined && typeof payload.checkpointId !== "string")) {
        return fail(400, "INVALID_REQUEST", "Invalid recovery request")
      }
      if (run.status !== "interrupted") return fail(409, "RUN_NOT_INTERRUPTED", "Run is not interrupted")
      const outcome = store.recover(id, typeof payload.checkpointId === "string" ? payload.checkpointId : undefined)
      return json(outcome.recovered ? 200 : 422, outcome)
    }
  }
  if (collection === "checkpoints" && id !== undefined && action === undefined) {
    if (method === "GET") {
      const checkpoint = store.checkpoint(id)
      return checkpoint ? json(200, checkpoint) : fail(404, "CHECKPOINT_NOT_FOUND", "Checkpoint unavailable")
    }
    if (method === "DELETE") {
      return store.deleteCheckpoint(id)
        ? new Response(null, { status: 204, headers })
        : fail(404, "CHECKPOINT_NOT_FOUND", "Checkpoint unavailable")
    }
  }
  if (collection === "approvals") {
    if (id === undefined && method === "POST") {
      const payload = await body(request)
      if (!payload) return fail(400, "INVALID_REQUEST", "Invalid approval request")
      const { workspaceId, sessionId, runId, toolCallId, toolName, riskLevel, expiresAt } = payload
      if (typeof workspaceId !== "string" || typeof sessionId !== "string" || typeof runId !== "string" ||
        typeof toolCallId !== "string" || typeof toolName !== "string" ||
        (riskLevel !== "low" && riskLevel !== "medium" && riskLevel !== "high") ||
        (expiresAt !== undefined && (typeof expiresAt !== "number" || !Number.isSafeInteger(expiresAt) || expiresAt <= Date.now())) ||
        "inputHash" in payload || "sanitizedInput" in payload) {
        return fail(400, "INVALID_REQUEST", "Invalid approval fields")
      }
      const tool = agentRuns.toolRegistry.get(toolName)
      const parsed = tool?.parseInput(payload.arguments)
      if (!parsed?.ok) return fail(422, "APPROVAL_INVALID", "Invalid tool or tool arguments")
      if (store.run(runId)?.sessionId !== sessionId || store.session(sessionId)?.workspaceId !== workspaceId) {
        return fail(404, "RUN_NOT_FOUND", "Approval context not found")
      }
      const binding = { workspaceId, sessionId, runId, toolCallId, toolName }
      return json(201, store.requestApproval(binding, parsed.value, fingerprintKey, riskLevel, expiresAt))
    }
    if (id !== undefined && method === "GET" && action === undefined) {
      const approval = store.approval(id)
      return approval ? json(200, approval) : fail(404, "APPROVAL_NOT_FOUND", "Approval not found")
    }
    if (id !== undefined && method === "POST" && action === "decisions") {
      const payload = await body(request)
      const decision = payload?.decision
      if (decision !== "approved" && decision !== "denied" && decision !== "cancelled") {
        return fail(400, "INVALID_REQUEST", "Invalid approval decision")
      }
      if (!store.approval(id)) return fail(404, "APPROVAL_NOT_FOUND", "Approval not found")
      try {
        return json(200, store.decideApproval(id, decision, "local"))
      } catch (error) {
        if (error instanceof Error && error.message === "Approval decision conflicts with stored state") {
          return fail(409, "APPROVAL_CONFLICT", "Approval is already resolved")
        }
        throw error
      }
    }
  }
  return null
}
