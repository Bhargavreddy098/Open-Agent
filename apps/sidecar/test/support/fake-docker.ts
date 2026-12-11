/**
 * Shared fake Docker CLI runner used by the Feature 007 offline suites.
 *
 * It emulates the subset of `docker` the sandbox backend uses: engine info,
 * image inspection, detached container creation, container inspection, exec,
 * kill, and forced removal. It intentionally mirrors real engine payloads
 * (Config.User, MemorySwap, NanoCpus, Seccomp in /proc/self/status) so that a
 * regression in the backend's post-provision verification is observable.
 */
import { readFileSync } from "node:fs"
import path from "node:path"
import type {
  DockerCliResult,
  DockerCliRunner,
  DockerCliRunOptions,
} from "../../src/docker-sandbox-backend.ts"
import { PINNED_ALPINE_IMAGE } from "../../src/sandbox-backend.ts"

export const MIB = 1024 * 1024

export const DEFAULT_PROC_STATUS = [
  "Name:\tsh",
  "NoNewPrivs:\t1",
  "Seccomp:\t2",
  "Seccomp_filters:\t1",
  "CapInh:\t0000000000000000",
  "CapPrm:\t0000000000000000",
  "CapEff:\t0000000000000000",
  "CapBnd:\t0000000000000000",
  "CapAmb:\t0000000000000000",
].join("\n")

export interface RecordedCall {
  readonly args: ReadonlyArray<string>
  readonly options: DockerCliRunOptions
}

export interface FakeMount {
  readonly Type: string
  readonly Source: string
  readonly Destination: string
  readonly RW: boolean
}

export interface FakeContainer {
  id: string
  mountSource: string
  mountDestination: string
  mountReadOnly: boolean
  securityOpt: Array<string>
  capDrop: Array<string>
  networkMode: string
  readOnlyRootfs: boolean
  memory: number
  memorySwap: number
  nanoCpus: number
  pidsLimit: number
  configUser: string
  procStatus: string
  tmpfs: ReadonlyArray<string>
}

export interface InspectPayload {
  readonly Id: string
  readonly State: { readonly Running: boolean; readonly ExitCode: number }
  readonly Config: { readonly User: string }
  readonly HostConfig: {
    readonly NetworkMode: string
    readonly ReadonlyRootfs: boolean
    readonly CapDrop: ReadonlyArray<string>
    readonly SecurityOpt: ReadonlyArray<string>
    readonly Memory: number
    readonly MemorySwap: number
    readonly NanoCpus: number
    readonly PidsLimit: number
  }
  readonly Mounts: ReadonlyArray<FakeMount>
}

export const okResult = (stdout: string, exitCode = 0): DockerCliResult => ({
  exitCode,
  stdout,
  stderr: "",
  timedOut: false,
  aborted: false,
  truncated: false,
})

export const errorResult = (stderr: string, exitCode = 1): DockerCliResult => ({
  exitCode,
  stdout: "",
  stderr,
  timedOut: false,
  aborted: false,
  truncated: false,
})

export const valueAfter = (
  args: ReadonlyArray<string>,
  flag: string,
): string | undefined => {
  const idx = args.indexOf(flag)
  if (idx < 0) {
    return undefined
  }
  return args[idx + 1]
}

export const lastArg = (args: ReadonlyArray<string>): string => args[args.length - 1] ?? ""

const collectValues = (
  args: ReadonlyArray<string>,
  flag: string,
): Array<string> | undefined => {
  const values: Array<string> = []
  for (let i = 0; i < args.length; i += 1) {
    if (args[i] === flag) {
      const value = args[i + 1]
      if (value !== undefined) {
        values.push(value)
      }
    }
  }
  return values.length > 0 ? values : undefined
}

const tmpfsOutput = (tmpfs: ReadonlyArray<string>): string => {
  const df = ["Filesystem 1K-blocks Used Available Use% Mounted on"]
  const mounts: string[] = []
  for (const spec of tmpfs) {
    const [target, ...flags] = spec.split(/[:,]/)
    const sizeMiB = Number(flags.find((flag) => flag.startsWith("size="))?.slice(5, -1) ?? 1024)
    const options = flags.filter((flag) => !flag.startsWith("size="))
    df.push(`tmpfs ${sizeMiB * 1024} 0 ${sizeMiB * 1024} 0% ${target}`)
    mounts.push(`tmpfs ${target} tmpfs ${[...options, `size=${sizeMiB * 1024}k`].join(",")} 0 0`)
  }
  return [...df, ...mounts].join("\n")
}

export class FakeDocker implements DockerCliRunner {
  readonly calls: Array<RecordedCall> = []
  readonly containers = new Map<string, FakeContainer>()
  securityOptions: Array<string> = ["name=seccomp,profile=builtin", "name=cgroupns"]
  infoExitCode = 0
  /** Fail only `container rm` / `rm`, leaving the container present. */
  failRemove = false
  /** Fail only `container kill`. */
  failKill = false
  inspectError: DockerCliResult | undefined
  tmpfsPatch: (spec: string) => string = (spec) => spec
  /** Mutates a container immediately before a full inspect payload is returned. */
  inspectPatch: ((container: FakeContainer) => void) | undefined = undefined
  /** Lets a test override exec handling for a specific command. */
  execOverride:
    | ((
        container: FakeContainer,
        command: ReadonlyArray<string>,
      ) => DockerCliResult | undefined)
    | undefined = undefined

  async run(
    args: ReadonlyArray<string>,
    options: DockerCliRunOptions,
  ): Promise<DockerCliResult> {
    this.calls.push({ args: [...args], options })
    if (args[0] !== "--context") {
      return errorResult(`unexpected docker invocation without --context: ${args.join(" ")}`)
    }
    const sub = args.slice(2)
    const head = sub[0] ?? ""

    if (head === "info") {
      if (this.infoExitCode !== 0) {
        return errorResult("cannot connect to engine", this.infoExitCode)
      }
      return okResult(`27.5.1|${JSON.stringify(this.securityOptions)}`)
    }
    if (head === "image" && sub[1] === "inspect") {
      return okResult(`sha256:444018b91268|["${PINNED_ALPINE_IMAGE}"]`)
    }
    if (head === "run" && sub.includes("-d")) {
      return this.handleCreate(sub)
    }
    if (head === "run" && sub.includes("--rm") && lastArg(sub).startsWith("df -k /tmp /var/tmp")) {
      return okResult(`${tmpfsOutput(this.readTmpfs(sub))}\ntmp-ok\n`)
    }
    if (head === "container" && sub[1] === "inspect") {
      return this.handleInspect(sub)
    }
    if (head === "exec") {
      return this.handleExec(sub)
    }
    if (head === "container" && sub[1] === "kill") {
      return this.handleKill(lastArg(sub))
    }
    if (head === "container" && sub[1] === "rm") {
      return this.handleRemove(lastArg(sub))
    }
    if (head === "rm") {
      return this.handleRemove(lastArg(sub))
    }
    return okResult("")
  }

  seedContainer(id: string, overrides: Partial<FakeContainer> = {}): FakeContainer {
    const container: FakeContainer = {
      id,
      mountSource: "",
      mountDestination: "/workspace",
      mountReadOnly: true,
      securityOpt: ["no-new-privileges"],
      capDrop: ["ALL"],
      networkMode: "none",
      readOnlyRootfs: true,
      memory: 512 * MIB,
      memorySwap: 512 * MIB,
      nanoCpus: 500_000_000,
      pidsLimit: 256,
      configUser: "1000:1000",
      procStatus: DEFAULT_PROC_STATUS,
      tmpfs: [],
      ...overrides,
    }
    this.containers.set(id, container)
    return container
  }

  private handleCreate(sub: ReadonlyArray<string>): DockerCliResult {
    const name = valueAfter(sub, "--name") ?? `anonymous-${this.containers.size}`
    const mount = this.parseMount(sub)
    const memory = Number.parseInt(valueAfter(sub, "--memory") ?? "512", 10) * MIB
    const swapArg = valueAfter(sub, "--memory-swap")
    // Real engines default MemorySwap to 2x Memory when the flag is omitted.
    const memorySwap = swapArg === undefined ? memory * 2 : Number.parseInt(swapArg, 10) * MIB
    this.seedContainer(name, {
      mountSource: mount.source,
      mountDestination: mount.target,
      mountReadOnly: mount.readOnly,
      securityOpt: [...(collectValues(sub, "--security-opt") ?? ["no-new-privileges"])],
      capDrop: [...(collectValues(sub, "--cap-drop") ?? ["ALL"])],
      networkMode: valueAfter(sub, "--network") ?? "none",
      readOnlyRootfs: sub.includes("--read-only"),
      memory,
      memorySwap,
      nanoCpus: Math.round(Number.parseFloat(valueAfter(sub, "--cpus") ?? "0.5") * 1_000_000_000),
      pidsLimit: Number.parseInt(valueAfter(sub, "--pids-limit") ?? "256", 10),
      configUser: valueAfter(sub, "--user") ?? "",
      tmpfs: this.readTmpfs(sub),
    })
    return okResult("deadbeef1234")
  }

  private readTmpfs(sub: ReadonlyArray<string>): ReadonlyArray<string> {
    return (collectValues(sub, "--tmpfs") ?? []).map(this.tmpfsPatch)
  }

  private parseMount(sub: ReadonlyArray<string>): {
    readonly source: string
    readonly target: string
    readonly readOnly: boolean
  } {
    const mountArg = valueAfter(sub, "--mount")
    if (mountArg !== undefined) {
      const parts = mountArg.split(",")
      const source = parts.find((p) => p.startsWith("source="))?.slice("source=".length) ?? ""
      const target = parts.find((p) => p.startsWith("target="))?.slice("target=".length) ?? ""
      return { source, target, readOnly: parts.includes("readonly") }
    }
    const volumeArg = valueAfter(sub, "-v")
    if (volumeArg !== undefined) {
      const modeIdx = volumeArg.lastIndexOf(":")
      const destIdx = volumeArg.lastIndexOf(":", modeIdx - 1)
      if (modeIdx > 0 && destIdx > 0) {
        return {
          source: volumeArg.slice(0, destIdx),
          target: volumeArg.slice(destIdx + 1, modeIdx),
          readOnly: volumeArg.slice(modeIdx + 1) === "ro",
        }
      }
    }
    return { source: "", target: "", readOnly: false }
  }

  private handleInspect(sub: ReadonlyArray<string>): DockerCliResult {
    if (this.inspectError) return this.inspectError
    const id = lastArg(sub)
    const container = this.containers.get(id)
    if (container === undefined) {
      return errorResult(`Error response from daemon: No such container: ${id}`)
    }
    if (sub.includes("{{.State.Running}}")) {
      return okResult("true")
    }
    this.inspectPatch?.(container)
    return okResult(JSON.stringify([this.toInspect(container)]))
  }

  private toInspect(container: FakeContainer): InspectPayload {
    const mounts: Array<FakeMount> = []
    if (container.mountDestination.length > 0) {
      mounts.push({
        Type: "bind",
        Source: container.mountSource,
        Destination: container.mountDestination,
        RW: !container.mountReadOnly,
      })
    }
    mounts.push({ Type: "tmpfs", Source: "", Destination: "/tmp", RW: true })
    return {
      Id: container.id,
      State: { Running: true, ExitCode: 0 },
      Config: { User: container.configUser },
      HostConfig: {
        NetworkMode: container.networkMode,
        ReadonlyRootfs: container.readOnlyRootfs,
        CapDrop: [...container.capDrop],
        SecurityOpt: [...container.securityOpt],
        Memory: container.memory,
        MemorySwap: container.memorySwap,
        NanoCpus: container.nanoCpus,
        PidsLimit: container.pidsLimit,
      },
      Mounts: mounts,
    }
  }

  private handleExec(sub: ReadonlyArray<string>): DockerCliResult {
    const workdirIdx = sub.indexOf("--workdir")
    const idIdx = workdirIdx >= 0 ? workdirIdx + 2 : 1
    const id = sub[idIdx] ?? ""
    const command = sub.slice(idIdx + 1)
    const container = this.containers.get(id)
    if (container === undefined) {
      return errorResult(`Error response from daemon: No such container: ${id}`)
    }
    const override = this.execOverride?.(container, command)
    if (override !== undefined) {
      return override
    }
    const target = command[1]
    if (command[0] === "/bin/sh" && target === "-c" && command[2]?.startsWith("df -k /tmp /var/tmp")) {
      return okResult(tmpfsOutput(container.tmpfs))
    }
    if (command[0] === "/bin/cat" && target === "/proc/self/status") {
      return okResult(container.procStatus)
    }
    if (
      command[0] === "/bin/cat" &&
      target !== undefined &&
      target.startsWith("/workspace/")
    ) {
      const rel = target.slice("/workspace/".length)
      const hostPath = path.join(container.mountSource, rel)
      try {
        return okResult(readFileSync(hostPath, "utf8"))
      } catch (err: unknown) {
        return errorResult(err instanceof Error ? err.message : String(err))
      }
    }
    return okResult("exec-ok")
  }

  private handleKill(id: string): DockerCliResult {
    if (this.failKill) {
      return errorResult("daemon permission denied")
    }
    if (!this.containers.has(id)) {
      return errorResult(`Error response from daemon: No such container: ${id}`)
    }
    return okResult(id)
  }

  private handleRemove(id: string): DockerCliResult {
    if (this.failRemove) {
      return errorResult("daemon permission denied")
    }
    if (!this.containers.has(id)) {
      return errorResult(`Error response from daemon: No such container: ${id}`)
    }
    this.containers.delete(id)
    return okResult(id)
  }
}
