import { readJsonObject, sendError, sendJson } from "../http/respond.ts"
import { extractDocument } from "./extract.ts"

export interface DocumentRouteDependencies {
  readonly houndHome: string | undefined
  readonly env?: Readonly<Record<string, string | undefined>>
  readonly extract?: typeof extractDocument
}

export const handleDocumentRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: DocumentRouteDependencies,
): Promise<Response | null> => {
  if (url.pathname !== "/v1/documents/extract") {
    return null
  }
  if (request.method !== "POST") {
    return sendError(405, "METHOD_NOT_ALLOWED", "Use POST to extract a document", corsHeaders)
  }
  try {
    const body = await readJsonObject(request)
    if (body === null) {
      return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", corsHeaders)
    }
    const unknownKeys = Object.keys(body).filter((key) => key !== "path")
    if (unknownKeys.length > 0) {
      return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknownKeys[0]}`, corsHeaders)
    }
    const extract = deps.extract ?? extractDocument
    const result = await extract(
      body.path,
      { houndHome: deps.houndHome, signal: request.signal },
      deps.env ?? process.env,
    )
    if (!result.ok) {
      return sendError(result.error.status, result.error.code, result.error.message, corsHeaders)
    }
    return sendJson(200, result.document, corsHeaders)
  } catch {
    return sendError(500, "INTERNAL_ERROR", "Document extraction failed", corsHeaders)
  }
}
