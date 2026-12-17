/**
 * Feature 007 hardening regression suite.
 *
 * One test per adversarial finding (F-01..F-13). Each test asserts the safe
 * behavior that the vulnerable build violated; the pre-fix reproduction for the
 * same finding is recorded in artifacts/verification-output/sandbox-adversarial-before.json.
 */
import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import {
  authorizeWorkspaceDirectory,
  buildDockerChildEnv,
  buildSpawnDockerRunner,
  DockerSandboxBackend,
  findDockerExecutableOnPath,
} from "../../src/sandbox/docker.ts"
import {
  assertValidHostPolicy,
  createHostSecurityPolicy,
  SandboxError,
  SandboxErrorCode,
  type SandboxSecurityPolicy,
} from "../../src/sandbox/backend.ts"
import { SandboxManager } from "../../src/sandbox/manager.ts"
import { FakeDocker, MIB, okResult } from "../support/fake-docker.ts"

const tempDirs: Array<string> = []
const makeTemp = (label: string): string => {
  const dir = mkdtempSync(join(tmpdir(), `openagent-hardening-${label}-`))
  tempDirs.push(dir)
  return dir
}

const makeWorkspace = (label: string): { readonly root: string; readonly child: string } => {
  const base = makeTemp(label)
  const root = join(base, "authorized")
  const child = join(root, "sub")
  mkdirSync(child, { recursive: true })
  writeFileSync(join(child, "sample.txt"), "SAMPLE", "utf8")
  return { root, child }
}

const makeBackend = (root: string, docker: FakeDocker): DockerSandboxBackend =>
  new DockerSandboxBackend("kiri", {
    authorizedWorkspaceRoot: root,
    runner: docker,
    stagingRoot: makeTemp("staging"),
  })

const provisionSafe = async (
  backend: DockerSandboxBackend,
  runId: string,
  workspacePath: string,
): Promise<string> => {
  const result = await backend.provision({
    policy: createHostSecurityPolicy(),
    runId,
    workspacePath,
  })
  return result.identity.containerId
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()
    if (dir) {
      rmSync(dir, { recursive: true, force: true })
    }
  }
})

describe("Feature 007 hardening regression tests (F-01..F-13)", () => {
  test("F-01 policy cannot carry a workspace root; out-of-root workspaces are rejected", async () => {
    const { root } = makeWorkspace("f01")
    const outside = join(makeTemp("f01-outside"), "secret")
    mkdirSync(outside, { recursive: true })
    writeFileSync(join(outside, "secret.txt"), "OUTSIDE_SECRET", "utf8")

    const escalated = {
      ...createHostSecurityPolicy(),
      workspaceRoot: outside,
    } as unknown as SandboxSecurityPolicy

    expect(() => assertValidHostPolicy(escalated)).toThrow(SandboxError)

    const docker = new FakeDocker()
    const backend = makeBackend(root, docker)
    expect(() => new SandboxManager(backend, escalated)).toThrow(SandboxError)

    await expect(
      backend.provision({ policy: escalated, runId: "escalate", workspacePath: outside }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    expect(docker.containers.size).toBe(0)
  })

  test("F-02 backend authorized root stays authoritative over an absolute caller path", async () => {
    const { root } = makeWorkspace("f02")
    const other = join(makeTemp("f02-other"), "other-root")
    mkdirSync(other, { recursive: true })
    writeFileSync(join(other, "secret.txt"), "OTHER_SECRET", "utf8")

    const docker = new FakeDocker()
    const backend = makeBackend(root, docker)

    await expect(
      backend.provision({
        policy: createHostSecurityPolicy(),
        runId: "root-override",
        workspacePath: other,
      }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    expect(docker.containers.size).toBe(0)
    expect(backend.getAuthorizedWorkspaceRoot().toLowerCase()).toBe(root.toLowerCase())
  })

  test("F-03 the container mounts a host-owned working copy, so source tampering cannot change its view", async () => {
    const { root, child } = makeWorkspace("f03")
    const docker = new FakeDocker()
    const backend = makeBackend(root, docker)
    const containerId = await provisionSafe(backend, "toctou", child)

    const container = docker.containers.get(containerId)
    expect(container).toBeDefined()
    const mountSource = container?.mountSource ?? ""
    expect(mountSource.length).toBeGreaterThan(0)
    expect(mountSource.toLowerCase().startsWith(root.toLowerCase())).toBe(false)

    const firstRead = await backend.execute(containerId, {
      command: ["/bin/cat", "/workspace/sample.txt"],
    })
    expect(firstRead.stdout).toBe("SAMPLE")

    // Retarget the authorized source after provisioning; the container must not follow it.
    writeFileSync(join(child, "sample.txt"), "TAMPERED", "utf8")
    const secondRead = await backend.execute(containerId, {
      command: ["/bin/cat", "/workspace/sample.txt"],
    })
    expect(secondRead.stdout).toBe("SAMPLE")
    expect(readFileSync(join(child, "sample.txt"), "utf8")).toBe("TAMPERED")
  })

  test("F-03b a container that cannot prove the snapshot nonce is rejected and removed", async () => {
    const { root, child } = makeWorkspace("f03b")
    const docker = new FakeDocker()
    docker.execOverride = (_container, command) => {
      const target = command[1] ?? ""
      if (command[0] === "/bin/cat" && target.includes(".openagent-snapshot-nonce")) {
        return okResult("forged-nonce")
      }
      return undefined
    }
    const backend = makeBackend(root, docker)

    await expect(
      backend.provision({
        policy: createHostSecurityPolicy(),
        runId: "nonce-mismatch",
        workspacePath: child,
      }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    expect(docker.containers.size).toBe(0)
  })

  test("F-04 a relative authorized root is rejected at construction", () => {
    const docker = new FakeDocker()
    expect(
      () =>
        new DockerSandboxBackend("kiri", {
          authorizedWorkspaceRoot: "apps/desktop/test",
          runner: docker,
        }),
    ).toThrow(SandboxError)
    expect("workspaceRoot" in createHostSecurityPolicy()).toBe(false)
  })

  test("F-05 containers not created by this backend cannot be executed in, cancelled, or disposed", async () => {
    const { root } = makeWorkspace("f05")
    const docker = new FakeDocker()
    const backend = makeBackend(root, docker)
    docker.seedContainer("agent-run-victim-9999", { mountSource: root })

    await expect(
      backend.execute("agent-run-victim-9999", { command: ["/bin/cat", "/etc/passwd"] }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    await expect(backend.cancel("agent-run-victim-9999")).rejects.toMatchObject({
      code: SandboxErrorCode.PolicyViolation,
    })
    await expect(backend.dispose("agent-run-victim-9999")).rejects.toMatchObject({
      code: SandboxErrorCode.PolicyViolation,
    })
    expect(docker.containers.has("agent-run-victim-9999")).toBe(true)
  })

  test("F-06 seccomp=unconfined engines and containers without an active filter are rejected", async () => {
    const { root, child } = makeWorkspace("f06")

    const unconfinedEngine = new FakeDocker()
    unconfinedEngine.securityOptions = ["name=seccomp,profile=unconfined"]
    const engineBackend = makeBackend(root, unconfinedEngine)
    expect(await engineBackend.isAvailable()).toBe(false)

    const noSeccomp = new FakeDocker()
    noSeccomp.inspectPatch = (container) => {
      container.procStatus = container.procStatus.replace("Seccomp:\t2", "Seccomp:\t0")
    }
    const backend = makeBackend(root, noSeccomp)
    await expect(
      backend.provision({
        policy: createHostSecurityPolicy(),
        runId: "seccomp-off",
        workspacePath: child,
      }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    expect(noSeccomp.containers.size).toBe(0)
  })

  test("F-07 a container with NanoCpus=0 is rejected", async () => {
    const { root, child } = makeWorkspace("f07")
    const docker = new FakeDocker()
    docker.inspectPatch = (container) => {
      container.nanoCpus = 0
    }
    const backend = makeBackend(root, docker)
    await expect(
      backend.provision({
        policy: createHostSecurityPolicy(),
        runId: "no-cpu",
        workspacePath: child,
      }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    expect(docker.containers.size).toBe(0)
  })

  test("F-08 a container with an empty Config.User (root) is rejected", async () => {
    const { root, child } = makeWorkspace("f08")
    const docker = new FakeDocker()
    docker.inspectPatch = (container) => {
      container.configUser = ""
    }
    const backend = makeBackend(root, docker)
    await expect(
      backend.provision({
        policy: createHostSecurityPolicy(),
        runId: "root-user",
        workspacePath: child,
      }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    expect(docker.containers.size).toBe(0)
  })

  test("F-09 memory swap is capped at the memory limit", async () => {
    const { root, child } = makeWorkspace("f09")
    const docker = new FakeDocker()
    const backend = makeBackend(root, docker)
    const args = backend.buildCreateArgs(
      "agent-run-swap-1234",
      join(root, "snapshot-workspace"),
      createHostSecurityPolicy(),
    )
    const memory = args[args.indexOf("--memory") + 1]
    const swap = args[args.indexOf("--memory-swap") + 1]
    expect(memory).toBeDefined()
    expect(swap).toBe(memory)

    const containerId = await provisionSafe(backend, "swap", child)
    const container = docker.containers.get(containerId)
    expect(container?.memorySwap).toBe(container?.memory)
    expect(container?.memorySwap).toBe(createHostSecurityPolicy().memoryLimitMb * MIB)
  })

  test("F-10 the docker CLI is never resolved implicitly from PATH and DOCKER_* env is dropped", () => {
    expect(() => buildSpawnDockerRunner({ executable: "docker" })).toThrow(SandboxError)
    const { root } = makeWorkspace("f10")
    expect(() => new DockerSandboxBackend("kiri", { authorizedWorkspaceRoot: root })).toThrow(
      SandboxError,
    )

    const env = buildDockerChildEnv(
      {
        PATH: "C:\\bin",
        HOME: "C:\\Users\\tester",
        DOCKER_HOST: "tcp://attacker:2375",
        DOCKER_CONTEXT: "attacker",
        DOCKER_CONFIG: "C:\\attacker\\.docker",
        DOCKER_TLS_VERIFY: "0",
      },
      "C:\\safe\\.docker",
    )
    expect(env.DOCKER_HOST).toBeUndefined()
    expect(env.DOCKER_CONTEXT).toBeUndefined()
    expect(env.DOCKER_TLS_VERIFY).toBeUndefined()
    expect(env.DOCKER_CONFIG).toBe("C:\\safe\\.docker")

    // The bootstrap helper only returns a file that actually exists.
    const binDir = makeTemp("f10-bin")
    const fakeDocker = join(binDir, process.platform === "win32" ? "docker.exe" : "docker")
    writeFileSync(fakeDocker, "", "utf8")
    const resolved = findDockerExecutableOnPath({
      PATH: `${join(makeTemp("f10-missing"), "nope")}${process.platform === "win32" ? ";" : ":"}${binDir}`,
      ...(process.platform === "win32" ? { PATHEXT: ".EXE;.CMD" } : {}),
    })
    expect(resolved?.toLowerCase()).toBe(fakeDocker.toLowerCase())
  })

  test("F-11 a provision failure with a failing rm reports the leak instead of hiding it", async () => {
    const { root, child } = makeWorkspace("f11")
    const docker = new FakeDocker()
    docker.failRemove = true
    docker.inspectPatch = (container) => {
      container.mountReadOnly = true
    }
    const backend = makeBackend(root, docker)

    let message = ""
    try {
      await backend.provision({
        policy: createHostSecurityPolicy(),
        runId: "cleanup-fail",
        workspacePath: child,
      })
    } catch (err: unknown) {
      message = err instanceof Error ? err.message : String(err)
    }
    expect(message.toLowerCase()).toContain("leaked container")
    expect(docker.containers.size).toBe(1)
    expect(backend.getLeakedContainers().length).toBe(1)
  })

  test("F-12 no-new-privileges:false and seccomp=unconfined SecurityOpt values are rejected", async () => {
    const { root, child } = makeWorkspace("f12")

    const nnpFalse = new FakeDocker()
    nnpFalse.inspectPatch = (container) => {
      container.securityOpt = ["no-new-privileges:false"]
    }
    const backendA = makeBackend(root, nnpFalse)
    await expect(
      backendA.provision({
        policy: createHostSecurityPolicy(),
        runId: "nnp-false",
        workspacePath: child,
      }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    expect(nnpFalse.containers.size).toBe(0)

    const seccompOpt = new FakeDocker()
    seccompOpt.inspectPatch = (container) => {
      container.securityOpt = ["no-new-privileges", "seccomp=unconfined"]
    }
    const backendB = makeBackend(root, seccompOpt)
    await expect(
      backendB.provision({
        policy: createHostSecurityPolicy(),
        runId: "seccomp-opt",
        workspacePath: child,
      }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    expect(seccompOpt.containers.size).toBe(0)
  })

  test("F-13 execution uses the host policy captured at provisioning time", async () => {
    const { root, child } = makeWorkspace("f13")
    const docker = new FakeDocker()
    const backend = makeBackend(root, docker)
    const hostPolicy = {
      ...createHostSecurityPolicy(),
      maxOutputBytes: 2048,
      commandTimeoutMs: 5000,
    }
    const manager = new SandboxManager(backend, hostPolicy)
    await manager.initialize()
    await manager.provisionRun("policy-run", child)
    await manager.executeInRun("policy-run", ["/bin/echo", "x"], undefined, 999_999)

    const execCall = docker.calls.find(
      (call) => call.args[2] === "exec" && call.args.includes("/bin/echo"),
    )
    expect(execCall?.options.maxOutputBytes).toBe(2048)
    expect(execCall?.options.timeoutMs).toBe(5000)
  })
})
