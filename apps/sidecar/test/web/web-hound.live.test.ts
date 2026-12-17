import { describe, expect, test } from "bun:test"
import { createServer, createConnection } from "node:net"
import { readFileSync, existsSync } from "node:fs"
import { join } from "node:path"
import { Secret } from "@openagent/ai"
import {
  BifrostManagementClient,
  BifrostMcpError,
  HOUND_MCP_ALLOWED_TOOLS,
  HOUND_VIRTUAL_KEY_NAME,
} from "../../src/gateway/bifrost/index.ts"
import { startEgressGuard } from "../../src/gateway/egress-guard.ts"
import {
  WebCapabilityError,
  createHoundBifrostProvider,
  registerHoundMcp,
} from "../../src/web/index.ts"

const liveEnabled =
  process.env.OPENAGENT_RUN_HOUND_LIVE_TESTS === "1" &&
  process.env.OPENAGENT_HOUND_HOME !== undefined &&
  process.env.BIFROST_MANAGEMENT_URL !== undefined &&
  process.env.BIFROST_MANAGEMENT_USERNAME !== undefined &&
  process.env.BIFROST_MANAGEMENT_PASSWORD !== undefined

const reservePort = (): Promise<number> =>
  new Promise((resolve, reject) => {
    const server = createServer()
    server.once("error", reject)
    server.listen(0, "127.0.0.1", () => {
      const address = server.address()
      if (address === null || typeof address === "string") {
        server.close()
        reject(new Error("Unable to reserve a port"))
        return
      }
      const port = address.port
      server.close(() => resolve(port))
    })
  })

const waitForPort = async (port: number, timeoutMs: number): Promise<void> => {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    const ready = await new Promise<boolean>((resolve) => {
      const socket = createConnection({ host: "127.0.0.1", port })
      socket.setTimeout(400)
      socket.once("connect", () => {
        socket.destroy()
        resolve(true)
      })
      socket.once("error", () => resolve(false))
      socket.once("timeout", () => {
        socket.destroy()
        resolve(false)
      })
    })
    if (ready) return
    await Bun.sleep(100)
  }
  throw new Error(`Hound did not listen on 127.0.0.1:${port}`)
}

const minimalHoundEnv = (home: string): Record<string, string> => {
  const env: Record<string, string> = {
    HOME: home,
    USERPROFILE: home,
    TEMP: home,
    TMP: home,
    PYTHONNOUSERSITE: "1",
    PYTHONIOENCODING: "utf-8",
    PYTHONUTF8: "1",
    PYTHONDONTWRITEBYTECODE: "1",
  }
  for (const key of ["SYSTEMROOT", "SystemRoot", "WINDIR", "ComSpec", "PATHEXT"]) {
    const value = process.env[key]
    if (value !== undefined) env[key] = value
  }
  return env
}

describe("Hound MCP live integration (opt-in)", () => {
  test.skipIf(!liveEnabled)(
    "runs search and fetched HTTP content through real Bifrost, exposing only allowlisted tools",
    async () => {
      const home = process.env.OPENAGENT_HOUND_HOME as string
      const manifestPath = join(home, "manifest.json")
      if (!existsSync(manifestPath)) {
        throw new Error(`Missing manifest at ${manifestPath}`)
      }
      const manifest = JSON.parse(readFileSync(manifestPath, "utf8")) as {
        pythonExecutable: string
      }
      const pythonPath = join(home, ...manifest.pythonExecutable.split("/"))
      const port = await reservePort()
      const houndProcess = Bun.spawn(
        [
          pythonPath,
          "-m",
          "master_fetch",
          "--http",
          "--host",
          "127.0.0.1",
          "--port",
          String(port),
        ],
        {
          cwd: home,
          env: minimalHoundEnv(home),
          stdout: "ignore",
          stderr: "pipe",
        },
      )
      const guard = await startEgressGuard()
      try {
        await waitForPort(port, 20_000)
        const management = new BifrostManagementClient({
          baseURL: process.env.BIFROST_MANAGEMENT_URL as string,
          username: process.env.BIFROST_MANAGEMENT_USERNAME as string,
          password: Secret.make(process.env.BIFROST_MANAGEMENT_PASSWORD as string),
        })
        const registered = await registerHoundMcp({
          management,
          gatewayUrl: `http://host.docker.internal:${port}/mcp`,
        })
        expect(registered.searchToolName).toBe("hound-mcp_smart_search")
        expect(registered.fetchToolName).toBe("hound-mcp_smart_fetch")

        const clients = await management.listMcpClients("hound")
        const houndClient = clients.find((client) => client.name === "hound")
        expect(houndClient?.toolsToExecute).toEqual([...HOUND_MCP_ALLOWED_TOOLS])
        expect(houndClient?.tools).toContain("mcp_smart_search")
        expect(houndClient?.tools).toContain("mcp_smart_fetch")

        const keys = await management.listVirtualKeys(HOUND_VIRTUAL_KEY_NAME)
        expect(keys.some((key) => key.name === HOUND_VIRTUAL_KEY_NAME)).toBe(true)

        const provider = createHoundBifrostProvider({
          management,
          virtualKey: registered.virtualKey,
          searchToolName: registered.searchToolName,
          fetchToolName: registered.fetchToolName,
          crawlToolName: registered.crawlToolName,
          egressProxyUrl: guard.proxyUrl("127.0.0.1"),
        })

        const allowedToolNames = new Set<string>([...HOUND_MCP_ALLOWED_TOOLS])
        for (const hiddenTool of ["mcp_screenshot", "cache_clear", "version"]) {
          expect(allowedToolNames.has(hiddenTool)).toBe(false)
          const blockedTool = await management
            .executeMcpTool(
              {
                id: `live_blocked_${hiddenTool}`,
                name: `hound-${hiddenTool}`,
                argumentsJson: JSON.stringify({ url: "https://example.com" }),
              },
              {
                virtualKey: registered.virtualKey,
                signal: new AbortController().signal,
                timeoutMs: 5000,
                maxResponseBytes: 100_000,
              },
            )
            .then(
              () => null,
              (error: unknown) => error,
            )
          expect(blockedTool).toBeInstanceOf(BifrostMcpError)
          expect((blockedTool as BifrostMcpError).code).toBe("http_error")
          expect((blockedTool as BifrostMcpError).httpStatus).toBe(403)
        }

        const controller = new AbortController()
        const fetched = await provider.fetch(
          { url: "https://example.com/", maxCharacters: 2000 },
          { signal: controller.signal, callId: "live_fetch_1" },
        )
        if (!("content" in fetched)) {
          throw new Error("single URL fetch returned a bulk response")
        }
        expect(fetched.url).toBe("https://example.com/")
        expect(fetched.title).toBe("Example Domain")
        expect(fetched.content).toContain("documentation examples")
        expect(fetched.truncated).toBe(false)

        const crawlBlocked = await provider
          .crawl(
            {
              url: "https://localtest.me/",
              maxPages: 2,
              maxDepth: 1,
              maxTotalCharacters: 4000,
            },
            { signal: controller.signal, callId: "live_crawl_blocked" },
          )
          .then(
            () => null,
            (error: unknown) => error,
          )
        expect(crawlBlocked === null || crawlBlocked instanceof WebCapabilityError).toBe(true)

        const crawled = await provider.crawl(
          {
            url: "https://example.com/",
            maxPages: 2,
            maxDepth: 1,
            maxTotalCharacters: 4000,
            discoverOnly: true,
          },
          { signal: controller.signal, callId: "live_crawl_1" },
        )
        expect(crawled.startUrl.startsWith("https://example.com")).toBe(true)
        expect(crawled.pagesCrawled).toBeGreaterThanOrEqual(0)

        const blockedFetch = await provider
          .fetch(
            { url: "https://localtest.me/", maxCharacters: 2000 },
            { signal: controller.signal, callId: "live_fetch_blocked" },
          )
          .then(
            () => null,
            (error: unknown) => error,
          )
        expect(blockedFetch).toBeInstanceOf(WebCapabilityError)
        expect((blockedFetch as WebCapabilityError).code).toBe("blocked")

        const searched = await provider.search(
          { query: "golang official documentation", limit: 2, page: 0 },
          { signal: controller.signal, callId: "live_search_1" },
        )
        expect(searched.results.length).toBeGreaterThan(0)
        expect(searched.results.length).toBeLessThanOrEqual(2)
        for (const result of searched.results) {
          expect(result.url.startsWith("http://") || result.url.startsWith("https://")).toBe(
            true,
          )
          expect(result.title.length).toBeGreaterThan(0)
        }
      } finally {
        await guard.close()
        if (process.platform === "win32") {
          const systemRoot = process.env.SYSTEMROOT ?? process.env.SystemRoot ?? "C:\\Windows"
          Bun.spawnSync(
            [
              join(systemRoot, "System32", "taskkill.exe"),
              "/PID",
              String(houndProcess.pid),
              "/T",
              "/F",
            ],
            { stdout: "ignore", stderr: "ignore" },
          )
        } else {
          houndProcess.kill()
        }
        await houndProcess.exited.catch(() => undefined)
      }
    },
    120_000,
  )
})
