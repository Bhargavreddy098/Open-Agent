import { readJsonObject, sendError, sendJson } from "../http/respond.ts"
import { SkillError, type SkillCatalog } from "./index.ts"

export interface SkillRouteDependencies {
  readonly catalog: SkillCatalog
}

const SKILL_CREATE_FIELDS = new Set(["name", "description", "body", "disableModelInvocation"])
const SKILL_UPDATE_FIELDS = new Set(["description", "body", "disableModelInvocation"])
const SKILL_TRUST_FIELDS = new Set(["name", "trusted"])

const rejectUnknown = (body: Record<string, unknown>, allowed: ReadonlySet<string>): string | null => {
  const unknown = Object.keys(body).find((key) => !allowed.has(key))
  return unknown === undefined ? null : unknown
}

const decodeSkillName = (raw: string): string => {
  try {
    return decodeURIComponent(raw)
  } catch {
    throw new SkillError(400, "INVALID_SKILL_NAME", "Skill name encoding is invalid")
  }
}

export const handleSkillRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: SkillRouteDependencies,
): Promise<Response | null> => {
  if (url.pathname !== "/v1/skills" && !url.pathname.startsWith("/v1/skills/")) {
    return null
  }
  const { catalog } = deps
  try {
    if (url.pathname === "/v1/skills") {
      if (request.method === "GET") {
        return sendJson(200, { skills: catalog.list() }, corsHeaders)
      }
      if (request.method === "POST") {
        const body = await readJsonObject(request)
        if (body === null) {
          return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", corsHeaders)
        }
        const unknown = rejectUnknown(body, SKILL_CREATE_FIELDS)
        if (unknown !== null) {
          return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`, corsHeaders)
        }
        const created = catalog.create({
          name: body.name as string,
          description: body.description as string,
          body: body.body as string,
          ...(body.disableModelInvocation !== undefined
            ? { disableModelInvocation: body.disableModelInvocation as boolean }
            : {}),
        })
        return sendJson(201, created, corsHeaders)
      }
      return sendError(405, "METHOD_NOT_ALLOWED", "Use GET or POST for skills", corsHeaders)
    }

    if (url.pathname === "/v1/skills/trust") {
      if (request.method !== "POST") {
        return sendError(405, "METHOD_NOT_ALLOWED", "Use POST for skill trust", corsHeaders)
      }
      const body = await readJsonObject(request)
      if (body === null) {
        return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", corsHeaders)
      }
      const unknown = rejectUnknown(body, SKILL_TRUST_FIELDS)
      if (unknown !== null) {
        return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`, corsHeaders)
      }
      const updated = catalog.setTrust(body.name as string, body.trusted as boolean)
      return sendJson(200, updated, corsHeaders)
    }

    const remainder = url.pathname.slice("/v1/skills/".length)
    if (remainder.length === 0 || remainder.includes("/")) {
      return sendError(404, "NOT_FOUND", "Skill route not found", corsHeaders)
    }
    const name = decodeSkillName(remainder)
    if (request.method === "PUT") {
      const body = await readJsonObject(request)
      if (body === null) {
        return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", corsHeaders)
      }
      const unknown = rejectUnknown(body, SKILL_UPDATE_FIELDS)
      if (unknown !== null) {
        return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`, corsHeaders)
      }
      if (Object.keys(body).length === 0) {
        return sendError(400, "INVALID_REQUEST", "At least one field is required", corsHeaders)
      }
      const updated = catalog.update(name, {
        ...(body.description !== undefined ? { description: body.description as string } : {}),
        ...(body.body !== undefined ? { body: body.body as string } : {}),
        ...(body.disableModelInvocation !== undefined
          ? { disableModelInvocation: body.disableModelInvocation as boolean }
          : {}),
      })
      return sendJson(200, updated, corsHeaders)
    }
    if (request.method === "DELETE") {
      catalog.remove(name)
      return new Response(null, { status: 204, headers: corsHeaders })
    }
    return sendError(405, "METHOD_NOT_ALLOWED", "Use PUT or DELETE for a skill", corsHeaders)
  } catch (error: unknown) {
    if (error instanceof SkillError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    throw error
  }
}
