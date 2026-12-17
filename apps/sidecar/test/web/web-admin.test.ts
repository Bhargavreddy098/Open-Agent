import { describe, expect, test } from "bun:test"
import { WebCapabilityError, type WebVersionInfo } from "../../src/web/index.ts"
import {
  checkHoundVersion,
  handleWebAdminRoutes,
  type WebAdminDependencies,
} from "../../src/web/admin.ts"

const corsHeaders = { "Access-Control-Allow-Origin": "*" }

const callAdmin = (
  method: string,
  path: string,
  body: string | undefined,
  deps: WebAdminDependencies,
): Promise<Response | null> =>
  handleWebAdminRoutes(
    new Request(`http://127.0.0.1${path}`, { method, body }),
    new URL(`http://127.0.0.1${path}`),
    corsHeaders,
    deps,
  )

const emptyDeps: WebAdminDependencies = {
  screenshotEnabled: false,
}

describe("web admin routes", () => {
  test("ignores non-admin paths", async () => {
    const response = await callAdmin("POST", "/v1/web/search", "{}", emptyDeps)
    expect(response).toBeNull()
  })

  test("screenshot is refused until the capability is enabled", async () => {
    const response = await callAdmin(
      "POST",
      "/v1/web/screenshot",
      JSON.stringify({ url: "https://example.com/" }),
      emptyDeps,
    )
    expect(response?.status).toBe(409)
    const body = (await response?.json()) as { error: { code: string } }
    expect(body.error.code).toBe("CAPABILITY_UNAVAILABLE")
  })

  test("screenshot validates its request before calling the provider", async () => {
    const deps: WebAdminDependencies = {
      screenshotEnabled: true,
      screenshotProvider: {
        screenshot: async () => {
          throw new Error("should not be called")
        },
      },
    }
    for (const invalid of [
      { url: "not a url" },
      { url: "ftp://example.com/" },
      { url: "https://example.com/", extra: true },
      { url: "https://example.com/", imageType: "gif" },
      { url: "https://example.com/", quality: 80 },
      { url: "https://example.com/", waitMs: 999999 },
    ]) {
      const response = await callAdmin(
        "POST",
        "/v1/web/screenshot",
        JSON.stringify(invalid),
        deps,
      )
      expect(response?.status, JSON.stringify(invalid)).toBe(400)
    }
  })

  test("screenshot returns the provider image", async () => {
    const deps: WebAdminDependencies = {
      screenshotEnabled: true,
      screenshotProvider: {
        screenshot: async () => ({
          url: "https://example.com/",
          mediaType: "image/png",
          base64: "iVBORw0KGgo=",
          bytes: 8,
        }),
      },
    }
    const response = await callAdmin(
      "POST",
      "/v1/web/screenshot",
      JSON.stringify({ url: "https://example.com/", fullPage: true }),
      deps,
    )
    expect(response?.status).toBe(200)
    const body = (await response?.json()) as Record<string, unknown>
    expect(body).toMatchObject({
      url: "https://example.com/",
      mediaType: "image/png",
      base64: "iVBORw0KGgo=",
      bytes: 8,
    })
  })

  test("screenshot maps provider errors to typed statuses", async () => {
    const deps: WebAdminDependencies = {
      screenshotEnabled: true,
      screenshotProvider: {
        screenshot: async () => {
          throw new WebCapabilityError("timeout", "The web request timed out.")
        },
      },
    }
    const response = await callAdmin(
      "POST",
      "/v1/web/screenshot",
      JSON.stringify({ url: "https://example.com/" }),
      deps,
    )
    expect(response?.status).toBe(504)
  })

  test("cache clear validates input and returns the provider result", async () => {
    const calls: Array<boolean> = []
    const deps: WebAdminDependencies = {
      screenshotEnabled: false,
      cacheProvider: {
        clearCache: async (request) => {
          calls.push(request.all)
          return { message: "Cleared all 4 cache entries.", purged: 4 }
        },
      },
    }
    const unknown = await callAdmin("POST", "/v1/web/cache/clear", '{"wipe":true}', deps)
    expect(unknown?.status).toBe(400)

    const wrongType = await callAdmin("POST", "/v1/web/cache/clear", '{"all":"yes"}', deps)
    expect(wrongType?.status).toBe(400)

    const cleared = await callAdmin("POST", "/v1/web/cache/clear", '{"all":true}', deps)
    expect(cleared?.status).toBe(200)
    expect(await cleared?.json()).toEqual({
      message: "Cleared all 4 cache entries.",
      purged: 4,
    })
    expect(calls).toEqual([true])

    const wrongMethod = await callAdmin("GET", "/v1/web/cache/clear", undefined, deps)
    expect(wrongMethod?.status).toBe(405)
  })

  test("version returns the injected check result and requires the guard", async () => {
    const info: WebVersionInfo = {
      installed: "12.4.1",
      latest: "12.4.1",
      upToDate: true,
      updateCommand: "bun run provision:hound -- --force",
    }
    const withoutGuard = await callAdmin("GET", "/v1/web/version", undefined, {
      screenshotEnabled: false,
      checkVersion: async () => info,
    })
    expect(withoutGuard?.status).toBe(409)

    const response = await callAdmin("GET", "/v1/web/version", undefined, {
      screenshotEnabled: false,
      egressProxyUrl: "http://127.0.0.1:9999",
      checkVersion: async () => info,
    })
    expect(response?.status).toBe(200)
    expect(await response?.json()).toEqual(info)

    const failing = await callAdmin("GET", "/v1/web/version", undefined, {
      screenshotEnabled: false,
      egressProxyUrl: "http://127.0.0.1:9999",
      checkVersion: async () => {
        throw new WebCapabilityError("provider_unavailable", "PyPI unreachable")
      },
    })
    expect(failing?.status).toBe(503)
  })

  test("version check fails closed when the proxy refuses the request", async () => {
    const controller = new AbortController()
    const result = await checkHoundVersion({
      egressProxyUrl: "http://127.0.0.1:1",
      signal: controller.signal,
    }).then(
      () => null,
      (error: unknown) => error,
    )
    expect(result).toBeInstanceOf(WebCapabilityError)
    expect((result as WebCapabilityError).code).toBe("provider_unavailable")
  })
})
