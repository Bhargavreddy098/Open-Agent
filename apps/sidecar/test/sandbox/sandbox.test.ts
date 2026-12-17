import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import {
  authorizeWorkspaceDirectory,
  DockerSandboxBackend,
  validateContainerCommand,
  validateContainerWorkdir,
  type DockerCliResult,
  type DockerCliRunner,
} from "../../src/sandbox/docker.ts"
import {
  assertValidHostPolicy,
  createHostSecurityPolicy,
  defaultSecurityPolicy,
  PINNED_ALPINE_IMAGE,
  SandboxError,
  SandboxErrorCode,
  type SandboxSecurityPolicy,
} from "../../src/sandbox/backend.ts"
import { SandboxManager } from "../../src/sandbox/manager.ts"
import { FakeDocker } from "../support/fake-docker.ts"

const tempDirs: Array<string> = []
const makeTemp = (label: string): string => {
  const dir = mkdtempSync(join(tmpdir(), `openagent-${label}-`))
  tempDirs.push(dir)
  return dir
}

const makeTempWorkspace = (): { readonly root: string; readonly child: string } => {
  const base = makeTemp("sandbox-test")
  const root = join(base, "authorized")
  const child = join(root, "sub")
  mkdirSync(child, { recursive: true })
  writeFileSync(join(child, "sample.txt"), "hello", "utf8")
  return { root, child }
}

const makeBackend = (
  root: string,
  docker: DockerCliRunner,
): DockerSandboxBackend =>
  new DockerSandboxBackend("kiri", {
    authorizedWorkspaceRoot: root,
    runner: docker,
    stagingRoot: makeTemp("sandbox-staging"),
  })

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()
    if (dir) {
      rmSync(dir, { recursive: true, force: true })
    }
  }
})

describe("Feature 007 Sandbox Offline Security & Lifecycle Tests", () => {
  test("1. default security policy is frozen, digest-pinned, and rejects runtime tampering", () => {
    expect(Object.isFrozen(defaultSecurityPolicy)).toBe(true)
    expect(defaultSecurityPolicy.image).toBe(PINNED_ALPINE_IMAGE)
    expect(defaultSecurityPolicy.image).toContain("@sha256:")
    expect(defaultSecurityPolicy.seccompProfile).toBe("builtin")
    expect(defaultSecurityPolicy.networkMode).toBe("none")
    expect(defaultSecurityPolicy.user).toBe("1000:1000")
    expect(defaultSecurityPolicy.readOnlyRootfs).toBe(true)
    expect(defaultSecurityPolicy.dropAllCapabilities).toBe(true)
    expect(defaultSecurityPolicy.noNewPrivileges).toBe(true)
    expect("workspaceRoot" in defaultSecurityPolicy).toBe(false)

    expect(() =>
      assertValidHostPolicy({
        ...defaultSecurityPolicy,
        image: "distroless/alpine:latest",
      }),
    ).toThrow(SandboxError)

    expect(() =>
      assertValidHostPolicy({
        ...defaultSecurityPolicy,
        seccompProfile: "unconfined" as SandboxSecurityPolicy["seccompProfile"],
      }),
    ).toThrow(SandboxError)

    expect(() =>
      assertValidHostPolicy({
        ...defaultSecurityPolicy,
        networkMode: "bridge" as SandboxSecurityPolicy["networkMode"],
      }),
    ).toThrow(SandboxError)

    expect(() =>
      assertValidHostPolicy({
        ...defaultSecurityPolicy,
        workspaceRoot: "C:\\anything",
      } as unknown as SandboxSecurityPolicy),
    ).toThrow(SandboxError)
  })

  test("2. DockerSandboxBackend pins digest image, validates context, and enforces immutable seccomp/flags", () => {
    const { root } = makeTempWorkspace()
    expect(
      () =>
        new DockerSandboxBackend("kiri", {
          image: "alpine:latest",
          authorizedWorkspaceRoot: root,
        }),
    ).toThrow(SandboxError)
    expect(
      () => new DockerSandboxBackend("--host=evil", { authorizedWorkspaceRoot: root }),
    ).toThrow(SandboxError)
    expect(
      () => new DockerSandboxBackend("kiri", { authorizedWorkspaceRoot: "relative/path" }),
    ).toThrow(SandboxError)
    expect(() => new DockerSandboxBackend("kiri", { authorizedWorkspaceRoot: root })).toThrow(
      SandboxError,
    )

    const docker = new FakeDocker()
    const kiriBackend = makeBackend(root, docker)
    const defaultBackend = new DockerSandboxBackend("default", {
      authorizedWorkspaceRoot: root,
      runner: docker,
    })
    expect(kiriBackend.getDockerContext()).toBe("kiri")
    expect(defaultBackend.getDockerContext()).toBe("default")

    const args = kiriBackend.buildCreateArgs(
      "agent-run-r1-abcd1234",
      join(root, "snapshot-workspace"),
      defaultSecurityPolicy,
    )
    expect(args).toContain("--pull")
    expect(args).toContain("never")
    expect(args).toContain("--cap-drop")
    expect(args).toContain("ALL")
    expect(args).toContain("--security-opt")
    expect(args).toContain("no-new-privileges")
    expect(args).toContain("--read-only")
    expect(args).not.toContain("seccomp=default")
    expect(args).not.toContain("seccomp=unconfined")
    expect(args.join(" ")).not.toContain("/var/run/docker.sock")

    // The workspace is mounted through --mount (not -v) as a writable working copy.
    const mountArg = args[args.indexOf("--mount") + 1] ?? ""
    expect(mountArg).toContain("type=bind")
    expect(mountArg).toContain("target=/workspace")
    expect(mountArg).not.toContain("readonly")
    expect(args).not.toContain("-v")
    // Swap must be capped at the memory limit.
    expect(args[args.indexOf("--memory-swap") + 1]).toBe(
      args[args.indexOf("--memory") + 1],
    )
  })

  test("3. workspace authorization resolves real paths and blocks traversal, symlinks, and junctions outside root", async () => {
    const base = makeTemp("ws-auth")
    const root = join(base, "authorized")
    const sub = join(root, "project")
    const outside = join(base, "outside-secret")
    mkdirSync(sub, { recursive: true })
    mkdirSync(outside, { recursive: true })
    writeFileSync(join(outside, "secret.txt"), "top-secret", "utf8")

    // Legitimate relative and canonical subdirectory pass
    const okRel = await authorizeWorkspaceDirectory("project", root)
    expect(okRel.canonicalTarget.toLowerCase()).toContain("project")

    // Traversal and outside paths fail
    await expect(authorizeWorkspaceDirectory("../outside-secret", root)).rejects.toThrow(SandboxError)
    await expect(authorizeWorkspaceDirectory(outside, root)).rejects.toThrow(SandboxError)
    await expect(authorizeWorkspaceDirectory("\\\\server\\share\\x", root)).rejects.toThrow(SandboxError)
    await expect(authorizeWorkspaceDirectory("project\0bad", root)).rejects.toThrow(SandboxError)
    await expect(authorizeWorkspaceDirectory("project,ro=false", root)).rejects.toThrow(SandboxError)

    // Symlink or Windows junction pointing outside root must be rejected
    const linkPath = join(root, "escape-link")
    symlinkSync(outside, linkPath, process.platform === "win32" ? "junction" : "dir")
    await expect(authorizeWorkspaceDirectory("escape-link", root)).rejects.toThrow(SandboxError)
    await expect(authorizeWorkspaceDirectory(linkPath, root)).rejects.toThrow(SandboxError)
  })

  test("4. command boundary places command after containerId without shell interpolation and rejects flags as executable", () => {
    const { root } = makeTempWorkspace()
    const backend = makeBackend(root, new FakeDocker())

    expect(() => validateContainerCommand([])).toThrow(SandboxError)
    expect(() => validateContainerCommand(["--cpus", "100"])).toThrow(SandboxError)
    expect(() => validateContainerCommand(["echo", "bad\0arg"])).toThrow(SandboxError)
    expect(() => validateContainerWorkdir("/workspace/../../etc", "/workspace")).toThrow(SandboxError)
    expect(() => validateContainerWorkdir("..\\..\\etc", "/workspace")).toThrow(SandboxError)

    const execArgs = backend.buildExecArgs(
      "agent-run-r1-abcd1234",
      ["/bin/ls", "-la", "/workspace"],
      "sub",
    )
    expect(execArgs).toEqual([
      "exec",
      "--workdir",
      "/workspace/sub",
      "agent-run-r1-abcd1234",
      "/bin/ls",
      "-la",
      "/workspace",
    ])
    expect(execArgs).not.toContain("/bin/sh")
    expect(execArgs).not.toContain("-c")
  })

  test("5. SandboxManager enforces host policy, one container per run, reuse within run, and run isolation", async () => {
    const { root, child } = makeTempWorkspace()
    const policy = createHostSecurityPolicy()
    const docker = new FakeDocker()
    const backend = makeBackend(root, docker)
    const manager = new SandboxManager(backend, policy)
    await manager.initialize()
    expect(await manager.isEngineAvailable()).toBe(true)

    // Caller cannot weaken policy
    await expect(
      manager.provisionRun("run-weak", child, {
        ...policy,
        memoryLimitMb: 2048,
      }),
    ).rejects.toThrow(SandboxError)

    const run1 = await manager.provisionRun("run-1", child)
    const run2 = await manager.provisionRun("run-2", "sub")
    expect(run1.identity.containerId).not.toBe(run2.identity.containerId)
    expect(run1.identity.runId).toBe("run-1")

    // Duplicate run provisioning is rejected
    await expect(manager.provisionRun("run-1", child)).rejects.toThrow(SandboxError)

    // Reuse within same run targets identical containerId
    await manager.executeInRun("run-1", ["/bin/echo", "one"])
    await manager.executeInRun("run-1", ["/bin/echo", "two"])
    const execCalls = docker.calls.filter(
      (c) => c.args[2] === "exec" && c.args.includes("/bin/echo"),
    )
    expect(execCalls.length).toBe(2)
    expect(execCalls[0]?.args[5]).toBe(run1.identity.containerId)
    expect(execCalls[1]?.args[5]).toBe(run1.identity.containerId)

    await manager.disposeRun("run-1")
    await manager.disposeRun("run-2")
  })

  test("6. timeout and cancellation terminate, remove, and invalidate the container", async () => {
    const { root } = makeTempWorkspace()
    const policy = createHostSecurityPolicy()
    const docker = new FakeDocker()
    docker.execOverride = (_container, command) => {
      if (command[0] === "/bin/sleep") {
        return {
          exitCode: 124,
          stdout: "",
          stderr: "timed out",
          timedOut: true,
          aborted: false,
          truncated: false,
        }
      }
      return undefined
    }

    const backend = makeBackend(root, docker)
    const manager = new SandboxManager(backend, policy)
    await manager.initialize()

    const { identity } = await manager.provisionRun("timeout-run", root)
    const timed = await manager.executeInRun("timeout-run", ["/bin/sleep", "30"], undefined, 500)
    expect(timed.timedOut).toBe(true)
    expect(timed.exitCode).toBe(124)
    expect(docker.containers.has(identity.containerId)).toBe(false)

    // Subsequent execution against invalidated run must fail closed
    await expect(
      manager.executeInRun("timeout-run", ["/bin/echo", "after-timeout"]),
    ).rejects.toThrow(SandboxError)

    // Explicit cancelRun also removes container and prevents reuse
    const cancelRun = await manager.provisionRun("cancel-run", root)
    expect(docker.containers.has(cancelRun.identity.containerId)).toBe(true)
    await manager.cancelRun("cancel-run")
    expect(docker.containers.has(cancelRun.identity.containerId)).toBe(false)
    await expect(manager.executeInRun("cancel-run", ["/bin/echo", "after-cancel"])).rejects.toThrow(
      SandboxError,
    )
    // Idempotent disposal after cancel succeeds without error
    await manager.disposeRun("cancel-run")
  })

  test("7. fails closed when engine is unavailable or post-provision mount verification fails", async () => {
    const { root } = makeTempWorkspace()
    const policy = createHostSecurityPolicy()

    // Unavailable engine disables sandbox with zero fallback
    const offlineRunner: DockerCliRunner = {
      async run(): Promise<DockerCliResult> {
        return {
          exitCode: 1,
          stdout: "",
          stderr: "cannot connect to kiri pipe",
          timedOut: false,
          aborted: false,
          truncated: false,
        }
      },
    }
    const offlineManager = new SandboxManager(
      new DockerSandboxBackend("kiri", { authorizedWorkspaceRoot: root, runner: offlineRunner }),
      policy,
    )
    await offlineManager.initialize()
    expect(await offlineManager.isEngineAvailable()).toBe(false)
    await expect(offlineManager.provisionRun("offline-run", root)).rejects.toMatchObject({
      code: SandboxErrorCode.EngineUnavailable,
    })

    // Post-provision inspection rejecting a read-only working copy mount triggers immediate cleanup
    const docker = new FakeDocker()
    docker.inspectPatch = (container) => {
      container.mountReadOnly = true
    }
    const badMountManager = new SandboxManager(makeBackend(root, docker), policy)
    await badMountManager.initialize()
    await expect(badMountManager.provisionRun("bad-mount", root)).rejects.toMatchObject({
      code: SandboxErrorCode.PolicyViolation,
    })
    expect(docker.containers.size).toBe(0)
  })

  test("8. surfaces cleanup failures explicitly instead of silently swallowing rm errors", async () => {
    const { root } = makeTempWorkspace()
    const policy = createHostSecurityPolicy()
    const docker = new FakeDocker()
    docker.failRemove = true

    const backend = makeBackend(root, docker)
    const manager = new SandboxManager(backend, policy)
    await manager.initialize()
    await manager.provisionRun("fail-rm", root)
    await expect(manager.cancelRun("fail-rm")).rejects.toThrow(SandboxError)
    // Run remains invalidated even if backend rm failed
    await expect(manager.executeInRun("fail-rm", ["/bin/echo", "x"])).rejects.toThrow(SandboxError)
  })
})
