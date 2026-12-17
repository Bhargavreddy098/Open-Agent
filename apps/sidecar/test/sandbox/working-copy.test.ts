import { afterEach, expect, test } from "bun:test"
import { existsSync, lstatSync, mkdtempSync, mkdirSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import {
  createToolchainSecurityPolicy,
  PINNED_ALPINE_IMAGE,
  PINNED_TOOLCHAIN_IMAGE,
  SandboxErrorCode,
} from "../../src/sandbox/backend.ts"
import { createDockerSandboxManager } from "../../src/sandbox/manager.ts"
import { FakeDocker } from "../support/fake-docker.ts"

const tempDirs: Array<string> = []
afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true })
  }
})

const makeWorkspace = (label: string): {
  readonly base: string
  readonly root: string
  readonly stagingRoot: string
} => {
  const base = mkdtempSync(join(tmpdir(), `openagent-working-copy-${label}-`))
  tempDirs.push(base)
  const root = join(base, "workspace")
  const stagingRoot = join(base, "staging")
  mkdirSync(root)
  return { base, root, stagingRoot }
}

const setup = async (label: string) => {
  const { base, root, stagingRoot } = makeWorkspace(label)
  const docker = new FakeDocker()
  const manager = createDockerSandboxManager({
    workspaceRoot: root,
    dockerContext: "kiri",
    runner: docker,
    stagingRoot,
  })
  await manager.initialize()
  return { base, root, stagingRoot, docker, manager }
}

test("run composition sandbox uses the digest-pinned toolchain image and mounts a writable working copy", async () => {
  const { root, stagingRoot, docker, manager } = await setup("toolchain")
  writeFileSync(join(root, "sample.txt"), "host-data", "utf8")
  const run = await manager.provisionRun("toolchain-run", root)
  try {
    const container = docker.containers.get(run.identity.containerId)
    expect(container).toBeDefined()
    expect(container?.mountReadOnly).toBe(false)
    expect(container?.networkMode).toBe("none")
    expect(container?.readOnlyRootfs).toBe(true)
    expect(container?.configUser).toBe("1000:1000")
    expect(container?.securityOpt).toContain("no-new-privileges")
    expect(container?.capDrop).toContain("ALL")
    const mountSource = container?.mountSource ?? ""
    expect(mountSource.length).toBeGreaterThan(0)
    expect(mountSource.toLowerCase().startsWith(root.toLowerCase())).toBe(false)
    expect(readdirSync(mountSource)).toEqual(["sample.txt"])
    expect(manager.getDefaultPolicy().image).toBe(PINNED_TOOLCHAIN_IMAGE)
    expect(createToolchainSecurityPolicy().image).toBe(PINNED_TOOLCHAIN_IMAGE)
    expect(PINNED_TOOLCHAIN_IMAGE).not.toBe(PINNED_ALPINE_IMAGE)

    const createCall = docker.calls.find((call) => call.args[2] === "run" && call.args.includes("-d"))
    expect(createCall?.args).toContain(PINNED_TOOLCHAIN_IMAGE)
    expect(createCall?.args).toContain("--network")
    expect(createCall?.args[createCall.args.indexOf("--network") + 1]).toBe("none")
    expect(createCall?.args).toContain("--read-only")
    const mountArg = createCall?.args[createCall.args.indexOf("--mount") + 1] ?? ""
    expect(mountArg).toContain("type=bind")
    expect(mountArg).toContain("target=/workspace")
    expect(mountArg).not.toContain("readonly")
    if (process.platform !== "win32") {
      expect(lstatSync(mountSource).mode & 0o222).not.toBe(0)
    }
  } finally {
    await manager.disposeRun("toolchain-run")
  }
  expect(docker.containers.size).toBe(0)
  expect(readdirSync(stagingRoot)).toEqual([])
})

test("host workspace stays untouched until an approved working-copy diff is applied", async () => {
  const { root, stagingRoot, docker, manager } = await setup("diff")
  mkdirSync(join(root, "sub"))
  writeFileSync(join(root, "keep.txt"), "keep", "utf8")
  writeFileSync(join(root, "edit.txt"), "before", "utf8")
  writeFileSync(join(root, "delete.txt"), "old", "utf8")
  writeFileSync(join(root, "sub", "inner.txt"), "inner", "utf8")

  const run = await manager.provisionRun("diff-run", root)
  try {
    const workingDir = docker.containers.get(run.identity.containerId)?.mountSource ?? ""
    expect(workingDir.length).toBeGreaterThan(0)
    writeFileSync(join(workingDir, "edit.txt"), "after", "utf8")
    rmSync(join(workingDir, "delete.txt"))
    writeFileSync(join(workingDir, "added.txt"), "new", "utf8")
    mkdirSync(join(workingDir, "nested"))
    writeFileSync(join(workingDir, "nested", "new.txt"), "nested", "utf8")

    // Container-style writes only touched the host-owned working copy.
    expect(await Bun.file(join(root, "edit.txt")).text()).toBe("before")
    expect(existsSync(join(root, "delete.txt"))).toBe(true)
    expect(existsSync(join(root, "added.txt"))).toBe(false)
    expect(existsSync(join(root, "nested"))).toBe(false)

    const diff = await manager.inspectWorkingCopyDiff("diff-run")
    expect(diff.runId).toBe("diff-run")
    expect(diff.digest).toMatch(/^sha256:[a-f0-9]{64}$/)
    expect(diff.files.map((entry) => [entry.path, entry.kind])).toEqual([
      ["added.txt", "added"],
      ["delete.txt", "deleted"],
      ["edit.txt", "modified"],
      ["nested/new.txt", "added"],
    ])
    const again = await manager.inspectWorkingCopyDiff("diff-run")
    expect(again).toEqual(diff)

    await expect(
      manager.applyApprovedWorkingCopyChanges("diff-run", { diffDigest: "sha256:" + "0".repeat(64) }),
    ).rejects.toMatchObject({ code: SandboxErrorCode.PolicyViolation })
    expect(await Bun.file(join(root, "edit.txt")).text()).toBe("before")

    const applied = await manager.applyApprovedWorkingCopyChanges("diff-run", { diffDigest: diff.digest })
    expect(applied).toEqual(diff.files)
    expect(await Bun.file(join(root, "keep.txt")).text()).toBe("keep")
    expect(await Bun.file(join(root, "edit.txt")).text()).toBe("after")
    expect(existsSync(join(root, "delete.txt"))).toBe(false)
    expect(await Bun.file(join(root, "added.txt")).text()).toBe("new")
    expect(await Bun.file(join(root, "nested", "new.txt")).text()).toBe("nested")
    expect(await Bun.file(join(root, "sub", "inner.txt")).text()).toBe("inner")
  } finally {
    await manager.disposeRun("diff-run")
  }
  expect(docker.containers.size).toBe(0)
  expect(readdirSync(stagingRoot)).toEqual([])
})

test("approved apply rejects host conflict without partial writes or unrelated file loss", async () => {
  const { root, docker, manager } = await setup("conflict")
  writeFileSync(join(root, "edit.txt"), "before", "utf8")
  writeFileSync(join(root, "unrelated.txt"), "unrelated", "utf8")
  const run = await manager.provisionRun("conflict-run", root)
  try {
    const workingDir = docker.containers.get(run.identity.containerId)?.mountSource ?? ""
    writeFileSync(join(workingDir, "edit.txt"), "agent", "utf8")
    writeFileSync(join(workingDir, "added.txt"), "new", "utf8")
    const diff = await manager.inspectWorkingCopyDiff("conflict-run")
    writeFileSync(join(root, "edit.txt"), "user-edit", "utf8")

    await expect(
      manager.applyApprovedWorkingCopyChanges("conflict-run", { diffDigest: diff.digest }),
    ).rejects.toMatchObject({
      code: SandboxErrorCode.PolicyViolation,
      message: expect.stringContaining("Workspace apply conflict"),
    })
    expect(await Bun.file(join(root, "edit.txt")).text()).toBe("user-edit")
    expect(existsSync(join(root, "added.txt"))).toBe(false)
    expect(await Bun.file(join(root, "unrelated.txt")).text()).toBe("unrelated")
  } finally {
    await manager.disposeRun("conflict-run")
  }
})

test("working-copy diff rejects symlink escape entries fail-closed", async () => {
  const { base, root, docker, manager } = await setup("symlink")
  writeFileSync(join(root, "sample.txt"), "sample", "utf8")
  const outside = join(base, "outside")
  mkdirSync(outside)
  writeFileSync(join(outside, "secret.txt"), "SECRET", "utf8")
  const run = await manager.provisionRun("symlink-run", root)
  try {
    const workingDir = docker.containers.get(run.identity.containerId)?.mountSource ?? ""
    symlinkSync(outside, join(workingDir, "escape"), process.platform === "win32" ? "junction" : "dir")
    await expect(manager.inspectWorkingCopyDiff("symlink-run")).rejects.toMatchObject({
      code: SandboxErrorCode.PolicyViolation,
      message: expect.stringContaining("symbolic link"),
    })
    expect(await Bun.file(join(root, "sample.txt")).text()).toBe("sample")
    expect(existsSync(join(root, "escape"))).toBe(false)
  } finally {
    await manager.disposeRun("symlink-run")
  }
})

test("working copy changes made after inspection are rejected by the stale approval digest", async () => {
  const { root, docker, manager } = await setup("stale")
  writeFileSync(join(root, "sample.txt"), "sample", "utf8")
  const run = await manager.provisionRun("stale-run", root)
  try {
    const workingDir = docker.containers.get(run.identity.containerId)?.mountSource ?? ""
    writeFileSync(join(workingDir, "added.txt"), "first", "utf8")
    const diff = await manager.inspectWorkingCopyDiff("stale-run")
    writeFileSync(join(workingDir, "added.txt"), "tampered", "utf8")
    await expect(
      manager.applyApprovedWorkingCopyChanges("stale-run", { diffDigest: diff.digest }),
    ).rejects.toMatchObject({
      code: SandboxErrorCode.PolicyViolation,
      message: expect.stringContaining("does not match the current working copy"),
    })
    expect(existsSync(join(root, "added.txt"))).toBe(false)
  } finally {
    await manager.disposeRun("stale-run")
  }
})
