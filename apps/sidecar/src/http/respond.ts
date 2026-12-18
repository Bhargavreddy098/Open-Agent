export interface SidecarErrorResponse {
  readonly error: {
    readonly code: string
    readonly message: string
    readonly details?: unknown
  }
}

export const sendJson = (
  status: number,
  body: unknown,
  headers: Record<string, string>,
): Response => {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...headers,
    },
  })
}

export const sendError = (
  status: number,
  code: string,
  message: string,
  headers: Record<string, string>,
  details?: unknown,
): Response => {
  const payload: SidecarErrorResponse = {
    error: { code, message, ...(details !== undefined ? { details } : {}) },
  }
  return sendJson(status, payload, headers)
}

export const readJsonObject = async (
  request: Request,
): Promise<Record<string, unknown> | null> => {
  try {
    const raw: unknown = await request.json()
    if (typeof raw !== "object" || raw === null || Array.isArray(raw)) {
      return null
    }
    return Object.fromEntries(Object.entries(raw))
  } catch (err) {
    console.debug("Failed to parse JSON body:", err)
    return null
  }
}
