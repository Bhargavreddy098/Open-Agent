import { afterEach, describe, expect, test } from "bun:test"
import { createServer as createHttpServer } from "node:http"
import { connect as connectSocket, type Socket } from "node:net"
import {
  EgressBlockedError,
  assertAllowedDestination,
  isPublicDestinationAddress,
  startEgressGuard,
  validateDestinationHostname,
  type EgressGuardHandle,
  type EgressHostResolver,
} from "../../src/gateway/egress-guard.ts"

const blockedAddresses = [
  "0.0.0.0",
  "0.1.2.3",
  "10.0.0.1",
  "10.255.255.254",
  "100.64.0.1",
  "100.100.100.200",
  "127.0.0.1",
  "127.255.255.254",
  "169.254.169.254",
  "172.16.0.1",
  "172.31.255.254",
  "192.0.0.1",
  "192.0.2.1",
  "192.88.99.1",
  "192.168.0.1",
  "192.168.65.254",
  "198.18.0.1",
  "198.51.100.1",
  "203.0.113.1",
  "224.0.0.1",
  "239.255.255.250",
  "240.0.0.1",
  "255.255.255.255",
  "::",
  "::1",
  "::ffff:127.0.0.1",
  "::ffff:10.0.0.1",
  "::ffff:93.184.216.34",
  "64:ff9b::a9fe:a9fe",
  "100::1",
  "2001::1",
  "2001:2::1",
  "2001:db8::1",
  "2002:a9fe:a9fe::1",
  "fc00::1",
  "fd00:ec2::254",
  "fe80::1",
  "fec0::1",
  "ff02::1",
  "3fff::1",
]

const publicAddresses = [
  "1.1.1.1",
  "8.8.8.8",
  "93.184.216.34",
  "100.63.255.255",
  "100.128.0.0",
  "172.15.255.255",
  "172.32.0.0",
  "2606:4700:4700::1111",
  "2001:4860:4860::8888",
  "2a00:1450:4001:81b::200e",
]

describe("egress destination policy", () => {
  test("blocks every prohibited IPv4 and IPv6 destination range", () => {
    for (const address of blockedAddresses) {
      expect(isPublicDestinationAddress(address), address).toBe(false)
    }
  })

  test("permits global unicast public destinations", () => {
    for (const address of publicAddresses) {
      expect(isPublicDestinationAddress(address), address).toBe(true)
    }
  })

  test("rejects local, single-label and private-use hostnames", () => {
    for (const hostname of [
      "localhost",
      "api.localhost",
      "metadata.google.internal",
      "host.docker.internal",
      "gateway.docker.internal",
      "printer.local",
      "router.home.arpa",
      "gateway",
      "127.0.0.1",
      "[::1]",
      "bad host.example.com",
      "exa_mple.com",
      "",
    ]) {
      expect(() => validateDestinationHostname(hostname), hostname).toThrow()
    }
    expect(validateDestinationHostname("API.TokenRouter.com.")).toBe("api.tokenrouter.com")
  })

  test("rejects a hostname if any resolved address is prohibited", () => {
    expect(() =>
      assertAllowedDestination("mixed.example.com", [
        { address: "93.184.216.34", family: 4 },
        { address: "172.17.0.2", family: 4 },
      ]),
    ).toThrow(EgressBlockedError)
    expect(() =>
      assertAllowedDestination("rebind.example.com", [
        { address: "::ffff:93.184.216.34", family: 6 },
      ]),
    ).toThrow(EgressBlockedError)
    expect(() =>
      assertAllowedDestination("empty.example.com", []),
    ).toThrow(EgressBlockedError)
  })

  test("returns only validated public addresses and normalizes them", () => {
    expect(
      assertAllowedDestination("api.tokenrouter.com", [
        { address: "93.184.216.34", family: 4 },
        { address: "2606:4700:4700::1111", family: 6 },
      ]),
    ).toEqual(["93.184.216.34", "2606:4700:4700::1111"])
  })
})

const openHandles: Array<EgressGuardHandle> = []
const openServers: Array<ReturnType<typeof createHttpServer>> = []

afterEach(async () => {
  while (openHandles.length > 0) {
    await openHandles.pop()?.close()
  }
  while (openServers.length > 0) {
    const server = openServers.pop()
    if (server) {
      await new Promise<void>((resolve) => server.close(() => resolve()))
    }
  }
})

const resolverFrom = (
  answers: Readonly<Record<string, ReadonlyArray<{ address: string; family: number }>>>,
  seen: Array<string>,
): EgressHostResolver => async (hostname) => {
  seen.push(hostname)
  return answers[hostname] ?? []
}

const proxyAuthorization = (guard: EgressGuardHandle): string => {
  const proxyUrl = new URL(guard.proxyUrl("127.0.0.1"))
  const credentials = `${decodeURIComponent(proxyUrl.username)}:${decodeURIComponent(proxyUrl.password)}`
  return `Basic ${Buffer.from(credentials, "utf8").toString("base64")}`
}

const sendConnect = async (
  port: number,
  target: string,
  authorization: string | null = null,
): Promise<{ status: number; socket: Socket; remainder: string }> => {
  const socket = connectSocket({ host: "127.0.0.1", port })
  await new Promise<void>((resolve, reject) => {
    socket.once("connect", () => resolve())
    socket.once("error", reject)
  })
  const authorizationLine =
    authorization === null ? "" : `Proxy-Authorization: ${authorization}\r\n`
  socket.write(`CONNECT ${target} HTTP/1.1\r\nHost: ${target}\r\n${authorizationLine}\r\n`)
  const text = await new Promise<string>((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error("CONNECT response timeout")), 5_000)
    let received = ""
    socket.on("data", (chunk) => {
      received += chunk.toString("latin1")
      if (received.includes("\r\n\r\n")) {
        clearTimeout(timeout)
        resolve(received)
      }
    })
    socket.once("error", (error) => {
      clearTimeout(timeout)
      reject(error)
    })
  })
  const separator = text.indexOf("\r\n\r\n")
  const header = text.slice(0, separator)
  const status = Number(header.split(" ")[1] ?? "0")
  return { status, socket, remainder: text.slice(separator + 4) }
}

describe("egress guard CONNECT proxy", () => {
  test("rejects CONNECT requests without the matching per-launch credential", async () => {
    let resolverCalls = 0
    const guard = await startEgressGuard({
      resolveHost: async () => {
        resolverCalls++
        return [{ address: "93.184.216.34", family: 4 }]
      },
    })
    openHandles.push(guard)

    const missing = await sendConnect(guard.port, "public.test:443")
    expect(missing.status).toBe(407)
    missing.socket.destroy()

    const wrong = await sendConnect(
      guard.port,
      "public.test:443",
      `Basic ${Buffer.from("openagent:wrong-token", "utf8").toString("base64")}`,
    )
    expect(wrong.status).toBe(407)
    wrong.socket.destroy()

    expect(resolverCalls).toBe(0)
    expect(guard.stats.tunnelsOpened).toBe(0)
    expect(guard.stats.blocked).toBe(2)
  })

  test("derives a unique authenticated proxy URL for each guard launch", async () => {
    const first = await startEgressGuard()
    const second = await startEgressGuard()
    openHandles.push(first, second)

    const firstUrl = new URL(first.proxyUrl("host.docker.internal"))
    const secondUrl = new URL(second.proxyUrl("host.docker.internal"))
    expect(firstUrl.protocol).toBe("http:")
    expect(firstUrl.hostname).toBe("host.docker.internal")
    expect(firstUrl.port).toBe(String(first.port))
    expect(firstUrl.username).toBe("openagent")
    expect(firstUrl.password).toMatch(/^[a-f0-9]{64}$/)
    expect(firstUrl.password).not.toBe(secondUrl.password)
    expect(second.proxyUrl("127.0.0.1")).not.toContain(firstUrl.password)
  })

  test("blocks prohibited destinations without opening any upstream connection", async () => {
    let canaryHits = 0
    const canary = createHttpServer((_request, response) => {
      canaryHits++
      response.end("canary")
    })
    openServers.push(canary)
    await new Promise<void>((resolve) => canary.listen(0, "127.0.0.1", () => resolve()))
    const canaryPort = (canary.address() as { port: number }).port

    const seen: Array<string> = []
    const guard = await startEgressGuard({
      resolveHost: resolverFrom(
        {
          "blocked.test": [{ address: "127.0.0.1", family: 4 }],
        },
        seen,
      ),
    })
    openHandles.push(guard)

    const result = await sendConnect(guard.port, `blocked.test:${canaryPort}`, proxyAuthorization(guard))
    expect(result.status).toBe(403)
    result.socket.destroy()
    expect(canaryHits).toBe(0)
    expect(seen).toEqual(["blocked.test"])
  })

  test("rejects literal loopback and private addresses before dialing", async () => {
    const guard = await startEgressGuard({ resolveHost: async () => [] })
    openHandles.push(guard)
    for (const target of [
      "127.0.0.1:443",
      "10.0.0.1:443",
      "169.254.169.254:80",
      "100.100.100.200:80",
      "[::1]:443",
      "[::ffff:127.0.0.1]:443",
    ]) {
      const result = await sendConnect(guard.port, target, proxyAuthorization(guard))
      expect(result.status, target).toBe(403)
      result.socket.destroy()
    }
  })

  test("tunnels only to a validated public address and rechecks on every connection", async () => {
    let upstreamConnections = 0
    const upstream = createHttpServer((_request, response) => {
      upstreamConnections++
      response.end("reachable")
    })
    openServers.push(upstream)
    await new Promise<void>((resolve) => upstream.listen(0, "127.0.0.1", () => resolve()))
    const upstreamPort = (upstream.address() as { port: number }).port

    let answerIndex = 0
    const repeatedResolver: EgressHostResolver = async () => {
      answerIndex++
      if (answerIndex === 1) {
        return [{ address: "93.184.216.34", family: 4 }]
      }
      return [{ address: "127.0.0.1", family: 4 }]
    }

    const guard = await startEgressGuard({
      resolveHost: repeatedResolver,
      connectUpstream: (address, port) => connectSocket({ host: "127.0.0.1", port }),
    })
    openHandles.push(guard)

    const allowed = await sendConnect(guard.port, `public.test:${upstreamPort}`, proxyAuthorization(guard))
    expect(allowed.status).toBe(200)
    allowed.socket.write("GET / HTTP/1.1\r\nHost: public.test\r\nConnection: close\r\n\r\n")
    const responseText = await new Promise<string>((resolve) => {
      let received = allowed.remainder
      allowed.socket.on("data", (chunk) => {
        received += chunk.toString("latin1")
      })
      allowed.socket.on("close", () => resolve(received))
    })
    expect(responseText).toContain("reachable")
    expect(upstreamConnections).toBe(1)

    const rebound = await sendConnect(guard.port, `public.test:${upstreamPort}`, proxyAuthorization(guard))
    expect(rebound.status).toBe(403)
    rebound.socket.destroy()
    expect(upstreamConnections).toBe(1)
  })

  test("rejects malformed CONNECT requests and pipelined bytes", async () => {
    const guard = await startEgressGuard({ resolveHost: async () => [] })
    openHandles.push(guard)

    const authHeader = `Proxy-Authorization: ${proxyAuthorization(guard)}\r\n`
    for (const raw of [
      "GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n",
      `CONNECT example.com HTTP/1.1\r\nHost: example.com\r\n${authHeader}\r\n`,
      `CONNECT example.com:99999 HTTP/1.1\r\nHost: example.com\r\n${authHeader}\r\n`,
      `CONNECT user@example.com:443 HTTP/1.1\r\nHost: example.com\r\n${authHeader}\r\n`,
      `CONNECT example.com:443 HTTP/1.1\r\n${authHeader}\r\nGET / HTTP/1.1\r\n\r\n`,
    ]) {
      const socket = connectSocket({ host: "127.0.0.1", port: guard.port })
      await new Promise<void>((resolve, reject) => {
        socket.once("connect", () => resolve())
        socket.once("error", reject)
      })
      socket.write(raw)
      const firstChunk = await new Promise<string>((resolve) => {
        socket.once("data", (chunk) => resolve(chunk.toString("latin1")))
        socket.once("close", () => resolve(""))
      })
      expect(firstChunk.startsWith("HTTP/1.1 400"), raw).toBe(true)
      socket.destroy()
    }
  })
})
