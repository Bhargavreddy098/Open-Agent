import { describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { AI } from "@openagent/ai"

import { createSidecarApp } from "../src/server.ts"

const token = "test-sidecar-session-token"

const managementEnv = {
  BIFROST_MANAGEMENT_URL: "http://localhost:8080",
  BIFROST_MANAGEMENT_USERNAME: "test-admin",
  BIFROST_MANAGEMENT_PASSWORD: "test-management-password",
}

const mockFetch = (async () =>
  Response.json({
    providers: [
      {
        name: "openai",
        status: "unknown",
        provider_status: "active",
        value: "private-test-secret",
      },
      {
        name: "tokenrouter",
        provider_status: "active",
      },
    ],
    total: 2,
  })) as unknown as typeof globalThis.fetch

const withApp = async (
  env: Readonly<Record<string, string | undefined>>,
  fetchImpl: typeof globalThis.fetch,
  run: (app: (request: Request) => Promise<Response>) => Promise<void>,
): Promise<void> => {
  const dataDir = mkdtempSync(join(tmpdir(), "openagent-catalog-"))
  const client = AI.make()

  try {
    const app = createSidecarApp({
      token,
      client,
      dataDir,
      resolverOptions: {
        env: { BIFROST_BASE_URL: "https://gateway.invalid/v1", BIFROST_VIRTUAL_KEY: "fixture-secret" },
      },
      gatewayManagementEnv: env,
      fetchImpl,
    })

    await run(app)
  } finally {
    try {
      await client.dispose()
    } finally {
      rmSync(dataDir, { recursive: true, force: true })
    }
  }
}

const catalogRequest = (authenticated = true): Request =>
  new Request("http://localhost/v1/providers/catalog", {
    headers: authenticated ? { Authorization: `Bearer ${token}` } : {},
  })

describe("Provider Catalog HTTP API", () => {
  test("returns built-in and configured custom providers", async () => {
    await withApp(managementEnv, mockFetch, async (app) => {
      const response = await app(catalogRequest())
      expect(response.status).toBe(200)

      const body = (await response.json()) as {
        providers: Array<{
          id: string
          displayName: string
          kind: string
          configured: boolean
        }>
      }

      expect(body.providers).toHaveLength(42)
      expect(body.providers.find((provider) => provider.id === "openai")).toEqual({
        id: "openai",
        displayName: "OpenAI",
        kind: "builtin",
        configured: true,
      })
      expect(body.providers.find((provider) => provider.id === "tokenrouter")).toMatchObject({
        kind: "custom",
        configured: true,
      })
      expect(body.providers.find((provider) => provider.id === "gemini")).toMatchObject({
        configured: false,
      })
      expect(JSON.stringify(body)).not.toContain("private-test-secret")
      expect(JSON.stringify(body)).not.toContain("test-management-password")
    })
  })

  test("rejects unauthenticated catalog requests", async () => {
    let calls = 0
    const fetchImpl = (async () => {
      calls++
      return Response.json({})
    }) as unknown as typeof globalThis.fetch

    await withApp(managementEnv, fetchImpl, async (app) => {
      const response = await app(catalogRequest(false))
      expect(response.status).toBe(401)
      expect(calls).toBe(0)
    })
  })

  test("rejects forbidden browser origins", async () => {
    await withApp(managementEnv, mockFetch, async (app) => {
      const response = await app(new Request("http://localhost/v1/providers/catalog", {
        headers: {
          Authorization: `Bearer ${token}`,
          Origin: "https://untrusted.example.com",
        },
      }))
      expect(response.status).toBe(403)
    })
  })

  test("reports missing management configuration", async () => {
    await withApp({}, mockFetch, async (app) => {
      const response = await app(catalogRequest())
      expect(response.status).toBe(503)
      expect(await response.json()).toMatchObject({
        error: { code: "GATEWAY_NOT_CONFIGURED" },
      })
    })
  })

  test("does not leak management API failures", async () => {
    const fetchImpl = (async () =>
      new Response("private-error-details", { status: 401 })) as unknown as typeof globalThis.fetch

    await withApp(managementEnv, fetchImpl, async (app) => {
      const response = await app(catalogRequest())
      expect(response.status).toBe(502)
      const body = await response.json()
      expect(body).toMatchObject({
        error: { code: "GATEWAY_UNAVAILABLE" },
      })
      expect(JSON.stringify(body)).not.toContain("private-error-details")
    })
  })

  test("preserves the existing provider endpoint", async () => {
    await withApp({}, mockFetch, async (app) => {
      const response = await app(new Request("http://localhost/v1/providers", {
        headers: { Authorization: `Bearer ${token}` },
      }))
      expect(response.status).toBe(200)
      expect(await response.json()).toMatchObject({
        providers: expect.any(Array),
      })
    })
  })
})
