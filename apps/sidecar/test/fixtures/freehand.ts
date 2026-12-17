import { createHash } from "node:crypto"
import { rmSync } from "node:fs"

export interface HarnessClock {
  now(): number
  setTimeout(callback: () => void, delayMs: number): ReturnType<typeof globalThis.setTimeout>
  clearTimeout(handle: ReturnType<typeof globalThis.setTimeout>): void
}

interface ScheduledTimer {
  readonly id: number
  readonly dueAt: number
  readonly callback: () => void
  cancelled: boolean
}

/**
 * Deterministic test clock with controllable virtual time and timer inspection.
 */
export class DeterministicClock implements HarnessClock {
  private currentMs: number
  private nextTimerId = 1
  private readonly timers = new Map<number, ScheduledTimer>()
  private readonly waiters: Array<() => void> = []

  constructor(initialMs = 1_700_000_000_000) {
    this.currentMs = initialMs
  }

  now(): number {
    return this.currentMs
  }

  setTime(ms: number): void {
    if (!Number.isFinite(ms) || ms < this.currentMs) {
      throw new Error(`DeterministicClock cannot move backwards (${this.currentMs} -> ${ms})`)
    }
    this.advance(ms - this.currentMs)
  }

  advance(deltaMs: number): void {
    if (!Number.isFinite(deltaMs) || deltaMs < 0) {
      throw new Error(`Invalid clock advance: ${deltaMs}`)
    }
    const target = this.currentMs + deltaMs
    while (true) {
      let earliest: ScheduledTimer | undefined
      for (const entry of this.timers.values()) {
        if (!entry.cancelled && entry.dueAt <= target) {
          if (earliest === undefined || entry.dueAt < earliest.dueAt || (entry.dueAt === earliest.dueAt && entry.id < earliest.id)) {
            earliest = entry
          }
        }
      }
      if (earliest === undefined) {
        break
      }
      this.currentMs = earliest.dueAt
      this.timers.delete(earliest.id)
      earliest.callback()
    }
    this.currentMs = target
  }

  setTimeout(callback: () => void, delayMs: number): ReturnType<typeof globalThis.setTimeout> {
    const id = this.nextTimerId++
    const safeDelay = Math.max(0, Number.isFinite(delayMs) ? delayMs : 0)
    this.timers.set(id, {
      id,
      dueAt: this.currentMs + safeDelay,
      callback,
      cancelled: false,
    })
    while (this.waiters.length > 0) {
      this.waiters.shift()?.()
    }
    return id as unknown as ReturnType<typeof globalThis.setTimeout>
  }

  async waitForPendingTimer(): Promise<void> {
    if (this.timers.size > 0) return
    await new Promise<void>((resolve) => {
      this.waiters.push(resolve)
    })
  }

  clearTimeout(handle: ReturnType<typeof globalThis.setTimeout>): void {
    const id = Number(handle)
    const entry = this.timers.get(id)
    if (entry !== undefined) {
      entry.cancelled = true
      this.timers.delete(id)
    }
  }

  pendingTimerCount(): number {
    return this.timers.size
  }

  clearAllTimers(): void {
    this.timers.clear()
  }
}

export const SYNTHETIC_HOST_SESSION_SECRET = "syn-host-session-secret-014-fixture-only-not-real-0001"
export const SYNTHETIC_ALT_SESSION_SECRET = "syn-host-session-secret-014-fixture-only-not-real-0002"
export const SYNTHETIC_MANAGEMENT_TOKEN = "syn-mgmt-token-014-fixture-only-not-real-0003"

export const SYNTHETIC_PROVIDER_SECRETS = {
  openai: "sk-syn-openai-014-fixture-not-real-aaaa1111",
  anthropic: "sk-syn-anthropic-014-fixture-not-real-bbbb2222",
  gemini: "sk-syn-gemini-014-fixture-not-real-cccc3333",
  custom: "sk-syn-custom-014-fixture-not-real-dddd4444",
  rotated: "sk-syn-rotated-014-fixture-not-real-eeee5555",
  poisonedGlobalKey: "sk-syn-poisoned-global-014-fixture-not-real-ffff6666",
} as const

const REAL_SECRET_PATTERNS: ReadonlyArray<RegExp> = [
  /^sk-(?!syn-)[A-Za-z0-9_-]{16,}$/,
  /^sk-proj-/,
  /^sk-ant-/,
  /^AIza[0-9A-Za-z_-]{20,}$/,
  /^ghp_[0-9A-Za-z]{20,}$/,
  /^github_pat_/,
  /^xox[baprs]-/,
]

const LOOPBACK_HOSTNAMES = new Set(["127.0.0.1", "localhost", "[::1]", "::1"])

/**
 * Rejects real-looking credentials in fixture inputs so tests remain strictly offline/synthetic (D1).
 */
export function assertSyntheticCredential(value: string, label = "credential"): string {
  const trimmed = value.trim()
  if (trimmed.length === 0) {
    throw new Error(`Fixture ${label} must be non-empty`)
  }
  for (const pattern of REAL_SECRET_PATTERNS) {
    if (pattern.test(trimmed)) {
      throw new Error(`Refusing real-format ${label} in 014 fixture construction`)
    }
  }
  if (!trimmed.startsWith("syn-") && !trimmed.startsWith("sk-syn-") && !trimmed.startsWith("vk-syn-")) {
    throw new Error(`Fixture ${label} must use an explicit synthetic prefix (syn-, sk-syn-, or vk-syn-)`)
  }
  return trimmed
}

/**
 * Enforces loopback-only fixture destinations so tests never target external hosts (D1).
 */
export function assertLoopbackFixtureUrl(rawUrl: string): URL {
  let parsed: URL
  try {
    parsed = new URL(rawUrl)
  } catch (error: unknown) {
    throw new Error(`Invalid fixture URL: ${rawUrl}`, { cause: error })
  }
  if (parsed.protocol !== "http:") {
    throw new Error(`Fixture destination must use loopback http://, got ${parsed.protocol}`)
  }
  if (!LOOPBACK_HOSTNAMES.has(parsed.hostname)) {
    throw new Error(`Fixture destination must target loopback only, got host ${parsed.hostname}`)
  }
  if (parsed.username || parsed.password || parsed.search || parsed.hash) {
    throw new Error("Fixture destination must not carry credentials, query, or fragment")
  }
  return parsed
}

/**
 * Checks whether any synthetic sentinel (raw, base64, or URI-encoded) appears in captured diagnostic/log text.
 */
export function findLeakedSentinels(text: string, sentinels: ReadonlyArray<string>): ReadonlyArray<string> {
  const hits: Array<string> = []
  for (const sentinel of sentinels) {
    if (sentinel.length === 0) continue
    const variants = [
      sentinel,
      Buffer.from(sentinel, "utf8").toString("base64"),
      Buffer.from(sentinel, "utf8").toString("base64url"),
      encodeURIComponent(sentinel),
    ]
    if (variants.some((variant) => text.includes(variant))) {
      hits.push(sentinel)
    }
  }
  return hits
}

export function deterministicDigest(seed: string): string {
  return createHash("sha256").update(seed, "utf8").digest("hex")
}

export interface TrackedResource {
  readonly kind: "process" | "server" | "handle" | "timer" | "tempDir"
  readonly label: string
  readonly release: () => Promise<void> | void
}

/**
 * Tracks disposable resources created by tests and verifies zero residual handles after teardown.
 */
export class ResourceTracker {
  private readonly active = new Map<number, TrackedResource>()
  private readonly tempDirs = new Set<string>()
  private nextId = 1

  register(resource: TrackedResource): () => Promise<void> {
    const id = this.nextId++
    this.active.set(id, resource)
    let released = false
    return async () => {
      if (released) return
      released = true
      this.active.delete(id)
      await resource.release()
    }
  }

  trackTempDir(dirPath: string): string {
    this.tempDirs.add(dirPath)
    return dirPath
  }

  activeLabels(): ReadonlyArray<string> {
    return [...this.active.values()].map((item) => `${item.kind}:${item.label}`)
  }

  assertAllReleased(): void {
    if (this.active.size > 0) {
      throw new Error(`Leaked test resources: ${this.activeLabels().join(", ")}`)
    }
  }

  async disposeAll(): Promise<void> {
    const pending = [...this.active.entries()].reverse()
    this.active.clear()
    const errors: Array<unknown> = []
    for (const [, resource] of pending) {
      try {
        await resource.release()
      } catch (error: unknown) {
        errors.push(error)
      }
    }
    for (const dir of this.tempDirs) {
      try {
        rmSync(dir, { recursive: true, force: true })
      } catch (error: unknown) {
        errors.push(error)
      }
    }
    this.tempDirs.clear()
    if (errors.length > 0) {
      const first = errors[0]
      throw first instanceof Error ? first : new Error(String(first))
    }
  }
}
