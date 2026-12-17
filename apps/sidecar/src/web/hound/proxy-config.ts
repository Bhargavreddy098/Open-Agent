import { mkdir, rename, writeFile } from "node:fs/promises"
import { join } from "node:path"

/**
 * Points Hound's own proxy pool at OpenAgent's egress guard.
 *
 * Hound 12.4.1 crawls and reads sitemaps through its proxy pool and only reads
 * that pool from the config file under `~/.hound/search_proxies.json` of its
 * isolated runtime home. Writing the file before the web tools are exposed keeps
 * every crawl and sitemap request on the guard's validated path. The file holds
 * only the loopback guard URL, which Hound already receives per fetch request.
 */
export const HOUND_PROXY_CONFIG_RELATIVE_PATH = join("runtime-home", ".hound", "search_proxies.json")

export interface WriteHoundProxyConfigInput {
  readonly houndHome: string
  readonly egressProxyUrl: string
}

export const writeHoundProxyConfig = async (
  input: WriteHoundProxyConfigInput,
): Promise<string> => {
  if (input.houndHome.trim().length === 0) {
    throw new Error("Hound home is required to configure the egress proxy")
  }
  let parsed: URL
  try {
    parsed = new URL(input.egressProxyUrl)
  } catch {
    throw new Error("Egress proxy URL must be a valid URL")
  }
  if (parsed.protocol !== "http:" || parsed.hostname !== "127.0.0.1") {
    throw new Error("Egress proxy URL must point at the loopback guard")
  }

  const configPath = join(input.houndHome, HOUND_PROXY_CONFIG_RELATIVE_PATH)
  const directory = join(input.houndHome, "runtime-home", ".hound")
  const payload = `${JSON.stringify({ proxies: [parsed.toString().replace(/\/$/, "")] }, null, 2)}\n`
  const temporaryPath = `${configPath}.tmp`
  try {
    await mkdir(directory, { recursive: true, mode: 0o700 })
    await writeFile(temporaryPath, payload, { encoding: "utf8", mode: 0o600 })
    await rename(temporaryPath, configPath)
  } catch (error: unknown) {
    const message = error instanceof Error ? error.message : "unknown error"
    throw new Error(`Failed writing Hound proxy configuration: ${message}`, { cause: error })
  }
  return configPath
}
