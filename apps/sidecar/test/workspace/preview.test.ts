import { afterEach, describe, expect, test } from "bun:test"
import { createSidecarApp } from "../../src/server.ts"
import { PreviewError, createPreviewOrigin, type PreviewOrigin } from "../../src/workspace/preview.ts"

const cleanup: Array<() => void> = []

afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const token = "p".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }

const startTarget = (): { port: number; server: ReturnType<typeof Bun.serve> } => {
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    fetch(request) {
      const url = new URL(request.url)
      if (url.pathname === "/redirect-same") {
        return new Response(null, { status: 302, headers: { Location: "/landing?x=1" } })
      }
      if (url.pathname === "/redirect-external") {
        return new Response(null, { status: 302, headers: { Location: "https://example.com/phish" } })
      }
      if (url.pathname === "/cookie") {
        return new Response("cookie page", {
          status: 200,
          headers: { "Set-Cookie": "sidecar=assertBudget(raw.thresholdTokens,, HttpOnly", "Content-Type": "text/plain" },
        })
      }
      return Response.json({
        path: url.pathname,
        search: url.search,
        method: request.method,
        authorization: request.headers.get("authorization"),
        cookie: request.headers.get("cookie"),
        origin: request.headers.get("origin"),
        referer: request.headers.get("referer"),
        accept: request.headers.get("accept"),
      })
    },
  })
  cleanup.push(() => server.stop(true))
  return { port: server.port ?? 0, server }
}

const createAppWithPreview = (preview: PreviewOrigin, forbiddenPort?: number) => {
  return createSidecarApp({
    token,
    preview,
    ...(forbiddenPort === undefined ? {} : { authorizeGit: () => false }),
  })
}

describe("6.6 isolated preview origin", () => {
  test("issues tickets, proxies requests without sidecar credentials and strips sensitive response headers", async () => {
    const target = startTarget()
    const preview = createPreviewOrigin()
    cleanup.push(() => preview.close())
    const app = createAppWithPreview(preview)
    const issued = await app(new Request("http://127.0.0.1/v1/preview/tickets", {
      method: "POST",
      headers,
      body: JSON.stringify({ port: target.port, viewport: "mobile" }),
    }))
    expect(issued.status).toBe(201)
    const ticket = await issued.json() as { url: string; ticket: string; port: number; viewport: string; expiresAt: number }
    expect(ticket.port).toBe(target.port)
    expect(ticket.viewport).toBe("mobile")
    expect(ticket.url.startsWith(preview.origin)).toBe(true)
    expect(ticket.url).toContain("/__preview/")
    expect(ticket.url).not.toContain(token)
    expect(ticket.expiresAt).toBeGreaterThan(Date.now())

    const proxied = await fetch(`${ticket.url}assets/app.js?q=1`, {
      headers: {
        Authorization: `Bearer ${token}`,
        Cookie: "sidecar=assertBudget(raw.thresholdTokens,",
        Origin: "http://127.0.0.1:1",
        Referer: "http://127.0.0.1:1/secret",
        Accept: "application/json",
      },
    })
    expect(proxied.status).toBe(200)
    const echo = await proxied.json() as Record<string, unknown>
    expect(echo).toMatchObject({
      path: "/assets/app.js",
      search: "?q=1",
      method: "GET",
      authorization: null,
      cookie: null,
      origin: null,
      referer: null,
      accept: "application/json",
    })
    expect(proxied.headers.get("x-content-type-options")).toBe("nosniff")
    expect(proxied.headers.get("referrer-policy")).toBe("no-referrer")
    expect(proxied.headers.get("content-security-policy")).toContain("frame-ancestors 'self'")

    const cookiePage = await fetch(`${ticket.url}cookie`)
    expect(cookiePage.status).toBe(200)
    expect(cookiePage.headers.get("set-cookie")).toBeNull()

    const post = await fetch(ticket.url, { method: "POST", body: "no" })
    expect(post.status).toBe(405)
    expect(await post.json()).toMatchObject({ error: { code: "PREVIEW_METHOD_NOT_ALLOWED" } })
    const missing = await fetch(`${preview.origin}/__preview/00000000000000000000000000000000/`)
    expect(missing.status).toBe(404)
    expect(await missing.json()).toMatchObject({ error: { code: "PREVIEW_TICKET_INVALID" } })
  })

  test("rewrites same-origin redirects and rejects external redirects", async () => {
    const target = startTarget()
    const preview = createPreviewOrigin()
    cleanup.push(() => preview.close())
    const ticket = preview.issueTicket(target.port)
    const same = await fetch(`${ticket.url}redirect-same`, { redirect: "manual" })
    expect(same.status).toBe(302)
    expect(same.headers.get("location")).toBe(`/__preview/${ticket.ticket}/landing?x=1`)
    const external = await fetch(`${ticket.url}redirect-external`, { redirect: "manual" })
    expect(external.status).toBe(502)
    expect(await external.json()).toMatchObject({ error: { code: "PREVIEW_UNSAFE_REDIRECT" } })
  })

  test("validates ticket ports, reserves sidecar ports and expires tickets", async () => {
    const preview = createPreviewOrigin({ ttlMs: 1000, forbiddenPorts: () => [4321] })
    cleanup.push(() => preview.close())
    const app = createSidecarApp({ token, preview })
    const badPort = await app(new Request("http://127.0.0.1/v1/preview/tickets", {
      method: "POST", headers, body: JSON.stringify({ port: 80 }),
    }))
    expect(badPort.status).toBe(400)
    expect(await badPort.json()).toMatchObject({ error: { code: "PREVIEW_INVALID_PORT" } })
    const forbidden = await app(new Request("http://127.0.0.1/v1/preview/tickets", {
      method: "POST", headers, body: JSON.stringify({ port: 4321 }),
    }))
    expect(forbidden.status).toBe(400)
    expect(await forbidden.json()).toMatchObject({ error: { code: "PREVIEW_PORT_FORBIDDEN" } })
    const badViewport = await app(new Request("http://127.0.0.1/v1/preview/tickets", {
      method: "POST", headers, body: JSON.stringify({ port: 4322, viewport: "tablet" }),
    }))
    expect(badViewport.status).toBe(400)
    const missingPreview = createSidecarApp({ token })
    const unavailable = await missingPreview(new Request("http://127.0.0.1/v1/preview/tickets", {
      method: "POST", headers, body: JSON.stringify({ port: 4322 }),
    }))
    expect(unavailable.status).toBe(503)
    expect(await unavailable.json()).toMatchObject({ error: { code: "PREVIEW_UNAVAILABLE" } })

    const ticket = preview.issueTicket(4322)
    await new Promise((resolve) => setTimeout(resolve, 1100))
    const expired = await fetch(`${ticket.url}`)
    expect(expired.status).toBe(410)
    expect(await expired.json()).toMatchObject({ error: { code: "PREVIEW_TICKET_EXPIRED" } })
    expect(() => preview.issueTicket(0)).toThrow(PreviewError)
  })
})
