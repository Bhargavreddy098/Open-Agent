import { afterAll, describe, expect, spyOn, test } from "bun:test"
import { execFileSync } from "node:child_process"
import { existsSync, mkdirSync, mkdtempSync, promises as fs, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import {
  DockerSandboxBackend,
  findDockerExecutableOnPath,
} from "../../src/sandbox/docker.ts"
import {
  createToolchainSecurityPolicy,
  SandboxError,
  SandboxErrorCode,
} from "../../src/sandbox/backend.ts"
import { SandboxManager } from "../../src/sandbox/manager.ts"

const dockerExecutable = findDockerExecutableOnPath()
if (dockerExecutable === undefined) {
  throw new Error(
    "Feature 007 Kiri integration requires a docker CLI on PATH (host bootstrap uses findDockerExecutableOnPath)",
  )
}

const testTempBase = mkdtempSync(join(tmpdir(), "openagent-kiri-int-"))
const authorizedRoot = join(testTempBase, "authorized-workspace")
const junctionRoot = join(testTempBase, "junction-root")
const outsideCanaryDir = join(testTempBase, "host-canary-outside")
mkdirSync(authorizedRoot, { recursive: true })
mkdirSync(junctionRoot, { recursive: true })
mkdirSync(outsideCanaryDir, { recursive: true })
writeFileSync(join(authorizedRoot, "authorized.txt"), "AUTHORIZED_WORKSPACE_OK", "utf8")
writeFileSync(join(outsideCanaryDir, "host-secret.txt"), "HOST_CANARY_DO_NOT_READ", "utf8")

const junctionPath = join(junctionRoot, "outside-junction")
symlinkSync(outsideCanaryDir, junctionPath, process.platform === "win32" ? "junction" : "dir")

const policy = createToolchainSecurityPolicy()
const backend = new DockerSandboxBackend("kiri", {
  image: policy.image,
  authorizedWorkspaceRoot: authorizedRoot,
  dockerExecutable,
})
const manager = new SandboxManager(backend, policy)

const junctionBackend = new DockerSandboxBackend("kiri", {
  image: policy.image,
  authorizedWorkspaceRoot: junctionRoot,
  dockerExecutable,
})
const junctionManager = new SandboxManager(junctionBackend, policy)

const runPrefix = `kiri-it-${Date.now().toString(36)}`
const createdRunIds: Array<string> = []

afterAll(async () => {
  for (const runId of createdRunIds) {
    try {
      await manager.disposeRun(runId)
    } catch (err: unknown) {
      console.error(`Cleanup error for ${runId}:`, err)
    }
  }
  rmSync(testTempBase, { recursive: true, force: true })
})

describe("Feature 007 Real Kiri Integration Verification", () => {
  test("remediation verifies both temporary mounts and allows a single provision per run", async () => {
    await manager.initialize()
    const runId = `${runPrefix}-unique`
    createdRunIds.push(runId)
    const provisioning = manager.provisionRun(runId, authorizedRoot)
    const duplicate = manager.provisionRun(runId, authorizedRoot)
    const [first, second] = await Promise.allSettled([provisioning, duplicate])
    expect(first.status).toBe("fulfilled")
    expect(second).toMatchObject({ status: "rejected", reason: { code: SandboxErrorCode.PolicyViolation } })
    const result = await manager.executeInRun(runId, ["/bin/cat", "/proc/mounts"])
    expect(result.exitCode).toBe(0)
    const usage = await manager.executeInRun(runId, ["/bin/df", "-k", "/tmp", "/var/tmp"])
    expect(usage.exitCode).toBe(0)
    for (const [mountPoint, limit] of [["/tmp", 65536], ["/var/tmp", 32768]] as const) {
      const entry = result.stdout.split("\n").find((line) => line.split(/\s+/)[1] === mountPoint)
      expect(entry?.split(/\s+/)[2]).toBe("tmpfs")
      expect(entry?.split(/\s+/)[3]?.split(",")).toEqual(expect.arrayContaining(["rw", "nosuid", "nodev", "noexec"]))
      const blocks = usage.stdout.split("\n").map((line) => line.trim().split(/\s+/)).find((row) => row[5] === mountPoint)
      const capacity = Number(blocks?.[1])
      expect(capacity).toBeGreaterThan(0)
      expect(capacity).toBeLessThanOrEqual(limit)
    }
    await manager.disposeRun(runId)
  }, 60_000)

  test("remediation requires a new backend when the workspace directory is replaced", async () => {
    const workspace = join(testTempBase, "replaceable-workspace")
    mkdirSync(workspace)
    const localBackend = new DockerSandboxBackend("kiri", { authorizedWorkspaceRoot: workspace, dockerExecutable })
    const localManager = new SandboxManager(localBackend, policy)
    const runId = `${runPrefix}-replaced`
    await localManager.initialize()
    renameSync(workspace, `${workspace}-old`)
    symlinkSync(authorizedRoot, workspace, process.platform === "win32" ? "junction" : "dir")
    try {
      await expect(localManager.provisionRun(runId, workspace)).rejects.toMatchObject({
        code: SandboxErrorCode.PolicyViolation,
      })
    } finally {
      await localManager.disposeRun(runId)
    }
  }, 60_000)

  test.skipIf(process.platform !== "win32")("remediation pins the live snapshot source while staging", async () => {
    const workspace = join(authorizedRoot, "held-workspace")
    mkdirSync(workspace)
    writeFileSync(join(workspace, "held.txt"), "opened workspace")
    const runId = `${runPrefix}-held`
    createdRunIds.push(runId)
    await manager.initialize()
    const write = fs.writeFile.bind(fs)
    const scan = spyOn(fs, "writeFile")
    let checked = false
    scan.mockImplementation(async (file, content, options) => {
      await write(file, content, options)
      if (!checked && typeof file === "string" && file.endsWith("held.txt")) {
        expect(() => renameSync(workspace, `${workspace}-renamed`)).toThrow()
        checked = true
      }
    })
    try {
      await manager.provisionRun(runId, workspace)
      expect(checked).toBe(true)
    } finally {
      scan.mockRestore()
    }
    const result = await manager.executeInRun(runId, ["/bin/cat", "/workspace/held.txt"])
    expect(result.stdout).toBe("opened workspace")
    await manager.disposeRun(runId)
  }, 60_000)

  test("remediation expires a live idle sandbox within the lifetime budget", async () => {
    const shortLived = new SandboxManager(backend, { ...policy, sandboxTimeoutMs: 1000 })
    const runId = `${runPrefix}-lifetime`
    await shortLived.initialize()
    try {
      await shortLived.provisionRun(runId, authorizedRoot)
      const deadline = Date.now() + 4000
      let status = await shortLived.getRunStatus(runId)
      while (status.status !== "disposed" && Date.now() < deadline) {
        await Bun.sleep(25)
        status = await shortLived.getRunStatus(runId)
      }
      expect(status.status).toBe("disposed")
      expect(Date.now()).toBeLessThanOrEqual(deadline)
      await expect(shortLived.executeInRun(runId, ["/bin/true"])).rejects.toMatchObject({
        code: SandboxErrorCode.TimeoutExceeded,
      })
    } finally {
      await shortLived.disposeRun(runId)
    }
  }, 60_000)

  test("remediation waits for verified provisioning to unwind on cancellation", async () => {
    const gatedBackend = new DockerSandboxBackend("kiri", {
      image: policy.image,
      authorizedWorkspaceRoot: authorizedRoot,
      dockerExecutable,
    })
    const gatedManager = new SandboxManager(gatedBackend, policy)
    await gatedManager.initialize()
    const provision = gatedBackend.provision.bind(gatedBackend)
    const entered = Promise.withResolvers<void>()
    const release = Promise.withResolvers<void>()
    gatedBackend.provision = async (options) => {
      try {
        const result = await provision(options)
        entered.resolve()
        await release.promise
        return result
      } catch (err: unknown) {
        entered.reject(err)
        throw err
      }
    }
    const runId = `${runPrefix}-pending`
    const pending = gatedManager.provisionRun(runId, authorizedRoot)
    const settled = Promise.allSettled([pending])
    try {
      await entered.promise
      const cancelled = gatedManager.cancelRun(runId)
      const status = gatedManager.getRunStatus(runId)
      release.resolve()
      await cancelled
      expect((await status).status).toBe("failed")
      expect((await settled)[0]).toMatchObject({ status: "rejected", reason: { code: SandboxErrorCode.Disposed } })
      expect((await gatedManager.getRunStatus(runId)).status).toBe("disposed")
    } finally {
      release.resolve()
      await gatedManager.disposeRun(runId)
    }
  }, 60_000)

  test("1. Kiri engine is available and enforces all 10 runtime capability probes", async () => {
    await manager.initialize()
    expect(await manager.isEngineAvailable()).toBe(true)

    const probes = await manager.verifyAllCapabilities()
    expect(probes.length).toBe(10)
    expect(probes.filter((probe) => !probe.enforced)).toEqual([])
  }, 60_000)

  test("2. provisioned container enforces UID/GID, caps, no-new-privs, seccomp, cgroups, network, ro root, writable working copy, and rw /tmp persistence", async () => {
    const runId = `${runPrefix}-sec`
    createdRunIds.push(runId)
    const { identity } = await manager.provisionRun(runId, authorizedRoot)

    // Reuse same container across multiple commands and verify /tmp persistence
    const idRes = await manager.executeInRun(runId, ["/usr/bin/id"])
    expect(idRes.exitCode).toBe(0)
    expect(idRes.stdout).toContain("uid=1000")
    expect(idRes.stdout).toContain("gid=1000")

    const statusRes = await manager.executeInRun(runId, [
      "/bin/grep",
      "-E",
      "^(Uid|Gid|NoNewPrivs|CapInh|CapPrm|CapEff|CapBnd|CapAmb|Seccomp|Seccomp_filters):",
      "/proc/self/status",
    ])
    expect(statusRes.exitCode).toBe(0)
    expect(statusRes.stdout).toMatch(/NoNewPrivs:\s+1/)
    expect(statusRes.stdout).toMatch(/CapEff:\s+0000000000000000/)
    expect(statusRes.stdout).toMatch(/CapBnd:\s+0000000000000000/)
    expect(statusRes.stdout).toMatch(/Seccomp:\s+2/)
    expect(statusRes.stdout).toMatch(/Seccomp_filters:\s+[1-9]/)

    const cgroupRes = await manager.executeInRun(runId, [
      "/bin/cat",
      "/sys/fs/cgroup/memory.max",
      "/sys/fs/cgroup/cpu.max",
      "/sys/fs/cgroup/pids.max",
    ])
    expect(cgroupRes.exitCode).toBe(0)
    expect(cgroupRes.stdout).toContain("536870912")
    expect(cgroupRes.stdout).toContain("50000 100000")
    expect(cgroupRes.stdout).toContain("256")

    // The host-owned working copy is readable and writable inside the container.
    const wsRead = await manager.executeInRun(runId, ["/bin/cat", "/workspace/authorized.txt"])
    expect(wsRead.exitCode).toBe(0)
    expect(wsRead.stdout).toBe("AUTHORIZED_WORKSPACE_OK")

    const wsWrite = await manager.executeInRun(runId, ["/bin/touch", "/workspace/write-ok"])
    expect(wsWrite.exitCode).toBe(0)
    const wsList = await manager.executeInRun(runId, ["/bin/ls", "/workspace/write-ok"])
    expect(wsList.exitCode).toBe(0)

    const rootWrite = await manager.executeInRun(runId, ["/bin/touch", "/root-write-fail"])
    expect(rootWrite.exitCode).not.toBe(0)
    expect(rootWrite.stderr).toContain("Read-only file system")

    // /tmp persists between separate executeInRun calls in the same run
    const writeTmp = await manager.executeInRun(runId, [
      "/bin/sh",
      "-c",
      "echo 'RUN_TMP_PERSISTED' > /tmp/run-state.txt",
    ])
    expect(writeTmp.exitCode).toBe(0)

    const readTmp = await manager.executeInRun(runId, ["/bin/cat", "/tmp/run-state.txt"])
    expect(readTmp.exitCode).toBe(0)
    expect(readTmp.stdout).toBe("RUN_TMP_PERSISTED")

    // Same containerId remains active until disposed
    const st = await manager.getRunStatus(runId)
    expect(st.containerId).toBe(identity.containerId)
    expect(st.status).toBe("running")

    await manager.disposeRun(runId)
    const afterDispose = await manager.getRunStatus(runId)
    expect(afterDispose.status).toBe("disposed")
    expect(existsSync(join(authorizedRoot, "write-ok"))).toBe(false)
  }, 60_000)

  test("3. independent runs are isolated and unauthorized junction/traversal mounts are rejected", async () => {
    const runA = `${runPrefix}-a`
    const runB = `${runPrefix}-b`
    createdRunIds.push(runA, runB)

    const pA = await manager.provisionRun(runA, authorizedRoot)
    const pB = await manager.provisionRun(runB, authorizedRoot)
    expect(pA.identity.containerId).not.toBe(pB.identity.containerId)

    const wA = await manager.executeInRun(runA, [
      "/bin/sh",
      "-c",
      "echo SECRET_A > /tmp/only-in-a.txt",
    ])
    expect(wA.exitCode).toBe(0)

    const rB = await manager.executeInRun(runB, ["/bin/cat", "/tmp/only-in-a.txt"])
    expect(rB.exitCode).not.toBe(0)

    // Reject Windows junction / symlink escape into outsideCanaryDir
    await junctionManager.initialize()
    expect(await junctionManager.isEngineAvailable()).toBe(true)
    await expect(
      junctionManager.provisionRun(`${runPrefix}-escape`, junctionPath),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })

    await manager.disposeRun(runA)
    await manager.disposeRun(runB)
  }, 60_000)

  test("4. timeout and cancellation terminate and remove the Kiri container and prevent reuse", async () => {
    const timeoutRun = `${runPrefix}-to`
    createdRunIds.push(timeoutRun)
    const pTo = await manager.provisionRun(timeoutRun, authorizedRoot)

    const timedRes = await manager.executeInRun(timeoutRun, ["/bin/sleep", "30"], undefined, 600)
    expect(timedRes.timedOut).toBe(true)
    expect(timedRes.exitCode).toBe(124)

    // Verify container is completely gone from Kiri
    const inspectTo = await backend.status(pTo.identity.containerId)
    expect(inspectTo.status).toBe("disposed")

    await expect(
      manager.executeInRun(timeoutRun, ["/bin/echo", "post-timeout"]),
    ).rejects.toThrow(SandboxError)

    // Active exec cancellation via AbortController + cancelRun
    const cancelRunId = `${runPrefix}-can`
    createdRunIds.push(cancelRunId)
    const pCan = await manager.provisionRun(cancelRunId, authorizedRoot)
    const ac = new AbortController()
    setTimeout(() => {
      ac.abort()
    }, 350)

    await expect(
      manager.executeInRun(cancelRunId, ["/bin/sleep", "30"], undefined, 10_000, ac.signal),
    ).rejects.toMatchObject({ code: SandboxErrorCode.Aborted })

    await manager.cancelRun(cancelRunId)
    expect((await backend.status(pCan.identity.containerId)).status).toBe("disposed")

    await expect(
      manager.executeInRun(cancelRunId, ["/bin/echo", "post-cancel"]),
    ).rejects.toThrow(SandboxError)
  }, 60_000)

  test("5. fails closed without host fallback when configured Docker context is unavailable", async () => {
    const missingBackend = new DockerSandboxBackend("missing-kiri-context-check", {
      authorizedWorkspaceRoot: authorizedRoot,
      dockerExecutable,
    })
    const offlineManager = new SandboxManager(missingBackend, policy)
    await offlineManager.initialize()
    expect(await offlineManager.isEngineAvailable()).toBe(false)

    await expect(
      offlineManager.provisionRun(`${runPrefix}-offline`, authorizedRoot),
    ).rejects.toMatchObject({
      code: SandboxErrorCode.EngineUnavailable,
    })
  }, 30_000)

  test("6. a live directory swap after provisioning cannot retarget the container mount", async () => {
    const runId = `${runPrefix}-toctou`
    createdRunIds.push(runId)
    const liveDir = join(authorizedRoot, "live-workspace")
    mkdirSync(liveDir, { recursive: true })
    writeFileSync(join(liveDir, "live.txt"), "ORIGINAL_SNAPSHOT_CONTENT", "utf8")

    await manager.provisionRun(runId, liveDir)

    const before = await manager.executeInRun(runId, ["/bin/cat", "/workspace/live.txt"])
    expect(before.exitCode).toBe(0)
    expect(before.stdout).toBe("ORIGINAL_SNAPSHOT_CONTENT")

    // Swap the authorized directory for a junction that points at the host canary.
    rmSync(liveDir, { recursive: true, force: true })
    if (process.platform === "win32") {
      execFileSync("cmd.exe", ["/c", "mklink", "/J", liveDir, outsideCanaryDir], {
        windowsHide: true,
      })
    } else {
      symlinkSync(outsideCanaryDir, liveDir, "dir")
    }

    // The existing container still serves its snapshot: the canary is absent and the
    // original file content is unchanged.
    const canary = await manager.executeInRun(runId, ["/bin/cat", "/workspace/host-secret.txt"])
    expect(canary.exitCode).not.toBe(0)

    const after = await manager.executeInRun(runId, ["/bin/cat", "/workspace/live.txt"])
    expect(after.exitCode).toBe(0)
    expect(after.stdout).toBe("ORIGINAL_SNAPSHOT_CONTENT")

    // A fresh provision through the swapped path must be rejected outright.
    await expect(
      manager.provisionRun(`${runPrefix}-toctou-2`, liveDir),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })

    await manager.disposeRun(runId)
  }, 60_000)
})
