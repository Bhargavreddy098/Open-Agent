import { existsSync, readdirSync, readFileSync } from "node:fs"
import { join } from "node:path"
import {
  WEB_CAPABILITY_PROFILES,
  WEB_DISABLED_CAPABILITIES,
  WEB_LIMITS,
  type WebCapabilityEnablement,
  type WebCapabilityProfile,
} from "./contracts.ts"

export const HOUND_PROFILES_ENV = "OPENAGENT_HOUND_PROFILES"
export const HOUND_ENGINE_VERSION = "12.4.1"
export const HOUND_PROXY_PATCH_MARKER = "OPENAGENT_PROXY_PATCH_V3"

const houndSitePackages = (houndHome: string): string | null => {
  const venv = join(houndHome, "venv")
  const windowsPath = join(venv, "Lib", "site-packages")
  if (existsSync(windowsPath)) {
    return windowsPath
  }
  const lib = join(venv, "lib")
  if (!existsSync(lib)) {
    return null
  }
  for (const entry of readdirSync(lib)) {
    if (!entry.startsWith("python")) {
      continue
    }
    const candidate = join(lib, entry, "site-packages")
    if (existsSync(candidate)) {
      return candidate
    }
  }
  return null
}

/**
 * Whether the installed Hound runtime carries the provisioner's patch that
 * routes the auto stealthy browser session (used by screenshot) through the
 * configured proxy. Without it, screenshot would bypass the egress guard.
 */
export const detectHoundProxyPatch = (houndHome: string): boolean => {
  const sitePackages = houndSitePackages(houndHome)
  if (sitePackages === null) {
    return false
  }
  try {
    const source = readFileSync(
      join(sitePackages, "master_fetch", "server.py"),
      "utf8",
    )
    return source.includes(HOUND_PROXY_PATCH_MARKER)
  } catch {
    return false
  }
}

const KNOWN_PROFILES: ReadonlyArray<WebCapabilityProfile> = Object.values(WEB_CAPABILITY_PROFILES)

/**
 * Reads the capability profiles the desktop host verified in the provisioned
 * Hound environment. An unknown or empty value falls back to `core`, the only
 * profile the lightweight provision always installs.
 */
export const resolveHoundProfiles = (
  env: Readonly<Record<string, string | undefined>>,
): ReadonlyArray<WebCapabilityProfile> => {
  const raw = env[HOUND_PROFILES_ENV]?.trim()
  if (raw === undefined || raw.length === 0) {
    return ["core"]
  }
  const profiles: Array<WebCapabilityProfile> = []
  for (const entry of raw.split(",")) {
    const candidate = entry.trim().toLowerCase() as WebCapabilityProfile
    if (KNOWN_PROFILES.includes(candidate) && !profiles.includes(candidate)) {
      profiles.push(candidate)
    }
  }
  if (!profiles.includes("core")) {
    profiles.unshift("core")
  }
  return profiles
}

export interface WebCapabilityStatus {
  readonly provider: "hound"
  readonly engineVersion: string
  readonly configured: boolean
  readonly profiles: ReadonlyArray<WebCapabilityProfile>
  readonly capabilities: WebCapabilityEnablement
  readonly disabled: ReadonlyArray<{ readonly capability: string; readonly reason: string }>
  readonly limits: typeof WEB_LIMITS
}

export interface BuildWebCapabilityStatusInput {
  readonly configured: boolean
  readonly profiles: ReadonlyArray<WebCapabilityProfile>
  readonly enablement: WebCapabilityEnablement
}

export const buildWebCapabilityStatus = (
  input: BuildWebCapabilityStatusInput,
): WebCapabilityStatus => ({
  provider: "hound",
  engineVersion: HOUND_ENGINE_VERSION,
  configured: input.configured,
  profiles: input.profiles,
  capabilities: input.enablement,
  disabled: WEB_DISABLED_CAPABILITIES.map((capability) => ({
    capability,
    reason: "Not enabled in this release.",
  })),
  limits: WEB_LIMITS,
})

export const EMPTY_WEB_CAPABILITY_STATUS: WebCapabilityStatus = buildWebCapabilityStatus({
  configured: false,
  profiles: [],
  enablement: {
    webSearch: false,
    webFetch: false,
    webCrawl: false,
    browserRendering: false,
    screenshot: false,
    pdfExtraction: false,
    ocr: false,
    neuralRanking: false,
  },
})
