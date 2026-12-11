import type { AgentRunManager } from "./agent-runtime.ts"
import {
  SidecarRequestError,
  resolveSidecarModel,
  type ModelResolverOptions,
} from "./model-resolver.ts"
import type { SidecarErrorResponse } from "./server.ts"
import { parseAgentRunPayload, toAgentInitialInput } from "./validation.ts"

export interface AgentRouteDependencies {
  readonly agentRunManager: AgentRunManager
  readonly resolverOptions: ModelResolverOptions
}

const jsonResponse = (
  status: number,
  body: unknown,
  corsHeaders: Record<string, string>,
): Response =>
  new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...corsHeaders,
    },
  })

const jsonError = (
  status: number,
  code: string,
  message: string,
  corsHeaders: Record<string, string>,
): Response => {
  const payload: SidecarErrorResponse = { error: { code, message } }
  return jsonResponse(status, payload, corsHeaders)
}

const CANCEL_RUN_PATTERN = /^\/v1\/agent\/runs\/([^/]+)\/cancel$/

/**
 * Handles Feature 006 sidecar-owned agent runtime HTTP/SSE routes under existing auth & origin middleware.
 */
export const handleAgentRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: AgentRouteDependencies,
): Promise<Response | null> => {
  try {
    if (request.method === "POST" && url.pathname === "/v1/agent/run") {
      let rawText: string
      try {
        rawText = await request.text()
      } catch (error: unknown) {
        const message =
          error instanceof Error ? error.message : "Failed to read request body"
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

      const model = await resolveSidecarModel(
        {
          ...(payload.provider !== undefined ? { provider: payload.provider } : {}),
          ...(payload.model !== undefined ? { model: payload.model } : {}),
          ...(payload.baseURL !== undefined ? { baseURL: payload.baseURL } : {}),
        },
        deps.resolverOptions,
      )

      const { messages, system } = toAgentInitialInput(payload)
      const { runId, stream } = deps.agentRunManager.startRun({
        model,
        messages,
        ...(payload.sessionId === undefined ? {} : { sessionId: payload.sessionId }),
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

    const cancelMatch = CANCEL_RUN_PATTERN.exec(url.pathname)
    if (request.method === "POST" && cancelMatch?.[1] !== undefined) {
      let runId: string
      try {
        runId = decodeURIComponent(cancelMatch[1]).trim()
      } catch (error: unknown) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "Invalid runId path parameter", {
          cause: error,
        })
      }
      if (runId.length === 0) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "runId must not be empty")
      }
      const result = deps.agentRunManager.cancelRun(runId)
      return jsonResponse(200, result, corsHeaders)
    }

    return null
  } catch (error: unknown) {
    if (error instanceof SidecarRequestError) {
      return jsonError(error.status, error.code, error.message, corsHeaders)
    }
    const message = error instanceof Error ? error.message : "Unexpected agent route error"
    return jsonError(500, "INTERNAL_ERROR", message, corsHeaders)
  }
}
