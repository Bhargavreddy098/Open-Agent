export interface HoundEnvConfig {
  readonly runtimeUrl: string
  readonly gatewayUrl: string
}

const LOOPBACK_HOSTS = new Set(["127.0.0.1", "localhost", "[::1]"])
const GATEWAY_BRIDGE_HOSTS = new Set(["127.0.0.1", "localhost", "[::1]", "host.docker.internal"])

const parseUrl = (raw: string, variable: string): URL => {
  const trimmed = raw.trim()
  if (trimmed.length === 0) {
    throw new Error(`${variable} must not be empty`)
  }
  let parsed: URL
  try {
    parsed = new URL(trimmed)
  } catch {
    throw new Error(`${variable} must be a valid URL`)
  }
  if (parsed.protocol !== "http:") {
    throw new Error(`${variable} must use http on the local host bridge`)
  }
  if (parsed.username !== "" || parsed.password !== "") {
    throw new Error(`${variable} must not contain credentials`)
  }
  if (parsed.search !== "" || parsed.hash !== "") {
    throw new Error(`${variable} must not contain a query or fragment`)
  }
  if (parsed.port.length === 0) {
    throw new Error(`${variable} must include an explicit port`)
  }
  const port = Number.parseInt(parsed.port, 10)
  if (!Number.isSafeInteger(port) || port < 1 || port > 65535) {
    throw new Error(`${variable} must include a valid port`)
  }
  return parsed
}

export const parseHoundLoopbackUrl = (raw: string): string => {
  const parsed = parseUrl(raw, "OPENAGENT_HOUND_URL")
  if (!LOOPBACK_HOSTS.has(parsed.hostname.toLowerCase())) {
    throw new Error("OPENAGENT_HOUND_URL must point at a loopback address")
  }
  if (parsed.pathname !== "/" && parsed.pathname !== "") {
    throw new Error("OPENAGENT_HOUND_URL must be an origin without a path")
  }
  return parsed.origin
}

export const parseHoundGatewayUrl = (raw: string): string => {
  const parsed = parseUrl(raw, "OPENAGENT_HOUND_GATEWAY_URL")
  if (!GATEWAY_BRIDGE_HOSTS.has(parsed.hostname.toLowerCase())) {
    throw new Error("OPENAGENT_HOUND_GATEWAY_URL must point at a loopback host or host.docker.internal")
  }
  if (parsed.pathname !== "/mcp") {
    throw new Error("OPENAGENT_HOUND_GATEWAY_URL must point at the /mcp endpoint")
  }
  return parsed.toString()
}

export const resolveHoundEnvConfig = (
  env: Readonly<Record<string, string | undefined>>,
): HoundEnvConfig | null => {
  const runtimeRaw = env.OPENAGENT_HOUND_URL
  const gatewayRaw = env.OPENAGENT_HOUND_GATEWAY_URL
  if (
    (runtimeRaw === undefined || runtimeRaw.trim().length === 0) &&
    (gatewayRaw === undefined || gatewayRaw.trim().length === 0)
  ) {
    return null
  }
  if (runtimeRaw === undefined || runtimeRaw.trim().length === 0) {
    throw new Error("OPENAGENT_HOUND_URL is required when Hound is configured")
  }
  if (gatewayRaw === undefined || gatewayRaw.trim().length === 0) {
    throw new Error("OPENAGENT_HOUND_GATEWAY_URL is required when Hound is configured")
  }
  return {
    runtimeUrl: parseHoundLoopbackUrl(runtimeRaw),
    gatewayUrl: parseHoundGatewayUrl(gatewayRaw),
  }
}
