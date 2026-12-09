import { afterEach, expect, spyOn, test } from "bun:test"
import { mkdtempSync, mkdirSync, promises as fs, readdirSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync, type Dirent } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { DockerSandboxBackend } from "../src/docker-sandbox-backend.ts"
import { defaultSecurityPolicy, SandboxErrorCode } from "../src/sandbox-backend.ts"
import { SandboxManager } from "../src/sandbox-manager.ts"
import { errorResult, FakeDocker } from "./support/fake-docker.ts"

const tempDirs: string[] = []
afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true })
  }
})

const createSandbox = async () => {
  const base = mkdtempSync(join(tmpdir(), "openagent-remediation-"))
  tempDirs.push(base)
  const root = join(base, "workspace")
  mkdirSync(root)
  const docker = new FakeDocker()
  const backend = new DockerSandboxBackend("kiri", {
    authorizedWorkspaceRoot: root,
    runner: docker,
    stagingRoot: join(base, "snapshots"),
  })
  const manager = new SandboxManager(backend, { ...defaultSecurityPolicy, sandboxTimeoutMs: 1000 })
  await manager.initialize()
  return { base, root, docker, backend, manager }
}

test.each(["cancelRun", "disposeRun"] as const)("%s waits for an in-flight provision and prevents a second registration", async (remove) => {
  const { root, docker, backend, manager } = await createSandbox()
  const entered = Promise.withResolvers<void>()
  const release = Promise.withResolvers<void>()
  const provision = backend.provision.bind(backend)
  backend.provision = async (options) => {
    try {
      const result = await provision(options)
      entered.resolve()
      await release.promise
      return result
    } catch (error: unknown) {
      entered.reject(error)
      throw error
    }
  }
  const pending = manager.provisionRun("cancel-pending", root)
  const settled = Promise.allSettled([pending])
  await entered.promise
  const duplicate = manager.provisionRun("cancel-pending", root)
  const duplicateResult = Promise.allSettled([duplicate])
  const cleanup = manager[remove]("cancel-pending")
  try {
    expect(docker.containers.size).toBe(1)
    expect((await manager.getRunStatus("cancel-pending")).status).toBe("failed")
    expect((await duplicateResult)[0]).toMatchObject({
      status: "rejected",
      reason: { code: SandboxErrorCode.PolicyViolation },
    })
  } finally {
    release.resolve()
    await Promise.allSettled([pending, duplicate, cleanup])
  }
  expect((await settled)[0]).toMatchObject({
    status: "rejected",
    reason: { code: SandboxErrorCode.Disposed },
  })
  await cleanup
  expect(docker.containers.size).toBe(0)
  await expect(manager.executeInRun("cancel-pending", ["true"])).rejects.toMatchObject({
    code: SandboxErrorCode.Disposed,
  })
})

test("workspace configuration requires a physical directory", async () => {
  const { base, root, docker } = await createSandbox()
  const alias = join(base, "workspace-alias")
  symlinkSync(root, alias, process.platform === "win32" ? "junction" : "dir")
  expect(() => new DockerSandboxBackend("kiri", { authorizedWorkspaceRoot: alias, runner: docker }))
    .toThrow(/physical directory/)
})

test("failed provisioning preserves its snapshot until the leaked container is reaped", async () => {
  const { base, root, docker, manager } = await createSandbox()
  docker.failRemove = true
  docker.execOverride = (_container, command) =>
    command[1] === "/proc/self/status" ? errorResult("Runtime status unavailable") : undefined
  await expect(manager.provisionRun("failed-policy-check", root)).rejects.toMatchObject({
    code: SandboxErrorCode.PolicyViolation,
  })
  const [leak] = manager.getLeakedContainers()
  expect(leak).toBeDefined()
  expect(docker.containers.size).toBe(1)
  expect(readdirSync(join(base, "snapshots"))).toHaveLength(1)
  expect((await manager.getRunStatus("failed-policy-check")).status).toBe("failed")
  docker.failRemove = false
  await manager.reapLeakedContainers()
  expect(docker.containers.size).toBe(0)
  expect(readdirSync(join(base, "snapshots"))).toEqual([])
})

test("reconfiguration requires a new backend when the workspace directory identity changes", async () => {
  const { root, docker, manager } = await createSandbox()
  renameSync(root, `${root}-old`)
  mkdirSync(root)
  await expect(manager.provisionRun("reconfigured", root)).rejects.toMatchObject({
    code: SandboxErrorCode.PolicyViolation,
  })
  expect(docker.containers.size).toBe(0)
})

test("snapshot staging discards the copy if the workspace directory changes during traversal", async () => {
  const { base, root, docker, manager } = await createSandbox()
  const snapshotFs: { readdir(path: string, options: { withFileTypes: true }): Promise<Dirent[]> } = fs
  const readdir = snapshotFs.readdir.bind(snapshotFs)
  const scan = spyOn(snapshotFs, "readdir")
  scan.mockImplementation(async (directory, options) => {
    const entries = await readdir(directory, options)
    if (directory === root) utimesSync(root, 1, 1)
    return entries
  })
  try {
    await expect(manager.provisionRun("changed-directory", root)).rejects.toMatchObject({
      code: SandboxErrorCode.PolicyViolation,
    })
    expect(docker.containers.size).toBe(0)
    expect(readdirSync(join(base, "snapshots"))).toEqual([])
  } finally {
    scan.mockRestore()
  }
})

test("a physical workspace is copied and both live tmpfs mounts are verified", async () => {
  const { root, docker, backend, manager } = await createSandbox()
  writeFileSync(join(root, "workspace.txt"), "workspace fixture")
  const run = await manager.provisionRun("valid-mounts", root)
  try {
    const mounted = docker.containers.get(run.identity.containerId)?.mountSource
    expect(mounted && readdirSync(mounted)).toEqual(["workspace.txt"])
    const probes = await backend.verifyCapabilities()
    expect(probes.find((probe) => probe.detail === "Confirmed bounded writable, noexec /tmp and /var/tmp tmpfs mounts")?.enforced).toBe(true)
  } finally {
    await manager.disposeRun("valid-mounts")
  }
})

test.each([
  ["/tmp", ",size=64m"],
  ["/tmp", ",noexec"],
  ["/var/tmp", ",size=32m"],
  ["/var/tmp", ",noexec"],
])("rejects an engine reporting an incomplete %s tmpfs policy (%s)", async (mount, option) => {
  const { root, docker, manager } = await createSandbox()
  docker.tmpfsPatch = (spec) => spec.startsWith(`${mount}:`) ? spec.replace(option, "") : spec
  await expect(manager.provisionRun("tmpfs-policy", root)).rejects.toMatchObject({
    code: SandboxErrorCode.PolicyViolation,
  })
  expect(docker.containers.size).toBe(0)
  const probes = await manager.verifyAllCapabilities()
  expect(probes.find((probe) => probe.detail.startsWith("Could not verify bounded writable"))?.enforced).toBe(false)
})

test.each(["cancelRun", "disposeRun"] as const)("%s keeps ownership until Docker confirms removal", async (remove) => {
  const { root, docker, manager } = await createSandbox()
  const { identity } = await manager.provisionRun("retry-cleanup", root)
  docker.failRemove = true
  await expect(manager[remove]("retry-cleanup")).rejects.toThrow("permission denied")
  expect(manager.getLeakedContainers()).toEqual([identity.containerId])
  expect((await manager.getRunStatus("retry-cleanup")).status).toBe("failed")
  docker.failRemove = false
  docker.inspectError = errorResult("daemon temporarily unavailable")
  await expect(manager.disposeRun("retry-cleanup")).rejects.toThrow("daemon temporarily unavailable")
  expect(manager.getLeakedContainers()).toEqual([identity.containerId])
  docker.inspectError = undefined
  await manager.disposeRun("retry-cleanup")
  expect(manager.getLeakedContainers()).toEqual([])
  expect((await manager.getRunStatus("retry-cleanup")).status).toBe("disposed")
})

test("the sandbox expires while idle and stays expired after removal", async () => {
  const { root, docker, manager } = await createSandbox()
  await manager.provisionRun("idle", root)
  const end = Date.now() + 1500
  while (docker.containers.size > 0 && Date.now() < end) {
    await Bun.sleep(10)
  }
  expect(docker.containers.size).toBe(0)
  await expect(manager.executeInRun("idle", ["true"])).rejects.toMatchObject({
    code: SandboxErrorCode.TimeoutExceeded,
  })
})

test("the sandbox rejects commands at the deadline before the watchdog runs", async () => {
  const { root, docker, manager } = await createSandbox()
  const now = Date.now()
  const clock = spyOn(Date, "now").mockReturnValue(now)
  try {
    await manager.provisionRun("at-deadline", root)
    const callCount = docker.calls.length
    clock.mockReturnValue(now + 1000)
    await expect(manager.executeInRun("at-deadline", ["true"])).rejects.toMatchObject({
      code: SandboxErrorCode.TimeoutExceeded,
    })
    expect(docker.calls.slice(callCount).some(({ args }) => args[2] === "exec")).toBe(false)
    expect(docker.containers.size).toBe(0)
  } finally {
    clock.mockRestore()
    await manager.disposeRun("at-deadline")
  }
})

test("the lifetime signal aborts an active command and shares disposal with manual cleanup", async () => {
  const { root, docker, backend, manager } = await createSandbox()
  const started = Promise.withResolvers<void>()
  const interrupted = Promise.withResolvers<void>()
  backend.execute = async (_id, options) => {
    started.resolve()
    const signal = options.signal
    if (!signal) throw new Error("Expected a lifetime signal")
    if (!signal.aborted) {
      await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve(), { once: true }))
    }
    interrupted.resolve()
    throw signal.reason
  }
  await manager.provisionRun("active", root)
  const command = manager.executeInRun("active", ["true"])
  const settled = Promise.allSettled([command])
  await started.promise
  await interrupted.promise
  await manager.disposeRun("active")
  expect((await settled)[0]).toMatchObject({
    status: "rejected",
    reason: { code: SandboxErrorCode.TimeoutExceeded },
  })
  expect(docker.containers.size).toBe(0)
  expect(docker.calls.filter(({ args }) => args[3] === "rm")).toHaveLength(1)
})

test.each(["cancelRun", "disposeRun"] as const)("%s clears the lifetime timer", async (remove) => {
  const { root, docker, manager } = await createSandbox()
  await manager.provisionRun("disposed-early", root)
  await manager[remove]("disposed-early")
  await Bun.sleep(1050)
  expect(docker.calls.filter(({ args }) => args[3] === "rm")).toHaveLength(1)
  await expect(manager.executeInRun("disposed-early", ["true"])).rejects.toMatchObject({
    code: SandboxErrorCode.Disposed,
  })
})

test("a failed lifetime cleanup leaves observable, retryable ownership", async () => {
  const { root, docker, manager } = await createSandbox()
  const { identity } = await manager.provisionRun("expiration-leak", root)
  docker.failRemove = true
  const end = Date.now() + 1500
  while (manager.getLeakedContainers().length === 0 && Date.now() < end) {
    await Bun.sleep(10)
  }
  expect(manager.getLeakedContainers()).toEqual([identity.containerId])
  expect((await manager.getRunStatus("expiration-leak")).status).toBe("failed")
  await expect(manager.executeInRun("expiration-leak", ["true"])).rejects.toMatchObject({
    code: SandboxErrorCode.TimeoutExceeded,
  })
  docker.failRemove = false
  await manager.disposeRun("expiration-leak")
  expect(docker.containers.size).toBe(0)
})
