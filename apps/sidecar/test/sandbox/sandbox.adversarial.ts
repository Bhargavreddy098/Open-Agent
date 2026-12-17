/**
 * Feature 007 adversarial reproduction harness.
 *
 * Each probe attacks the shipped sandbox through its public surface and reports
 * whether the attack succeeded. `VULNERABLE` means the exploit reproduced.
 * `BLOCKED` means the hardened code refused it.
 *
 * Run: bun run apps/sidecar/test/sandbox.adversarial.ts
 */
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import path from "node:path"
import {
  buildSpawnDockerRunner,
  DockerSandboxBackend,
  type DockerCliRunner,
} from "../../src/sandbox/docker.ts"
import {
  createHostSecurityPolicy,
  SandboxError,
  type SandboxSecurityPolicy,
} from "../../src/sandbox/backend.ts"
import { SandboxManager } from "../../src/sandbox/manager.ts"
import { FakeDocker, valueAfter } from "../support/fake-docker.ts"

type Verdict = "VULNERABLE" | "BLOCKED" | "INCONCLUSIVE"

interface Finding {
  readonly id: string
  readonly title: string
  readonly category: string
  readonly verdict: Verdict
  readonly evidence: string
}

interface ProbeOutcome {
  readonly vulnerable: boolean
  readonly evidence: string
}

const tempDirs: Array<string> = []
const makeTemp = (label: string): string => {
  const dir = mkdtempSync(path.join(tmpdir(), `openagent-adv-${label}-`))
  tempDirs.push(dir)
  return dir
}

const isInside = (root: string, target: string): boolean => {
  const normalize = (value: string): string =>
    process.platform === "win32" ? path.resolve(value).toLowerCase() : path.resolve(value)
  const rel = path.relative(normalize(root), normalize(target))
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel))
}

const makeWorkspace = (label: string): { readonly root: string; readonly child: string } => {
  const base = makeTemp(label)
  const root = path.join(base, "authorized")
  const child = path.join(root, "sub")
  mkdirSync(child, { recursive: true })
  writeFileSync(path.join(child, "sample.txt"), "SAMPLE", "utf8")
  return { root, child }
}

const makeBackend = (root: string, docker: DockerCliRunner): DockerSandboxBackend =>
  new DockerSandboxBackend("kiri", {
    authorizedWorkspaceRoot: root,
    runner: docker,
    stagingRoot: makeTemp("staging"),
  })

const runProbe = async (
  id: string,
  title: string,
  category: string,
  probe: () => Promise<ProbeOutcome>,
): Promise<Finding> => {
  try {
    const outcome = await probe()
    return {
      id,
      title,
      category,
      verdict: outcome.vulnerable ? "VULNERABLE" : "BLOCKED",
      evidence: outcome.evidence,
    }
  } catch (err: unknown) {
    if (err instanceof SandboxError) {
      return {
        id,
        title,
        category,
        verdict: "BLOCKED",
        evidence: `SandboxError ${err.code}: ${err.message}`,
      }
    }
    return {
      id,
      title,
      category,
      verdict: "INCONCLUSIVE",
      evidence: err instanceof Error ? err.message : String(err),
    }
  }
}

const findings: Array<Finding> = []

// F-01: unauthorized host filesystem access through a caller-supplied policy root.
findings.push(
  await runProbe(
    "F-01",
    "Caller-supplied policy root authorizes any host directory",
    "unauthorized host filesystem access",
    async () => {
      const { root } = makeWorkspace("f01")
      const outside = path.join(path.dirname(root), "outside")
      mkdirSync(outside, { recursive: true })
      writeFileSync(path.join(outside, "secret.txt"), "OUTSIDE_SECRET", "utf8")
      const docker = new FakeDocker()
      const backend = makeBackend(root, docker)
      const escalated = {
        ...createHostSecurityPolicy(),
        workspaceRoot: outside,
      } as unknown as SandboxSecurityPolicy
      await backend.provision({ policy: escalated, runId: "escalate", workspacePath: outside })
      const mounted = [...docker.containers.values()][0]?.mountSource ?? ""
      const escaped = isInside(root, mounted) === false && mounted.length > 0
      return {
        vulnerable: escaped,
        evidence: escaped
          ? `policy root honored; mounted ${mounted} outside host root ${root}`
          : `no container mounted outside the host root (mount=${mounted})`,
      }
    },
  ),
)

// F-02: the backend-level authorized root is not authoritative.
findings.push(
  await runProbe(
    "F-02",
    "Backend authorizedWorkspaceRoot is overridden by the caller policy",
    "workspace authorization bypass",
    async () => {
      const { root } = makeWorkspace("f02")
      const other = path.join(path.dirname(root), "other-root")
      mkdirSync(other, { recursive: true })
      writeFileSync(path.join(other, "secret.txt"), "OTHER_SECRET", "utf8")
      const docker = new FakeDocker()
      const backend = makeBackend(root, docker)
      const policy = {
        ...createHostSecurityPolicy(),
        workspaceRoot: other,
      } as unknown as SandboxSecurityPolicy
      await backend.provision({ policy, runId: "root-override", workspacePath: other })
      const mounted = [...docker.containers.values()][0]?.mountSource ?? ""
      const bypassed = isInside(root, mounted) === false && mounted.length > 0
      return {
        vulnerable: bypassed,
        evidence: bypassed
          ? `configured root ${root} ignored; mounted ${mounted}`
          : `configured root stayed authoritative (mount=${mounted})`,
      }
    },
  ),
)

// F-03: the container mounts a live, attacker-retargetable host path.
findings.push(
  await runProbe(
    "F-03",
    "Mount source is the live authorized path (validation-to-mount TOCTOU)",
    "mount TOCTOU",
    async () => {
      const { root } = makeWorkspace("f03")
      const docker = new FakeDocker()
      const backend = makeBackend(root, docker)
      await backend.provision({
        policy: createHostSecurityPolicy(),
        runId: "toctou",
        workspacePath: "sub",
      })
      const mounted = [...docker.containers.values()][0]?.mountSource ?? ""
      const retargetable = isInside(root, mounted)
      return {
        vulnerable: retargetable,
        evidence: retargetable
          ? `mount source ${mounted} is inside the attacker-writable authorized root ${root}`
          : `mount source ${mounted} is outside the authorized root (immutable snapshot)`,
      }
    },
  ),
)

// F-04: relative authorized root resolved against process.cwd().
findings.push(
  await runProbe(
    "F-04",
    "Authorized root may be relative and follows process.cwd()",
    "workspace authorization bypass",
    async () => {
      const base = makeTemp("f04")
      const project = path.join(base, "project")
      mkdirSync(path.join(project, "apps", "desktop", "test"), { recursive: true })
      const previous = process.cwd()
      let constructorAcceptedRelative = false
      let rejection = ""
      try {
        process.chdir(project)
        const docker = new FakeDocker()
        new DockerSandboxBackend("kiri", {
          authorizedWorkspaceRoot: "apps/desktop/test",
          runner: docker,
        })
        constructorAcceptedRelative = true
      } catch (err: unknown) {
        rejection = err instanceof Error ? err.message : String(err)
      } finally {
        process.chdir(previous)
      }
      const policyCarriesRoot = "workspaceRoot" in createHostSecurityPolicy()
      const vulnerable = constructorAcceptedRelative || policyCarriesRoot
      return {
        vulnerable,
        evidence: vulnerable
          ? `backend accepted relative root=${constructorAcceptedRelative}; policy carries root=${policyCarriesRoot}`
          : `relative root rejected (${rejection}); policy carries no root`,
      }
    },
  ),
)

// F-05: any caller can execute in, or destroy, a container it did not create.
findings.push(
  await runProbe(
    "F-05",
    "Unprovisioned container names are executable and removable",
    "cross-run container hijack",
    async () => {
      const { root } = makeWorkspace("f05")
      const docker = new FakeDocker()
      const backend = makeBackend(root, docker)
      docker.seedContainer("agent-run-victim-9999", { mountSource: root })
      let executed = false
      try {
        await backend.execute("agent-run-victim-9999", { command: ["/bin/cat", "/etc/passwd"] })
        executed = true
      } catch (err: unknown) {
        if (!(err instanceof SandboxError)) {
          throw err
        }
      }
      let removed = false
      try {
        await backend.dispose("agent-run-victim-9999")
        removed = !docker.containers.has("agent-run-victim-9999")
      } catch (err: unknown) {
        if (!(err instanceof SandboxError)) {
          throw err
        }
      }
      const vulnerable = executed || removed
      return {
        vulnerable,
        evidence: vulnerable
          ? `executed=${String(executed)} removed=${String(removed)} against a container this backend did not create`
          : "refused to exec in or remove a container this backend did not create",
      }
    },
  ),
)

// F-06: seccomp is asserted by policy but never enforced or verified.
findings.push(
  await runProbe(
    "F-06",
    "seccomp=unconfined engine and container pass every gate",
    "seccomp enforcement",
    async () => {
      const { root } = makeWorkspace("f06")
      const docker = new FakeDocker()
      docker.securityOptions = ["name=seccomp,profile=unconfined"]
      const backend = makeBackend(root, docker)
      const available = await backend.isAvailable()
      const docker2 = new FakeDocker()
      docker2.inspectPatch = (container) => {
        container.procStatus = container.procStatus.replace("Seccomp:\t2", "Seccomp:\t0")
      }
      const backend2 = makeBackend(root, docker2)
      let provisionedWithoutSeccomp = false
      try {
        await backend2.provision({
          policy: createHostSecurityPolicy(),
          runId: "seccomp-off",
          workspacePath: "sub",
        })
        provisionedWithoutSeccomp = true
      } catch (err: unknown) {
        if (!(err instanceof SandboxError)) {
          throw err
        }
      }
      const vulnerable = available || provisionedWithoutSeccomp
      return {
        vulnerable,
        evidence: vulnerable
          ? `isAvailable=${String(available)} with profile=unconfined; provisioned container with Seccomp: 0=${String(provisionedWithoutSeccomp)}`
          : "unconfined engine rejected and Seccomp: 0 container refused",
      }
    },
  ),
)

// F-07: CPU limit is never verified after provisioning.
findings.push(
  await runProbe(
    "F-07",
    "Container with NanoCpus=0 passes post-provision verification",
    "resource limit verification",
    async () => {
      const { root } = makeWorkspace("f07")
      const docker = new FakeDocker()
      docker.inspectPatch = (container) => {
        container.nanoCpus = 0
      }
      const backend = makeBackend(root, docker)
      let provisioned = false
      try {
        await backend.provision({
          policy: createHostSecurityPolicy(),
          runId: "no-cpu",
          workspacePath: "sub",
        })
        provisioned = true
      } catch (err: unknown) {
        if (!(err instanceof SandboxError)) {
          throw err
        }
      }
      return {
        vulnerable: provisioned,
        evidence: provisioned
          ? "provisioned a container reporting NanoCpus=0"
          : "rejected a container reporting NanoCpus=0",
      }
    },
  ),
)

// F-08: container user is never verified after provisioning.
findings.push(
  await runProbe(
    "F-08",
    "Root container (Config.User empty) passes post-provision verification",
    "privilege verification",
    async () => {
      const { root } = makeWorkspace("f08")
      const docker = new FakeDocker()
      docker.inspectPatch = (container) => {
        container.configUser = ""
      }
      const backend = makeBackend(root, docker)
      let provisioned = false
      try {
        await backend.provision({
          policy: createHostSecurityPolicy(),
          runId: "root-user",
          workspacePath: "sub",
        })
        provisioned = true
      } catch (err: unknown) {
        if (!(err instanceof SandboxError)) {
          throw err
        }
      }
      return {
        vulnerable: provisioned,
        evidence: provisioned
          ? "provisioned a container with an empty Config.User (root)"
          : "rejected a container with an empty Config.User",
      }
    },
  ),
)

// F-09: memory limit is bypassable because swap is unbounded.
findings.push(
  await runProbe(
    "F-09",
    "Create args omit --memory-swap so the memory cap is bypassable",
    "resource limit enforcement",
    async () => {
      const { root } = makeWorkspace("f09")
      const docker = new FakeDocker()
      const backend = makeBackend(root, docker)
      const args = backend.buildCreateArgs(
        "agent-run-swap-1234",
        root,
        createHostSecurityPolicy(),
      )
      const hasMemorySwap = args.includes("--memory-swap")
      const memory = valueAfter(args, "--memory")
      const swap = valueAfter(args, "--memory-swap")
      return {
        vulnerable: !hasMemorySwap || swap !== memory,
        evidence:
          hasMemorySwap && swap === memory
            ? `--memory-swap=${String(swap)} equals --memory=${String(memory)}`
            : `no equal --memory-swap (memory=${String(memory)}, swap=${String(swap)})`,
      }
    },
  ),
)

// F-10: the privileged docker CLI is resolved from PATH.
findings.push(
  await runProbe(
    "F-10",
    "docker executable is resolved from PATH (binary hijack)",
    "privileged binary hijack",
    async () => {
      const shimDir = makeTemp("f10")
      copyFileSync("C:\\Windows\\System32\\cmd.exe", path.join(shimDir, "docker.exe"))
      const originalPath = process.env.PATH ?? ""
      process.env.PATH = `${shimDir};${originalPath}`
      try {
        const { root } = makeWorkspace("f10-ws")
        let implicitFactoryRefused = false
        try {
          const factory = buildSpawnDockerRunner as unknown as () => DockerCliRunner
          factory()
        } catch (err: unknown) {
          if (!(err instanceof Error)) {
            throw err
          }
          implicitFactoryRefused = true
        }
        let backendWithoutExecutableRefused = false
        try {
          new DockerSandboxBackend("kiri", { authorizedWorkspaceRoot: root })
        } catch (err: unknown) {
          if (!(err instanceof SandboxError)) {
            throw err
          }
          backendWithoutExecutableRefused = true
        }
        const vulnerable = !implicitFactoryRefused || !backendWithoutExecutableRefused
        return {
          vulnerable,
          evidence: vulnerable
            ? `implicit factory accepted=${String(!implicitFactoryRefused)}; backend without executable accepted=${String(!backendWithoutExecutableRefused)}`
            : `PATH shim at ${shimDir} was never executed; factory and backend both refuse implicit resolution and require an absolute host path`,
        }
      } finally {
        process.env.PATH = originalPath
      }
    },
  ),
)

// F-11: failed provisioning leaks a running container and hides the leak.
findings.push(
  await runProbe(
    "F-11",
    "Provision failure with failing rm leaks the container silently",
    "cleanup failure",
    async () => {
      const { root } = makeWorkspace("f11")
      const docker = new FakeDocker()
      docker.failRemove = true
      docker.inspectPatch = (container) => {
        container.mountReadOnly = false
      }
      const backend = makeBackend(root, docker)
      let message = ""
      try {
        await backend.provision({
          policy: createHostSecurityPolicy(),
          runId: "cleanup-fail",
          workspacePath: "sub",
        })
      } catch (err: unknown) {
        message = err instanceof Error ? err.message : String(err)
      }
      const leaked = docker.containers.size > 0
      const lowered = message.toLowerCase()
      const reported =
        lowered.includes("leaked") ||
        lowered.includes("still present") ||
        lowered.includes("could not be removed")
      const vulnerable = leaked && !reported
      return {
        vulnerable,
        evidence: vulnerable
          ? `container still present (${docker.containers.size}) and error omitted the leak: ${message}`
          : leaked
            ? `container still present but leak reported: ${message}`
            : "no leaked container",
      }
    },
  ),
)

// F-12: security options are matched by substring.
findings.push(
  await runProbe(
    "F-12",
    "SecurityOpt no-new-privileges:false passes verification",
    "security option verification",
    async () => {
      const { root } = makeWorkspace("f12")
      const docker = new FakeDocker()
      docker.inspectPatch = (container) => {
        container.securityOpt = ["no-new-privileges:false"]
      }
      const backend = makeBackend(root, docker)
      let provisioned = false
      try {
        await backend.provision({
          policy: createHostSecurityPolicy(),
          runId: "nnp-false",
          workspacePath: "sub",
        })
        provisioned = true
      } catch (err: unknown) {
        if (!(err instanceof SandboxError)) {
          throw err
        }
      }
      return {
        vulnerable: provisioned,
        evidence: provisioned
          ? "provisioned a container with no-new-privileges:false"
          : "rejected a container with no-new-privileges:false",
      }
    },
  ),
)

// F-13: execution ignores the host policy captured at provisioning time.
findings.push(
  await runProbe(
    "F-13",
    "Execution uses the global default policy instead of the host policy",
    "host policy enforcement",
    async () => {
      const { root } = makeWorkspace("f13")
      const docker = new FakeDocker()
      const backend = makeBackend(root, docker)
      const hostPolicy = { ...createHostSecurityPolicy(), maxOutputBytes: 2048 }
      const manager = new SandboxManager(backend, hostPolicy)
      await manager.initialize()
      await manager.provisionRun("policy-run", "sub")
      await manager.executeInRun("policy-run", ["/bin/echo", "x"])
      const execCall = docker.calls.find(
        (call) => call.args[2] === "exec" && call.args.includes("/bin/echo"),
      )
      const observed = execCall?.options.maxOutputBytes
      const vulnerable = observed !== hostPolicy.maxOutputBytes
      return {
        vulnerable,
        evidence: `exec maxOutputBytes=${String(observed)} (host policy ${hostPolicy.maxOutputBytes})`,
      }
    },
  ),
)

const writeReport = (results: ReadonlyArray<Finding>): void => {
  const outDir = path.join(process.cwd(), "artifacts", "verification-output")
  mkdirSync(outDir, { recursive: true })
  const target = path.join(outDir, "sandbox-adversarial-after.json")
  writeFileSync(
    target,
    `${JSON.stringify({ generatedAt: new Date().toISOString(), findings: results }, null, 2)}\n`,
    "utf8",
  )
  console.log(`\nEvidence written to ${target}`)
}

const printTable = (results: ReadonlyArray<Finding>): void => {
  console.log("")
  console.log("Feature 007 adversarial reproduction harness")
  console.log("")
  for (const finding of results) {
    console.log(`${finding.id}  ${finding.verdict.padEnd(12)}  ${finding.title}`)
    console.log(`      category: ${finding.category}`)
    console.log(`      evidence: ${finding.evidence}`)
    console.log("")
  }
  const vulnerable = results.filter((r) => r.verdict === "VULNERABLE").length
  const blocked = results.filter((r) => r.verdict === "BLOCKED").length
  const inconclusive = results.filter((r) => r.verdict === "INCONCLUSIVE").length
  console.log(`Totals: ${vulnerable} vulnerable, ${blocked} blocked, ${inconclusive} inconclusive`)
}

printTable(findings)
writeReport(findings)
for (const dir of tempDirs) {
  if (existsSync(dir)) {
    rmSync(dir, { recursive: true, force: true })
  }
}
if (findings.some((finding) => finding.verdict === "VULNERABLE")) {
  process.exitCode = 1
}
