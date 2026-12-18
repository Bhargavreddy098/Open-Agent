//! Isolated localhost Web Preview origin.
//!
//! Tickets bind a random origin to one loopback port for a bounded time.
//! The proxy strips sidecar credentials and cookies, allows only GET/HEAD,
//! and refuses redirects that leave the selected localhost port.

import { randomBytes } from "node:crypto"

const TICKET_PATTERN = /^[a-f0-9]{32}$/
const PREVIEW_PREFIX = "/__preview/"
const DEFAULT_TTL_MS = 10 * 60_000
const MAX_TTL_MS = 60 * 60_000
const MAX_RESPONSE_BYTES = 16 * 1024 * 1024
const MIN_PORT = 1024
const MAX_PORT = 65535

export type PreviewViewport = "desktop" | "mobile"

export interface PreviewTicket {
  readonly ticket: string
  readonly port: number
  readonly viewport: PreviewViewport
  readonly expiresAt: number
  readonly url: string
}

export interface PreviewOrigin {
  readonly origin: string
  issueTicket(port: number, viewport?: PreviewViewport): PreviewTicket
  close(): void
}

export class PreviewError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "PreviewError"
    this.status = status
    this.code = code
  }
}

export interface PreviewOriginOptions {
  readonly ttlMs?: number
  readonly forbiddenPorts?: () => ReadonlyArray<number>
  readonly fetchImpl?: typeof fetch
}

interface TicketRecord {
  readonly port: number
  readonly viewport: PreviewViewport
  readonly expiresAt: number
}

const jsonError = (status: number, code: string): Response =>
  new Response(JSON.stringify({ error: { code, message: code } }), {
    status,
    headers: {
      "Content-Type": "application/json",
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
      "Referrer-Policy": "no-referrer",
    },
  })

export const createPreviewOrigin = (options: PreviewOriginOptions = {}): PreviewOrigin => {
  const ttlMs = Math.min(MAX_TTL_MS, Math.max(1_000, Math.trunc(options.ttlMs ?? DEFAULT_TTL_MS)))
  const fetchImpl = options.fetchImpl ?? globalThis.fetch
  const tickets = new Map<string, TicketRecord>()
  let origin = ""

  const prune = (now: number): void => {
    for (const [key, record] of tickets.entries()) {
      if (record.expiresAt <= now) tickets.delete(key)
    }
  }

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(request: Request): Promise<Response> {
      const url = new URL(request.url)
      if (request.method !== "GET" && request.method !== "HEAD") {
        return jsonError(405, "PREVIEW_METHOD_NOT_ALLOWED")
      }
      if (!url.pathname.startsWith(PREVIEW_PREFIX)) {
        return jsonError(404, "PREVIEW_TICKET_INVALID")
      }
      const rest = url.pathname.slice(PREVIEW_PREFIX.length)
      const slash = rest.indexOf("/")
      const token = slash < 0 ? rest : rest.slice(0, slash)
      const targetPath = slash < 0 ? "/" : `/${rest.slice(slash + 1)}`
      if (!TICKET_PATTERN.test(token)) {
        return jsonError(404, "PREVIEW_TICKET_INVALID")
      }
      const now = Date.now()
      const record = tickets.get(token)
      if (record === undefined) {
        return jsonError(404, "PREVIEW_TICKET_INVALID")
      }
      if (record.expiresAt <= now) {
        tickets.delete(token)
        return jsonError(410, "PREVIEW_TICKET_EXPIRED")
      }
      prune(now)

      const target = new URL(`http://127.0.0.1:${record.port}${targetPath}${url.search}`)
      const forwarded = new Headers()
      for (const name of ["accept", "accept-language", "if-none-match", "if-modified-since", "range", "user-agent"]) {
        const value = request.headers.get(name)
        if (value !== null && value.length <= 2048) forwarded.set(name, value)
      }
      let upstream: Response
      try {
        upstream = await fetchImpl(target, {
          method: request.method,
          headers: forwarded,
          redirect: "manual",
          signal: request.signal,
        })
      } catch {
        return jsonError(502, "PREVIEW_UPSTREAM_FAILED")
      }

      if (upstream.status >= 300 && upstream.status < 400) {
        const location = upstream.headers.get("location")
        if (location !== null) {
          let resolved: URL
          try {
            resolved = new URL(location, target)
          } catch {
            return jsonError(502, "PREVIEW_UNSAFE_REDIRECT")
          }
          if (resolved.protocol !== "http:" || resolved.hostname !== "127.0.0.1" || resolved.port !== String(record.port)) {
            return jsonError(502, "PREVIEW_UNSAFE_REDIRECT")
          }
          const headers = new Headers({
            Location: `${PREVIEW_PREFIX}${token}${resolved.pathname}${resolved.search}`,
            "Cache-Control": "no-store",
            "X-Content-Type-Options": "nosniff",
            "Referrer-Policy": "no-referrer",
          })
          return new Response(null, { status: upstream.status, headers })
        }
      }

      const declaredLength = Number(upstream.headers.get("content-length") ?? "0")
      if (Number.isFinite(declaredLength) && declaredLength > MAX_RESPONSE_BYTES) {
        return jsonError(502, "PREVIEW_RESPONSE_TOO_LARGE")
      }
      const body = request.method === "HEAD" ? null : await upstream.arrayBuffer()
      if (body !== null && body.byteLength > MAX_RESPONSE_BYTES) {
        return jsonError(502, "PREVIEW_RESPONSE_TOO_LARGE")
      }
      const headers = new Headers()
      for (const [name, value] of upstream.headers.entries()) {
        const lower = name.toLowerCase()
        if (lower === "set-cookie" || lower === "clear-site-data" || lower === "content-security-policy" ||
          lower === "content-security-policy-report-only" || lower === "x-frame-options" ||
          lower === "strict-transport-security" || lower === "location" || lower === "content-length") {
          continue
        }
        headers.set(name, value)
      }
      headers.set("Cache-Control", "no-store")
      headers.set("X-Content-Type-Options", "nosniff")
      headers.set("Referrer-Policy", "no-referrer")
      headers.set(
        "Content-Security-Policy",
        "default-src 'self' http://127.0.0.1:* ws://127.0.0.1:* data: blob: 'unsafe-inline' 'unsafe-eval'; connect-src 'self' http://127.0.0.1:* ws://127.0.0.1:*; frame-ancestors 'self'; base-uri 'self'",
      )
      return new Response(body, {
        status: upstream.status,
        statusText: upstream.statusText,
        headers,
      })
    },
  })

  origin = `http://127.0.0.1:${server.port}`

  return {
    origin,
    issueTicket: (port, viewport = "desktop") => {
      if (!Number.isSafeInteger(port) || port < MIN_PORT || port > MAX_PORT) {
        throw new PreviewError(400, "PREVIEW_INVALID_PORT", `Preview port must be ${MIN_PORT}..${MAX_PORT}`)
      }
      if (viewport !== "desktop" && viewport !== "mobile") {
        throw new PreviewError(400, "INVALID_REQUEST", "viewport must be desktop or mobile")
      }
      const forbidden = options.forbiddenPorts?.() ?? []
      if (port === server.port || forbidden.includes(port)) {
        throw new PreviewError(400, "PREVIEW_PORT_FORBIDDEN", "Preview port is reserved by the sidecar")
      }
      const now = Date.now()
      prune(now)
      const ticket = randomBytes(16).toString("hex")
      const expiresAt = now + ttlMs
      tickets.set(ticket, { port, viewport, expiresAt })
      return {
        ticket,
        port,
        viewport,
        expiresAt,
        url: `${origin}${PREVIEW_PREFIX}${ticket}/`,
      }
    },
    close: () => {
      tickets.clear()
      server.stop(true)
    },
  }
}
