import { sendError, sendJson } from "../http/respond.ts"
import type { LifecycleStore } from "../sessions/store.ts"
import type { DoctorService } from "./doctor.ts"
import {
  buildDiagnosticsReport,
  computeUsageStats,
  exportSession,
  type SessionExportFormat,
} from "./report.ts"

export interface ReportsRouteDependencies {
  readonly lifecycle: LifecycleStore
  readonly startedAt: number
  readonly getPort?: () => number
  readonly doctor?: DoctorService
}

export const handleReportsRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: ReportsRouteDependencies,
): Promise<Response | null> => {
  if (request.method === "GET" && url.pathname === "/v1/stats/usage") {
    return sendJson(200, computeUsageStats(deps.lifecycle), corsHeaders)
  }
  if (url.pathname === "/v1/doctor") {
    if (request.method !== "GET") {
      return sendError(405, "METHOD_NOT_ALLOWED", "Use GET for service doctor", corsHeaders)
    }
    if (deps.doctor === undefined) {
      return sendError(503, "DOCTOR_UNAVAILABLE", "Service doctor is not configured", corsHeaders)
    }
    return sendJson(200, await deps.doctor.report(), corsHeaders)
  }
  if (request.method === "GET" && url.pathname === "/v1/diagnostics") {
    const uptimeMs = Math.max(0, Date.now() - deps.startedAt)
    return sendJson(200, buildDiagnosticsReport({
      store: deps.lifecycle,
      port: deps.getPort?.() ?? 0,
      uptimeMs,
    }), corsHeaders)
  }
  if (request.method === "GET" && url.pathname.startsWith("/v1/sessions/") && url.pathname.endsWith("/export")) {
    const remainder = url.pathname.slice("/v1/sessions/".length, -"/export".length)
    if (remainder.length === 0 || remainder.includes("/")) {
      return sendError(404, "NOT_FOUND", "Session not found", corsHeaders)
    }
    const formatRaw = url.searchParams.get("format") ?? "markdown"
    if (formatRaw !== "markdown" && formatRaw !== "html") {
      return sendError(400, "INVALID_REQUEST", "format must be markdown or html", corsHeaders)
    }
    const result = exportSession(deps.lifecycle, remainder, formatRaw as SessionExportFormat)
    if (result === null) {
      return sendError(404, "NOT_FOUND", "Session not found", corsHeaders)
    }
    return sendJson(200, result, corsHeaders)
  }
  return null
}
