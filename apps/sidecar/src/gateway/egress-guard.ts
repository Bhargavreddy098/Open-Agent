import { randomBytes, timingSafeEqual } from "node:crypto"
import { lookup } from "node:dns/promises"
import { connect, createServer, type Socket } from "node:net"

/**
 * Outbound destination policy for user-supplied provider endpoints.
 *
 * Bifrost v2.6.0 enforces private/link-local/unspecified addresses in its
 * provider dialer, but it allows loopback unconditionally and does not classify
 * CGNAT, documentation, benchmarking, multicast or reserved ranges. This module
 * is the connection-time gate configured as each user-endpoint provider's
 * HTTP CONNECT proxy: every dial resolves the hostname, checks every address
 * and connects only to a validated public IP literal.
 */

const MAX_CONNECT_HEADER_BYTES = 16_384
const CONNECT_HEADER_TIMEOUT_MS = 10_000
const UPSTREAM_CONNECT_TIMEOUT_MS = 15_000
const DNS_LOOKUP_TIMEOUT_MS = 10_000

export const EGRESS_GUARD_PROXY_USERNAME = "openagent"

export interface ResolvedAddress {
  readonly address: string
  readonly family: number
}

export type EgressHostResolver = (hostname: string) => Promise<ReadonlyArray<ResolvedAddress>>

export interface EgressGuardOptions {
  readonly resolveHost?: EgressHostResolver
  readonly connectUpstream?: (address: string, port: number) => Socket
}

export interface EgressGuardStats {
  readonly blocked: number
  readonly tunnelsOpened: number
}

export interface EgressGuardHandle {
  readonly port: number
  readonly stats: EgressGuardStats
  proxyUrl(host: string): string
  close(): Promise<void>
}

export class EgressBlockedError extends Error {
  constructor(message: string) {
    super(message)
    this.name = "EgressBlockedError"
  }
}

const IPV4_BLOCKED_RANGES: ReadonlyArray<readonly [number, number]> = [
  [0x00000000, 8],
  [0x0a000000, 8],
  [0x64400000, 10],
  [0x7f000000, 8],
  [0xa9fe0000, 16],
  [0xac100000, 12],
  [0xc0000000, 24],
  [0xc0000200, 24],
  [0xc0586300, 24],
  [0xc0a80000, 16],
  [0xc6120000, 15],
  [0xc6336400, 24],
  [0xcb007100, 24],
  [0xe0000000, 4],
  [0xf0000000, 4],
]

const parseIpv4 = (address: string): Uint8Array | null => {
  const parts = address.split(".")
  if (parts.length !== 4) return null
  const bytes = new Uint8Array(4)
  for (const [index, part] of parts.entries()) {
    if (!/^(?:0|[1-9]\d{0,2})$/.test(part)) return null
    const value = Number(part)
    if (value > 255) return null
    bytes[index] = value
  }
  return bytes
}

const parseIpv6Groups = (segment: string): Array<number> | null => {
  if (segment.length === 0) return []
  const parts = segment.split(":")
  const groups: Array<number> = []
  for (const [index, part] of parts.entries()) {
    if (part.length === 0) return null
    if (index === parts.length - 1 && part.includes(".")) {
      const ipv4 = parseIpv4(part)
      if (ipv4 === null) return null
      groups.push(((ipv4[0] ?? 0) << 8) | (ipv4[1] ?? 0))
      groups.push(((ipv4[2] ?? 0) << 8) | (ipv4[3] ?? 0))
      continue
    }
    if (!/^[0-9a-fA-F]{1,4}$/.test(part)) return null
    groups.push(Number.parseInt(part, 16))
  }
  return groups
}

const parseIpv6 = (rawAddress: string): Uint8Array | null => {
  const address =
    rawAddress.startsWith("[") && rawAddress.endsWith("]")
      ? rawAddress.slice(1, -1)
      : rawAddress
  if (!address.includes(":") || address.includes("%")) return null
  const doubleColonIndex = address.indexOf("::")
  if (doubleColonIndex !== address.lastIndexOf("::")) return null

  let groups: Array<number>
  if (doubleColonIndex === -1) {
    const parsed = parseIpv6Groups(address)
    if (parsed === null || parsed.length !== 8) return null
    groups = parsed
  } else {
    const head = parseIpv6Groups(address.slice(0, doubleColonIndex))
    const tail = parseIpv6Groups(address.slice(doubleColonIndex + 2))
    if (head === null || tail === null) return null
    const missing = 8 - head.length - tail.length
    if (missing < 1) return null
    groups = [...head, ...new Array<number>(missing).fill(0), ...tail]
  }

  const bytes = new Uint8Array(16)
  for (const [index, group] of groups.entries()) {
    bytes[index * 2] = (group >> 8) & 0xff
    bytes[index * 2 + 1] = group & 0xff
  }
  return bytes
}

const isBlockedIpv4 = (bytes: Uint8Array): boolean => {
  const value =
    ((bytes[0] ?? 0) << 24) |
    ((bytes[1] ?? 0) << 16) |
    ((bytes[2] ?? 0) << 8) |
    (bytes[3] ?? 0)
  const unsignedValue = value >>> 0
  for (const [network, prefixLength] of IPV4_BLOCKED_RANGES) {
    const mask = prefixLength === 0 ? 0 : (0xffffffff << (32 - prefixLength)) >>> 0
    if ((unsignedValue & mask) === (network & mask)) return true
  }
  return false
}

const isBlockedIpv6 = (bytes: Uint8Array): boolean => {
  const firstByte = bytes[0] ?? 0
  // Only 2000::/3 is global unicast. Loopback, link-local, ULA, multicast,
  // IPv4-mapped, IPv4-compatible, NAT64 and other reserved space sit outside it.
  if ((firstByte & 0xe0) !== 0x20) return true

  const secondByte = bytes[1] ?? 0
  const thirdByte = bytes[2] ?? 0
  const fourthByte = bytes[3] ?? 0
  // 2001::/23 IETF protocol assignments (includes Teredo and benchmarking).
  if (firstByte === 0x20 && secondByte === 0x01 && thirdByte <= 0x01) return true
  // 2001:db8::/32 documentation.
  if (firstByte === 0x20 && secondByte === 0x01 && thirdByte === 0x0d && fourthByte === 0xb8) {
    return true
  }
  // 2002::/16 6to4 transition addresses embed attacker-chosen IPv4 addresses.
  if (firstByte === 0x20 && secondByte === 0x02) return true
  // 3fff::/20 documentation.
  if (firstByte === 0x3f && secondByte === 0xff && (thirdByte & 0xf0) === 0) return true
  return false
}

export const isPublicDestinationAddress = (address: string): boolean => {
  const ipv4 = parseIpv4(address)
  if (ipv4 !== null) return !isBlockedIpv4(ipv4)
  const ipv6 = parseIpv6(address)
  if (ipv6 !== null) return !isBlockedIpv6(ipv6)
  return false
}

const normalizeHostname = (rawHostname: string): string => {
  const withoutBrackets =
    rawHostname.startsWith("[") && rawHostname.endsWith("]")
      ? rawHostname.slice(1, -1)
      : rawHostname
  const lowered = withoutBrackets.toLowerCase()
  return lowered.endsWith(".") ? lowered.slice(0, -1) : lowered
}

const isIpLiteral = (hostname: string): boolean =>
  parseIpv4(hostname) !== null || parseIpv6(hostname) !== null

export const validateDestinationHostname = (rawHostname: string): string => {
  const hostname = normalizeHostname(rawHostname)
  if (hostname.length === 0 || hostname.length > 253) {
    throw new EgressBlockedError("Invalid destination hostname")
  }
  if (isIpLiteral(hostname)) {
    if (!isPublicDestinationAddress(hostname)) {
      throw new EgressBlockedError("Destination address is prohibited")
    }
    return hostname
  }
  if (!hostname.includes(".")) {
    throw new EgressBlockedError("Single-label destination hostnames are prohibited")
  }
  const labels = hostname.split(".")
  for (const label of labels) {
    if (!/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label)) {
      throw new EgressBlockedError("Invalid destination hostname")
    }
  }
  const reservedSuffixes = [
    ".localhost",
    ".local",
    ".internal",
    ".localdomain",
    ".home.arpa",
  ]
  if (hostname === "localhost" || reservedSuffixes.some((suffix) => hostname.endsWith(suffix))) {
    throw new EgressBlockedError("Local destination hostnames are prohibited")
  }
  return hostname
}

export const assertAllowedDestination = (
  rawHostname: string,
  addresses: ReadonlyArray<ResolvedAddress>,
): ReadonlyArray<string> => {
  const hostname = validateDestinationHostname(rawHostname)
  if (isIpLiteral(hostname)) {
    return [hostname]
  }
  if (addresses.length === 0) {
    throw new EgressBlockedError("Destination hostname resolved to no addresses")
  }
  const validated: Array<string> = []
  for (const entry of addresses) {
    if (!isPublicDestinationAddress(entry.address)) {
      throw new EgressBlockedError("Destination resolved to a prohibited address")
    }
    validated.push(entry.address)
  }
  return validated
}

interface ConnectTarget {
  readonly hostname: string
  readonly port: number
}

interface ConnectRequest extends ConnectTarget {
  readonly authorization: string | null
}

const parseAuthority = (authority: string): ConnectTarget | null => {
  if (authority.length === 0 || authority.length > 512) return null
  if (
    authority.includes("/") ||
    authority.includes("@") ||
    authority.includes("?") ||
    authority.includes("#")
  ) {
    return null
  }
  let hostname: string
  let portText: string
  if (authority.startsWith("[")) {
    const closingIndex = authority.indexOf("]")
    if (closingIndex <= 1 || authority[closingIndex + 1] !== ":") return null
    hostname = authority.slice(1, closingIndex)
    portText = authority.slice(closingIndex + 2)
    if (!hostname.includes(":")) return null
  } else {
    const separatorIndex = authority.lastIndexOf(":")
    if (separatorIndex <= 0) return null
    hostname = authority.slice(0, separatorIndex)
    portText = authority.slice(separatorIndex + 1)
    if (hostname.includes(":")) return null
  }
  if (!/^[1-9]\d{0,4}$/.test(portText)) return null
  const port = Number(portText)
  if (port > 65535) return null
  return { hostname, port }
}

const parseConnectRequest = (headerText: string): ConnectRequest | null => {
  const lines = headerText.split("\r\n")
  const requestLine = lines[0] ?? ""
  const parts = requestLine.split(" ")
  if (parts.length !== 3) return null
  const method = parts[0]
  const authority = parts[1]
  const version = parts[2]
  if (method !== "CONNECT" || !authority) return null
  if (version !== "HTTP/1.1" && version !== "HTTP/1.0") return null
  let authorization: string | null = null
  for (const headerLine of lines.slice(1)) {
    if (headerLine.length === 0) continue
    const separatorIndex = headerLine.indexOf(":")
    if (separatorIndex <= 0) return null
    const headerName = headerLine.slice(0, separatorIndex).trim().toLowerCase()
    if (headerName !== "proxy-authorization") continue
    if (authorization !== null) return null
    authorization = headerLine.slice(separatorIndex + 1).trim()
  }
  const target = parseAuthority(authority)
  if (target === null) return null
  return { ...target, authorization }
}

const defaultResolver: EgressHostResolver = async (hostname) => {
  let timer: ReturnType<typeof setTimeout> | undefined
  const timeout = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(
      () => reject(new EgressBlockedError("DNS lookup timed out")),
      DNS_LOOKUP_TIMEOUT_MS,
    )
    timer.unref?.()
  })
  try {
    const entries = await Promise.race([
      lookup(hostname, { all: true, verbatim: true }),
      timeout,
    ])
    return entries.map((entry) => ({ address: entry.address, family: entry.family }))
  } finally {
    if (timer !== undefined) clearTimeout(timer)
  }
}

const resolveAllowedAddresses = async (
  hostname: string,
  resolver: EgressHostResolver,
): Promise<ReadonlyArray<string>> => {
  const normalized = validateDestinationHostname(hostname)
  if (isIpLiteral(normalized)) return [normalized]
  let addresses: ReadonlyArray<ResolvedAddress>
  try {
    addresses = await resolver(normalized)
  } catch (error) {
    if (error instanceof EgressBlockedError) throw error
    throw new EgressBlockedError("Destination hostname could not be resolved")
  }
  return assertAllowedDestination(normalized, addresses)
}

const writeResponse = (
  socket: Socket,
  statusLine: string,
  extraHeaders: ReadonlyArray<string> = [],
): void => {
  if (socket.destroyed) return
  const headerLines = [statusLine, ...extraHeaders, "Connection: close"]
  socket.end(`${headerLines.join("\r\n")}\r\n\r\n`)
}

const dialAddress = (
  connectUpstream: (address: string, port: number) => Socket,
  address: string,
  port: number,
): Promise<Socket> =>
  new Promise((resolve, reject) => {
    const upstream = connectUpstream(address, port)
    const timer = setTimeout(() => {
      upstream.destroy()
      reject(new Error("Upstream connection timed out"))
    }, UPSTREAM_CONNECT_TIMEOUT_MS)
    const onError = (error: Error) => {
      clearTimeout(timer)
      upstream.off("connect", onConnect)
      reject(error)
    }
    const onConnect = () => {
      clearTimeout(timer)
      upstream.off("error", onError)
      resolve(upstream)
    }
    upstream.once("error", onError)
    upstream.once("connect", onConnect)
  })

const dialValidated = async (
  connectUpstream: (address: string, port: number) => Socket,
  addresses: ReadonlyArray<string>,
  port: number,
): Promise<Socket | null> => {
  for (const address of addresses) {
    try {
      return await dialAddress(connectUpstream, address, port)
    } catch {
      continue
    }
  }
  return null
}

export const startEgressGuard = async (options: EgressGuardOptions = {}): Promise<EgressGuardHandle> => {
  const resolveHost = options.resolveHost ?? defaultResolver
  const connectUpstream =
    options.connectUpstream ?? ((address, port) => connect({ host: address, port }))
  const authToken = randomBytes(32).toString("hex")
  const expectedAuthorization = `Basic ${Buffer.from(
    `${EGRESS_GUARD_PROXY_USERNAME}:${authToken}`,
    "utf8",
  ).toString("base64")}`
  const expectedAuthorizationBytes = Buffer.from(expectedAuthorization, "utf8")
  const isAuthorized = (provided: string | null): boolean => {
    if (provided === null) return false
    const providedBytes = Buffer.from(provided, "utf8")
    if (providedBytes.length !== expectedAuthorizationBytes.length) return false
    return timingSafeEqual(providedBytes, expectedAuthorizationBytes)
  }
  const activeSockets = new Set<Socket>()
  const stats = { blocked: 0, tunnelsOpened: 0 }

  const track = (socket: Socket) => {
    activeSockets.add(socket)
    socket.once("close", () => activeSockets.delete(socket))
  }

  const server = createServer((clientSocket) => {
    track(clientSocket)
    let buffer = Buffer.alloc(0)
    let headerHandled = false
    const handshakeTimer = setTimeout(() => {
      clientSocket.destroy()
    }, CONNECT_HEADER_TIMEOUT_MS)
    handshakeTimer.unref?.()

    const removeHandshakeListeners = () => {
      clearTimeout(handshakeTimer)
      clientSocket.off("data", onData)
      clientSocket.off("error", onHandshakeError)
      clientSocket.off("close", onHandshakeClose)
    }
    const onHandshakeClose = () => {
      removeHandshakeListeners()
    }
    const onHandshakeError = () => {
      removeHandshakeListeners()
      clientSocket.destroy()
    }
    const handleConnect = async (port: number, hostname: string) => {
      try {
        const addresses = await resolveAllowedAddresses(hostname, resolveHost)
        const upstream = await dialValidated(connectUpstream, addresses, port)
        if (upstream === null) {
          stats.blocked += 1
          writeResponse(clientSocket, "HTTP/1.1 502 Bad Gateway")
          return
        }
        track(upstream)
        if (clientSocket.destroyed) {
          upstream.destroy()
          return
        }
        stats.tunnelsOpened += 1
        clientSocket.write("HTTP/1.1 200 Connection Established\r\n\r\n")
        clientSocket.pipe(upstream)
        upstream.pipe(clientSocket)
        const closePair = () => {
          clientSocket.destroy()
          upstream.destroy()
        }
        clientSocket.once("error", closePair)
        upstream.once("error", closePair)
        clientSocket.once("close", () => upstream.destroy())
        upstream.once("close", () => clientSocket.destroy())
      } catch {
        stats.blocked += 1
        writeResponse(clientSocket, "HTTP/1.1 403 Forbidden")
      }
    }
    const onData = (chunk: Buffer) => {
      if (headerHandled) return
      buffer = Buffer.concat([buffer, chunk])
      if (buffer.length > MAX_CONNECT_HEADER_BYTES) {
        removeHandshakeListeners()
        writeResponse(clientSocket, "HTTP/1.1 400 Bad Request")
        return
      }
      const headerEnd = buffer.indexOf("\r\n\r\n")
      if (headerEnd < 0) return
      headerHandled = true
      removeHandshakeListeners()
      const remainder = buffer.subarray(headerEnd + 4)
      if (remainder.length > 0) {
        writeResponse(clientSocket, "HTTP/1.1 400 Bad Request")
        return
      }
      const target = parseConnectRequest(buffer.subarray(0, headerEnd).toString("latin1"))
      if (target === null) {
        writeResponse(clientSocket, "HTTP/1.1 400 Bad Request")
        return
      }
      if (!isAuthorized(target.authorization)) {
        stats.blocked += 1
        writeResponse(clientSocket, "HTTP/1.1 407 Proxy Authentication Required", [
          'Proxy-Authenticate: Basic realm="OpenAgent egress guard"',
        ])
        return
      }
      void handleConnect(target.port, target.hostname)
    }
    clientSocket.on("data", onData)
    clientSocket.once("error", onHandshakeError)
    clientSocket.once("close", onHandshakeClose)
  })

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject)
    server.listen(0, "127.0.0.1", () => resolve())
  })
  const address = server.address()
  if (address === null || typeof address === "string") {
    server.close()
    throw new Error("Egress guard did not bind a TCP port")
  }
  return {
    port: address.port,
    stats,
    proxyUrl: (host: string) => {
      const normalizedHost = host.trim()
      if (
        normalizedHost.length === 0 ||
        /[\s/?#@]/.test(normalizedHost)
      ) {
        throw new Error("Invalid egress guard proxy host")
      }
      return `http://${EGRESS_GUARD_PROXY_USERNAME}:${authToken}@${normalizedHost}:${address.port}`
    },
    close: async () => {
      for (const socket of activeSockets) {
        socket.destroy()
      }
      activeSockets.clear()
      await new Promise<void>((resolve) => server.close(() => resolve()))
    },
  }
}
