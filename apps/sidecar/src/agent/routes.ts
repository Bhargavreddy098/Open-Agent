import type { AgentRunManager } from "./runtime.ts"
import { sendError, sendJson } from "../http/respond.ts"
import { SidecarRequestError } from "../http/errors.ts"
import { resolveSidecarModel, type ModelResolverOptions } from "./model.ts"
import { parseAgentRunPayload, toAgentInitialInput } from "./request.ts"

export interface AgentRouteDependencies {
  readonly agentRunManager: AgentRunManager
  readonly resolverOptions: ModelResolverOptions
}

const CANCEL_RUN_PATTERN = /^\/v1\/agent\/runs\/([^/]+)\/cancel$/

const handleRunAgent = async (
  request: Request,
  corsHeaders: Record<string, string>,
  deps: AgentRouteDependencies,
): Promise<Response> => {
  let rawText: string
  try {
    rawText = await request.text()
  } catch (error) {
    const message = error instanceof Error ? error.message : "Failed to read request body"
    throw new SidecarRequestError(400, "INVALID_REQUEST", message, { cause: error })
  }

  const payload = parseAgentRunPayload(rawText)
  if (payload.tools !== undefined) {
    for (const toolName of payload.tools) {
      if (!deps.agentRunManager.toolRegistry.has(toolName)) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", `Unknown tool "${toolName}"`)
      }
    }
  }

  const model = await resolveSidecarModel(payload, deps.resolverOptions)
  const { messages, system } = toAgentInitialInput(payload)

  const { runId, stream } = deps.agentRunManager.startRun({
    model,
    messages,
    ...(payload.sessionId !== undefined ? { sessionId: payload.sessionId } : {}),
    ...(system !== undefined ? { system } : {}),
    ...(payload.maxTurns !== undefined ? { maxTurns: payload.maxTurns } : {}),
    ...(payload.maxDurationMs !== undefined ? { maxDurationMs: payload.maxDurationMs } : {}),
    ...(payload.tools !== undefined ? { tools: payload.tools } : {}),
    requestSignal: request.signal,
  })

  return new Response(stream, {
    status: 200,
    headers: {
      "Content-Type": "text/event-stream; charset=utf-8",
      "Cache-Control": "no-cache",
      "X-OpenAgent-Run-Id": runId,
      ...corsHeaders,
    },
  })
}

const handleCancelAgentRun = (
  rawRunId: string,
  corsHeaders: Record<string, string>,
  deps: AgentRouteDependencies,
): Response => {
  let runId: string
  try {
    runId = decodeURIComponent(rawRunId).trim()
  } catch (error) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "Invalid runId path parameter", {
      cause: error,
    })
  }

  if (runId.length === 0) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "runId must not be empty")
  }

  const result = deps.agentRunManager.cancelRun(runId)
  return sendJson(200, result, corsHeaders)
}

export const handleAgentRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: AgentRouteDependencies,
): Promise<Response | null> => {
  try {
    if (request.method === "POST" && url.pathname === "/v1/agent/run") {
      return await handleRunAgent(request, corsHeaders, deps)
    }

    const cancelMatch = CANCEL_RUN_PATTERN.exec(url.pathname)
    if (request.method === "POST" && cancelMatch?.[1] !== undefined) {
      return handleCancelAgentRun(cancelMatch[1], corsHeaders, deps)
    }

    return null
  } catch (error) {
    if (error instanceof SidecarRequestError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    const message = error instanceof Error ? error.message : "Unexpected agent route error"
    return sendError(500, "INTERNAL_ERROR", message, corsHeaders)
  }
}
