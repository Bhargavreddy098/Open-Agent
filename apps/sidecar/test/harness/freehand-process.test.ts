import { afterEach, describe, expect, test } from "bun:test"
import { createHash } from "node:crypto"
import { execFileSync, spawn } from "node:child_process"
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import {
  FreehandLifecycleError,
  parseInstallationManifest,
  parseWorkerConfig,
  startWorker,
  type InstallationManifestV1,
  type LeaseRecord,
  type WorkerConfigInput,
  type WorkerDependencies,
} from "../../src/harness/freehand/index.ts"
import {
  DeterministicClock,
  ResourceTracker,
  SYNTHETIC_HOST_SESSION_SECRET,
  SYNTHETIC_PROVIDER_SECRETS,
  assertSyntheticCredential,
  findLeakedSentinels,
} from "../fixtures/freehand.ts"
import { createControllableFakeWorker, type FakeChildHandles, type FakeWorkerScenario } from "../fixtures/freehand-worker.ts"

const REPO_ROOT = resolve(import.meta.dir, "../../../..")
const TEST_DIGEST_A = "a".repeat(64)
const TEST_DIGEST_B = "b".repeat(64)
const TEST_DIGEST_C = "c".repeat(64)
const TEST_DIGEST_D = "d".repeat(64)
const TEST_DIGEST_E = "e".repeat(64)
const TEST_DIGEST_F = "f".repeat(64)

function sha256Hex(text: string | Buffer): string {
  return createHash("sha256").update(text).digest("hex")
}

function makeFixtureManifest(overrides?: Partial<InstallationManifestV1>): InstallationManifestV1 {
  const base: InstallationManifestV1 = {
    schemaVersion: 1,
    upstreamCommit: "67a968330f376e5b3791e2778caf27cd908c5781",
    freehandVersion: "0.1.5",
    workerSha256: TEST_DIGEST_A,
    requirementsSha256: TEST_DIGEST_B,
    executables: {
      wsl: { path: "C:\\Windows\\System32\\wsl.exe", sha256: TEST_DIGEST_C },
      taskkill: { path: "C:\\Windows\\System32\\taskkill.exe", sha256: TEST_DIGEST_D },
      leaseInterpreter: { path: "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", sha256: TEST_DIGEST_E },
      linuxInterpreter: { path: "/home/openagent/freehand-venv/bin/python", sha256: TEST_DIGEST_F },
      freehandEntry: { path: "/home/openagent/freehand-venv/bin/freehand", sha256: TEST_DIGEST_A },
    },
    files: {
      "C:\\ProgramData\\OpenAgent\\freehand\\worker_lease.ps1": TEST_DIGEST_B,
      "/opt/openagent/freehand/worker.py": TEST_DIGEST_A,
      "/opt/openagent/freehand/context_bridge.py": TEST_DIGEST_C,
      "/opt/openagent/freehand/session_extensions.py": TEST_DIGEST_C,
      "/opt/openagent/freehand/requirements.lock.txt": TEST_DIGEST_B,
    },
  }
  return { ...base, ...overrides }
}

interface MockHarnessEnv {
  readonly clock: DeterministicClock
  readonly tracker: ResourceTracker
  readonly manifest: InstallationManifestV1
  readonly manifestSha256: string
  readonly leaseLocks: Set<string>
  readonly recoveryRecords: Map<string, LeaseRecord>
  readonly liveProcesses: Map<number, { readonly pid: number; readonly birthTime: string; readonly wslBootId: string; readonly processGroup: number }>
  readonly killedPids: Array<{ readonly method: "wsl-pg" | "taskkill"; readonly pid: number }>
  readonly spawnedWorkers: Array<FakeChildHandles>
  readonly pathSafetyErrors: Map<string, string>
  readonly deps: WorkerDependencies
  readonly config: WorkerConfigInput
}

function createMockHarnessEnv(options?: {
  readonly scenario?: FakeWorkerScenario
  readonly scenarioQueue?: Array<FakeWorkerScenario>
  readonly manifestOverrides?: Partial<InstallationManifestV1>
  readonly liveUnrelatedPid?: number
  readonly unsafePath?: { readonly path: string; readonly reason: string }
  readonly baseEnv?: Record<string, string | undefined>
}): MockHarnessEnv {
  const clock = new DeterministicClock()
  const tracker = new ResourceTracker()
  const manifest = makeFixtureManifest(options?.manifestOverrides)
  const manifestJson = JSON.stringify(manifest)
  const manifestSha256 = sha256Hex(manifestJson)

  const leaseLocks = new Set<string>()
  const recoveryRecords = new Map<string, LeaseRecord>()
  const liveProcesses = new Map<number, { readonly pid: number; readonly birthTime: string; readonly wslBootId: string; readonly processGroup: number }>()
  if (options?.liveUnrelatedPid !== undefined) {
    liveProcesses.set(options.liveUnrelatedPid, {
      pid: options.liveUnrelatedPid,
      birthTime: "2025-01-01T00:00:00.000Z",
      wslBootId: "boot-id-0001",
      processGroup: options.liveUnrelatedPid,
    })
  }
  const killedPids: Array<{ readonly method: "wsl-pg" | "taskkill"; readonly pid: number }> = []
  const spawnedWorkers: Array<FakeChildHandles> = []
  const pathSafetyErrors = new Map<string, string>()
  if (options?.unsafePath) {
    pathSafetyErrors.set(options.unsafePath.path, options.unsafePath.reason)
  }
  const queue = options?.scenarioQueue ? [...options.scenarioQueue] : []
  let nextPid = 51000

  const dataRootWin = "C:\\Users\\tester\\AppData\\Local\\OpenAgent\\sidecar-data"
  const dataRootLinux = "/home/openagent/.local/share/openagent-freehand"
  const cwdLinux = "/home/openagent/fixtures/empty-cwd"

  const deps: WorkerDependencies = {
    clock,
    baseEnv: options?.baseEnv ?? {
      SYSTEMROOT: "C:\\Windows",
      COMSPEC: "C:\\Windows\\System32\\cmd.exe",
      TEMP: "C:\\Users\\tester\\AppData\\Local\\Temp",
      WSLENV: "OPENAI_API_KEY/u",
      HTTP_PROXY: "http://127.0.0.1:9999",
      OPENAI_API_KEY: SYNTHETIC_PROVIDER_SECRETS.openai,
      ANTHROPIC_API_KEY: SYNTHETIC_PROVIDER_SECRETS.anthropic,
      GEMINI_API_KEY: SYNTHETIC_PROVIDER_SECRETS.gemini,
      BIFROST_VIRTUAL_KEY: SYNTHETIC_PROVIDER_SECRETS.poisonedGlobalKey,
      DOCKER_HOST: "tcp://127.0.0.1:2375",
      OPENAGENT_SIDECAR_TOKEN: SYNTHETIC_HOST_SESSION_SECRET,
      OPENAGENT_BRIDGE_MODE: "0",
    },
    loadTrustedManifest: async () => ({
      manifest,
      manifestJson,
      manifestSha256,
    }),
    verifyFilesystemAndOwnership: async (req) => {
      for (const [badPath, reason] of pathSafetyErrors.entries()) {
        if (badPath === req.windowsDataRoot || badPath === req.linuxDataRoot || badPath === req.linuxCwd) {
          throw new Error(reason)
        }
      }
      if (req.linuxUser === "root" || req.linuxUser === "0") {
        throw new Error("WSL worker user must not be root")
      }
    },
    verifyInstallationArtifacts: async (checkedManifest) => {
      if (checkedManifest.upstreamCommit !== "67a968330f376e5b3791e2778caf27cd908c5781") {
        throw new Error("Pinned commit mismatch")
      }
      if (checkedManifest.freehandVersion !== "0.1.5") {
        throw new Error("Pinned version mismatch")
      }
      if (checkedManifest.workerSha256 !== TEST_DIGEST_A) {
        throw new Error("worker.py sha256 mismatch")
      }
      if (checkedManifest.requirementsSha256 !== TEST_DIGEST_B) {
        throw new Error("requirements.lock.txt sha256 mismatch")
      }
      if (checkedManifest.executables.freehandEntry.sha256 !== TEST_DIGEST_A) {
        throw new Error("freehandEntry executable sha256 mismatch")
      }
    },
    leaseStore: {
      acquire: async (homeKey, generation) => {
        if (leaseLocks.has(homeKey)) {
          return { acquired: false as const, reason: "Active exclusive OS lease held by another owner" }
        }
        leaseLocks.add(homeKey)
        const ownerPid = nextPid++
        const ownerBirth = "2026-12-14T10:00:00.000Z"
        liveProcesses.set(ownerPid, { pid: ownerPid, birthTime: ownerBirth, wslBootId: "boot-id-0001", processGroup: ownerPid })
        const release = tracker.register({
          kind: "handle",
          label: `lease:${homeKey}:${generation}`,
          release: () => {
            leaseLocks.delete(homeKey)
            liveProcesses.delete(ownerPid)
          },
        })
        return {
          acquired: true as const,
          owner: { pid: ownerPid, birthTime: ownerBirth },
          release: async () => {
            await release()
          },
        }
      },
      readRecovery: async (homeKey) => recoveryRecords.get(homeKey) ?? null,
      writeRecovery: async (homeKey, record) => {
        recoveryRecords.set(homeKey, structuredClone(record))
      },
      deleteRecovery: async (homeKey) => {
        recoveryRecords.delete(homeKey)
      },
      inspectProcess: async (target) => liveProcesses.get(target.pid) ?? null,
      terminateLinuxGroup: async (_distro, _user, processGroup) => {
        killedPids.push({ method: "wsl-pg", pid: processGroup })
        for (const w of spawnedWorkers) {
          if (w.processGroup === processGroup) {
            w.forceTerminate("wsl-pg")
          }
        }
        liveProcesses.delete(processGroup)
      },
      terminateWindowsTree: async (pid) => {
        killedPids.push({ method: "taskkill", pid })
        for (const w of spawnedWorkers) {
          if (w.pid === pid) {
            w.forceTerminate("taskkill")
          }
        }
        liveProcesses.delete(pid)
      },
    },
    spawnWorkerProcess: (spawnSpec) => {
      const scenario = queue.shift() ?? options?.scenario ?? { kind: "healthy" }
      const pid = nextPid++
      const fake = createControllableFakeWorker(spawnSpec.argv, spawnSpec.env, {
        pid,
        birthTime: "2026-12-14T10:00:01.000Z",
        wslBootId: "boot-id-0001",
        processGroup: pid,
        scenario,
        clock,
      })
      spawnedWorkers.push(fake)
      liveProcesses.set(pid, {
        pid: fake.pid,
        birthTime: fake.birthTime,
        wslBootId: fake.wslBootId,
        processGroup: fake.processGroup,
      })
      void fake.exitPromise.then(() => {
        liveProcesses.delete(fake.pid)
      })
      return {
        pid: fake.pid,
        birthTime: fake.birthTime,
        wslBootId: fake.wslBootId,
        processGroup: fake.processGroup,
        stdin: fake.stdin,
        stdout: fake.stdout,
        stderr: fake.stderr,
        exitPromise: fake.exitPromise,
      }
    },
  }

  const config: WorkerConfigInput = {
    manifestPath: "C:\\ProgramData\\OpenAgent\\freehand\\manifest.v1.json",
    trustedManifestPinSha256: manifestSha256,
    distro: "Ubuntu",
    user: "openagent",
    dataRoot: { windows: dataRootWin, linux: dataRootLinux },
    homeId: "worker-home-01",
    cwd: cwdLinux,
    connectionId: null,
    pinnedModel: null,
    handshakeOnly: true,
    timeouts: {
      startupMs: 15_000,
      gracefulExitMs: 2_000,
      forcedCleanupMs: 3_000,
      stallMs: 4_000,
    },
  }

  return {
    clock,
    tracker,
    manifest,
    manifestSha256,
    leaseLocks,
    recoveryRecords,
    liveProcesses,
    killedPids,
    spawnedWorkers,
    pathSafetyErrors,
    deps,
    config,
  }
}

const trackers: Array<ResourceTracker> = []

afterEach(async () => {
  while (trackers.length > 0) {
    const t = trackers.pop()
    if (t) {
      await t.disposeAll()
    }
  }
})

describe("P · Freehand worker supervision contract (014 US1)", () => {
  test("validates closed InstallationManifest v1 and WorkerConfig bounds strictly", () => {
    const manifest = makeFixtureManifest()
    expect(parseInstallationManifest(manifest).freehandVersion).toBe("0.1.5")

    expect(() => parseInstallationManifest({ ...manifest, extraField: true })).toThrow()
    expect(() => parseInstallationManifest({ ...manifest, upstreamCommit: "deadbeef".repeat(5) })).toThrow()
    expect(() => parseInstallationManifest({ ...manifest, freehandVersion: "0.1.6" })).toThrow()
    expect(() => parseInstallationManifest({ ...manifest, workerSha256: "INVALID" })).toThrow()

    const env = createMockHarnessEnv()
    trackers.push(env.tracker)
    const parsed = parseWorkerConfig(env.config)
    expect(parsed.handshakeOnly).toBe(true)
    expect(() => parseWorkerConfig({ ...env.config, user: "root" })).toThrow()
    expect(() => parseWorkerConfig({ ...env.config, cwd: "/home/openagent/.local/share/openagent-freehand/worker-home-01/sub" })).toThrow()
    expect(() => parseWorkerConfig({ ...env.config, handshakeOnly: false, connectionId: null, pinnedModel: null })).toThrow()
    expect(() => parseWorkerConfig({ ...env.config, timeouts: { startupMs: 0, gracefulExitMs: 2000, forcedCleanupMs: 3000, stallMs: 4000 } })).toThrow()
  })

  test("completes 10 clean start/stop cycles, strips env sentinels, verifies handshakeOnly prompt denial, and leaves zero residual handles", async () => {
    const env = createMockHarnessEnv({ scenario: { kind: "healthy" } })
    trackers.push(env.tracker)

    for (let i = 0; i < 10; i++) {
      const worker = await startWorker(env.config, env.deps)
      expect(worker.state).toBe("ready")
      expect(worker.identity.protocolVersion).toBe(1)
      expect(worker.identity.agentInfo).toEqual({ name: "freehand", version: "0.1.5" })
      expect(worker.identity.loadSession).toBe(true)

      const spawned = env.spawnedWorkers[i]!
      expect(spawned.envSnapshot.OPENAGENT_BRIDGE_MODE).toBe("1")
      expect(spawned.envSnapshot.OPENAI_API_KEY).toBeUndefined()
      expect(spawned.envSnapshot.ANTHROPIC_API_KEY).toBeUndefined()
      expect(spawned.envSnapshot.GEMINI_API_KEY).toBeUndefined()
      expect(spawned.envSnapshot.BIFROST_VIRTUAL_KEY).toBeUndefined()
      expect(spawned.envSnapshot.DOCKER_HOST).toBeUndefined()
      expect(spawned.envSnapshot.WSLENV).toBeUndefined()
      expect(spawned.envSnapshot.HTTP_PROXY).toBeUndefined()
      expect(spawned.envSnapshot.OPENAGENT_SIDECAR_TOKEN).toBeUndefined()
      expect(spawned.receivedStartupRecords[0]?.mode).toBe("handshakeOnly")

      await expect(
        worker.sessionPrompt({ sessionId: "fake-session-1", prompt: [{ type: "text", text: "hi" }] }),
      ).rejects.toMatchObject({ category: "MODE_VIOLATION" })

      const stopFirst = await worker.stop()
      const stopSecond = await worker.stop()
      expect(stopFirst.status).toBe("stopped")
      expect(stopFirst).toEqual(stopSecond)
      expect(await worker.closed).toEqual(stopFirst)
      expect(env.leaseLocks.size).toBe(0)
      expect(env.recoveryRecords.size).toBe(0)
      expect(env.liveProcesses.size).toBe(0)
    }

    env.tracker.assertAllReleased()
    expect(env.clock.pendingTimerCount()).toBe(0)
  })

  test("rejects manifest pin tampering, swapped executables, wrong commit/version, and unsafe home permissions", async () => {
    const badPin = createMockHarnessEnv()
    trackers.push(badPin.tracker)
    await expect(
      startWorker({ ...badPin.config, trustedManifestPinSha256: "0".repeat(64) }, badPin.deps),
    ).rejects.toMatchObject({ category: "UNSAFE_INSTALLATION" })

    const swappedExe = createMockHarnessEnv({
      manifestOverrides: {
        executables: {
          ...makeFixtureManifest().executables,
          freehandEntry: { path: "/home/openagent/freehand-venv/bin/freehand", sha256: TEST_DIGEST_E },
        },
      },
    })
    trackers.push(swappedExe.tracker)
    await expect(startWorker(swappedExe.config, swappedExe.deps)).rejects.toMatchObject({
      category: "UNSAFE_INSTALLATION",
    })

    const workerDrift = createMockHarnessEnv({ manifestOverrides: { workerSha256: TEST_DIGEST_E } })
    trackers.push(workerDrift.tracker)
    await expect(startWorker(workerDrift.config, workerDrift.deps)).rejects.toMatchObject({
      category: "UNSAFE_INSTALLATION",
    })

    const lockDrift = createMockHarnessEnv({ manifestOverrides: { requirementsSha256: TEST_DIGEST_E } })
    trackers.push(lockDrift.tracker)
    await expect(startWorker(lockDrift.config, lockDrift.deps)).rejects.toMatchObject({
      category: "UNSAFE_INSTALLATION",
    })

    const unsafeHome = createMockHarnessEnv({
      unsafePath: {
        path: "C:\\Users\\tester\\AppData\\Local\\OpenAgent\\sidecar-data",
        reason: "ACL grants write access to Users group",
      },
    })
    trackers.push(unsafeHome.tracker)
    await expect(startWorker(unsafeHome.config, unsafeHome.deps)).rejects.toMatchObject({
      category: "UNSAFE_HOME",
    })
  })

  test("denies competing owners, recovers verified dead orphans, and refuses PID-reuse takeover", async () => {
    const busyEnv = createMockHarnessEnv({ scenario: { kind: "healthy" } })
    trackers.push(busyEnv.tracker)
    const worker = await startWorker(busyEnv.config, busyEnv.deps)
    await expect(startWorker(busyEnv.config, busyEnv.deps)).rejects.toMatchObject({
      category: "OWNERSHIP_CONFLICT",
    })
    await worker.stop()

    // Verified dead owner with surviving WSL orphan group is swept safely before new start
    const orphanEnv = createMockHarnessEnv({ scenario: { kind: "healthy" } })
    trackers.push(orphanEnv.tracker)
    orphanEnv.liveProcesses.set(88001, {
      pid: 88001,
      birthTime: "2026-12-14T09:50:00.000Z",
      wslBootId: "boot-id-0001",
      processGroup: 88001,
    })
    orphanEnv.recoveryRecords.set("worker-home-01", {
      schemaVersion: 1,
      homeId: "worker-home-01",
      generation: "gen-old-dead",
      owner: { pid: 77001, birthTime: "2026-12-14T09:49:00.000Z" },
      children: [
        {
          platform: "linux",
          pid: 88001,
          birthTime: "2026-12-14T09:50:00.000Z",
          wslBootId: "boot-id-0001",
          processGroup: 88001,
        },
      ],
    })
    const recovered = await startWorker(orphanEnv.config, orphanEnv.deps)
    expect(orphanEnv.killedPids.some((k) => k.method === "wsl-pg" && k.pid === 88001)).toBe(true)
    await recovered.stop()

    // Reused PID (birthTime mismatch) MUST NOT be killed and MUST block takeover
    const pidReuseEnv = createMockHarnessEnv({ liveUnrelatedPid: 99001 })
    trackers.push(pidReuseEnv.tracker)
    pidReuseEnv.recoveryRecords.set("worker-home-01", {
      schemaVersion: 1,
      homeId: "worker-home-01",
      generation: "gen-stale-reused",
      owner: { pid: 99001, birthTime: "2026-12-14T09:00:00.000Z" },
      children: [],
    })
    await expect(startWorker(pidReuseEnv.config, pidReuseEnv.deps)).rejects.toMatchObject({
      category: "OWNERSHIP_CONFLICT",
    })
    expect(pidReuseEnv.killedPids.length).toBe(0)
    expect(pidReuseEnv.liveProcesses.has(99001)).toBe(true)
  })

  test("rejects malformed identity, silent startup timeout, startup abort, early crash, and missing bridge guard", async () => {
    const badIdentity = createMockHarnessEnv({
      scenario: {
        kind: "malformed-identity",
        payload: JSON.stringify({
          jsonrpc: "2.0",
          id: 1,
          result: { protocolVersion: 2, agentInfo: { name: "other", version: "0.0.1" }, agentCapabilities: { loadSession: false } },
        }),
      },
    })
    trackers.push(badIdentity.tracker)
    await expect(startWorker(badIdentity.config, badIdentity.deps)).rejects.toMatchObject({
      category: "BAD_HANDSHAKE",
    })
    expect(badIdentity.leaseLocks.size).toBe(0)

    const silentEnv = createMockHarnessEnv({ scenario: { kind: "silent-startup" } })
    trackers.push(silentEnv.tracker)
    const startupPromise = startWorker(silentEnv.config, silentEnv.deps)
    await silentEnv.clock.waitForPendingTimer()
    silentEnv.clock.advance(15_001)
    await expect(startupPromise).rejects.toMatchObject({ category: "STARTUP_TIMEOUT" })
    expect(silentEnv.leaseLocks.size).toBe(0)

    const abortEnv = createMockHarnessEnv({ scenario: { kind: "silent-startup" } })
    trackers.push(abortEnv.tracker)
    const ac = new AbortController()
    const abortPromise = startWorker(abortEnv.config, abortEnv.deps, ac.signal)
    await abortEnv.clock.waitForPendingTimer()
    ac.abort(new Error("user cancelled startup"))
    await expect(abortPromise).rejects.toMatchObject({ category: "CANCELLED" })
    expect(abortEnv.leaseLocks.size).toBe(0)

    const crashEnv = createMockHarnessEnv({
      scenario: { kind: "early-exit", code: 42, stderrText: `secret=${SYNTHETIC_PROVIDER_SECRETS.openai}\n` },
    })
    trackers.push(crashEnv.tracker)
    await expect(startWorker(crashEnv.config, crashEnv.deps)).rejects.toMatchObject({
      category: "WORKER_CRASH",
    })

    const missingGuardEnv = createMockHarnessEnv({ scenario: { kind: "missing-bridge-mode-guard" } })
    trackers.push(missingGuardEnv.tracker)
    await expect(startWorker(missingGuardEnv.config, missingGuardEnv.deps)).rejects.toMatchObject({
      category: "WORKER_CRASH",
    })
  })

  test("bounds stderr diagnostic ring to 64 KiB and redacts split synthetic secrets", async () => {
    const secretA = assertSyntheticCredential(SYNTHETIC_PROVIDER_SECRETS.openai, "openai")
    const secretB = assertSyntheticCredential(SYNTHETIC_HOST_SESSION_SECRET, "hostSecret")
    const env = createMockHarnessEnv({
      scenario: {
        kind: "diagnostic-flood",
        totalBytes: 256 * 1024,
        splitSecrets: [secretA, secretB],
      },
    })
    trackers.push(env.tracker)

    const worker = await startWorker(env.config, env.deps)
    await Promise.resolve()
    await new Promise((r) => setTimeout(r, 20))
    const serialized = JSON.stringify(worker.diagnostics)
    expect(Buffer.byteLength(serialized, "utf8")).toBeLessThanOrEqual(64 * 1024)
    expect(findLeakedSentinels(serialized, [secretA, secretB])).toEqual([])
    expect(worker.diagnostics.length).toBeGreaterThan(0)
    await worker.stop()
  })

  test("escalates ignored EOF to WSL process-group kill and Windows taskkill /T /F within grace+forced deadlines", async () => {
    const env = createMockHarnessEnv({ scenario: { kind: "ignore-eof" } })
    trackers.push(env.tracker)

    const worker = await startWorker(env.config, env.deps)
    const stopPromise = worker.stop()
    await env.clock.waitForPendingTimer()
    env.clock.advance(2_000)
    await env.clock.waitForPendingTimer()
    env.clock.advance(3_000)
    const outcome = await stopPromise
    expect(outcome.status).toBe("stopped")
    expect(outcome.cleanupVerified).toBe(true)
    expect(env.killedPids.some((k) => k.method === "wsl-pg")).toBe(true)
    expect(env.killedPids.some((k) => k.method === "taskkill")).toBe(true)
    expect(env.leaseLocks.size).toBe(0)
    expect(env.liveProcesses.size).toBe(0)
    expect(env.clock.pendingTimerCount()).toBe(0)
  })
})

const wslOptInTest = process.env.OPENAGENT_TEST_FREEHAND_WSL === "1" ? test : test.skip
wslOptInTest(
  "P WSL2 worker lifecycle",
  async () => {
      const testRoot = mkdtempSync(join(tmpdir(), "openagent-014-p-wsl-"))
      const tracker = new ResourceTracker()
      tracker.trackTempDir(testRoot)
      trackers.push(tracker)

      // Launch a separate unrelated Windows process that must never be touched by worker cleanup
      const unrelated = spawn("powershell.exe", ["-NoProfile", "-Command", "Start-Sleep -Seconds 30"], {
        windowsHide: true,
        stdio: "ignore",
      })
      const unrelatedPid = unrelated.pid ?? 0
      expect(unrelatedPid).toBeGreaterThan(0)
      tracker.register({
        kind: "process",
        label: `unrelated-${unrelatedPid}`,
        release: () => {
          try {
            execFileSync("C:\\Windows\\System32\\taskkill.exe", ["/PID", String(unrelatedPid), "/T", "/F"], {
              windowsHide: true,
              stdio: "ignore",
            })
          } catch (error: unknown) {
            void error
          }
        },
      })

      // Probe current WSL Ubuntu user & manifest files for real P run
      const uidOut = execFileSync("C:\\Windows\\System32\\wsl.exe", ["-d", "Ubuntu", "--exec", "/usr/bin/id", "-u"], {
        encoding: "utf8",
        windowsHide: true,
      }).trim()
      if (uidOut === "0") {
        throw new Error("Opt-in P WSL2 worker lifecycle requires a non-root WSL2 Ubuntu user (got uid=0)")
      }
      const whoamiOut = execFileSync("C:\\Windows\\System32\\wsl.exe", ["-d", "Ubuntu", "--exec", "/usr/bin/id", "-un"], {
        encoding: "utf8",
        windowsHide: true,
      }).trim()

      const linuxBase = execFileSync(
        "C:\\Windows\\System32\\wsl.exe",
        ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", "mktemp -d /tmp/openagent-014-p-XXXXXX"],
        { encoding: "utf8", windowsHide: true },
      ).trim()
      const linuxCwd = `${linuxBase}/cwd`
      const linuxData = `${linuxBase}/data`
      execFileSync(
        "C:\\Windows\\System32\\wsl.exe",
        ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", `mkdir -p '${linuxCwd}' '${linuxData}' && chmod 700 '${linuxData}'`],
        { windowsHide: true },
      )
      tracker.register({
        kind: "tempDir",
        label: linuxBase,
        release: () => {
          execFileSync(
            "C:\\Windows\\System32\\wsl.exe",
            ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", `rm -rf '${linuxBase}'`],
            { windowsHide: true, stdio: "ignore" },
          )
        },
      })

      const workerPyPath = join(REPO_ROOT, "integrations", "freehand", "worker.py")
      const lockTxtPath = join(REPO_ROOT, "integrations", "freehand", "requirements.lock.txt")
      const leasePs1Path = join(REPO_ROOT, "integrations", "freehand", "worker_lease.ps1")
      const manifestPath = join(testRoot, "manifest.v1.json")
      const wslWorkerPy = `/mnt/c/${workerPyPath.slice(3).replaceAll("\\", "/")}`
      const wslLockTxt = `/mnt/c/${lockTxtPath.slice(3).replaceAll("\\", "/")}`
      const pyBin = execFileSync(
        "C:\\Windows\\System32\\wsl.exe",
        ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", "readlink -f ~/freehand-venv/bin/python"],
        { encoding: "utf8", windowsHide: true },
      ).trim()
      const fhBin = execFileSync(
        "C:\\Windows\\System32\\wsl.exe",
        ["-d", "Ubuntu", "--exec", "/usr/bin/bash", "-lc", "readlink -f ~/freehand-venv/bin/freehand"],
        { encoding: "utf8", windowsHide: true },
      ).trim()

      const wslSha = (p: string): string =>
        execFileSync(
          "C:\\Windows\\System32\\wsl.exe",
          ["-d", "Ubuntu", "--exec", "/usr/bin/sha256sum", p],
          { encoding: "utf8", windowsHide: true },
        ).trim().split(/\s+/)[0] ?? ""

      const manifest: InstallationManifestV1 = {
        schemaVersion: 1,
        upstreamCommit: "67a968330f376e5b3791e2778caf27cd908c5781",
        freehandVersion: "0.1.5",
        workerSha256: sha256Hex(readFileSync(workerPyPath)),
        requirementsSha256: sha256Hex(readFileSync(lockTxtPath)),
        executables: {
          wsl: { path: "C:\\Windows\\System32\\wsl.exe", sha256: sha256Hex(readFileSync("C:\\Windows\\System32\\wsl.exe")) },
          taskkill: { path: "C:\\Windows\\System32\\taskkill.exe", sha256: sha256Hex(readFileSync("C:\\Windows\\System32\\taskkill.exe")) },
          leaseInterpreter: {
            path: "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
            sha256: sha256Hex(readFileSync("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe")),
          },
          linuxInterpreter: { path: pyBin, sha256: wslSha(pyBin) },
          freehandEntry: { path: fhBin, sha256: wslSha(fhBin) },
        },
        files: {
          [leasePs1Path]: sha256Hex(readFileSync(leasePs1Path)),
          [wslWorkerPy]: sha256Hex(readFileSync(workerPyPath)),
          [wslLockTxt]: sha256Hex(readFileSync(lockTxtPath)),
        },
      }
      const manifestRaw = JSON.stringify(manifest, null, 2)
      writeFileSync(manifestPath, manifestRaw, "utf8")
      const manifestPin = sha256Hex(manifestRaw)

      const config: WorkerConfigInput = {
        manifestPath,
        trustedManifestPinSha256: manifestPin,
        distro: "Ubuntu",
        user: whoamiOut,
        dataRoot: { windows: join(testRoot, "win-data"), linux: linuxData },
        homeId: "wsl-p-home",
        cwd: linuxCwd,
        connectionId: null,
        pinnedModel: null,
        handshakeOnly: true,
      }

      for (let i = 0; i < 10; i++) {
        const w = await startWorker(config)
        expect(w.identity).toEqual({
          protocolVersion: 1,
          agentInfo: { name: "freehand", version: "0.1.5" },
          loadSession: true,
        })
        await expect(startWorker(config)).rejects.toMatchObject({ category: "OWNERSHIP_CONFLICT" })
        const out = await w.stop()
        expect(out.status).toBe("stopped")
        expect(out.cleanupVerified).toBe(true)
      }

      // Confirm unrelated Windows process is still running
      expect(() => process.kill(unrelatedPid, 0)).not.toThrow()
    },
    300_000,
  )
