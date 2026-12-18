import { afterEach, describe, expect, test } from "bun:test"
import { execFileSync } from "node:child_process"
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { createWorkspaceFiles, WorkspaceFileError } from "../../src/workspace/files.ts"
import { createWorkspaceGit } from "../../src/workspace/git.ts"
import { createWorkspaceChanges } from "../../src/workspace/changes.ts"
import { parseUnifiedDiff } from "../../src/workspace/diff.ts"

const cleanup: Array<() => void> = []

afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const token = "a".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }

const tempDir = (prefix: string): string => {
  const dir = mkdtempSync(join(tmpdir(), prefix))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

const filesFixture = () => {
  const root = tempDir("openagent-files-")
  mkdirSync(join(root, "src"), { recursive: true })
  mkdirSync(join(root, ".git"), { recursive: true })
  mkdirSync(join(root, "node_modules/pkg"), { recursive: true })
  writeFileSync(join(root, "src/app.ts"), "line one\nline two\nline three\n", "utf8")
  writeFileSync(join(root, "README.md"), "# Readme\nworkspace search needle\n", "utf8")
  writeFileSync(join(root, ".git/config"), "[core]\n", "utf8")
  writeFileSync(join(root, "node_modules/pkg/index.js"), "ignored", "utf8")
  writeFileSync(join(root, "image.png"), Buffer.from([137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 0]))
  writeFileSync(join(root, "blob.bin"), Buffer.from([0, 1, 2, 3, 4]))
  return { root, files: createWorkspaceFiles({ root }) }
}

describe("6.2 workspace files service", () => {
  test("lists bounded trees and reads text, line ranges, images and binary metadata", () => {
    const { files } = filesFixture()
    const nodes = files.tree("", 2)
    const paths = nodes.map((node) => node.path)
    expect(paths).toContain("src")
    expect(paths).toContain("src/app.ts")
    expect(paths).toContain("README.md")
    expect(paths).not.toContain(".git")
    expect(paths).not.toContain(".git/config")
    expect(paths).not.toContain("node_modules")

    const text = files.read("src/app.ts")
    expect(text).toMatchObject({
      kind: "text",
      path: "src/app.ts",
      language: "typescript",
      totalLines: 4,
      startLine: 1,
      endLine: 4,
      truncated: false,
    })
    if (text.kind === "text") expect(text.content).toBe("line one\nline two\nline three\n")

    const range = files.read("src/app.ts", 2, 2)
    if (range.kind === "text") {
      expect(range.content).toBe("line two")
      expect(range.startLine).toBe(2)
      expect(range.endLine).toBe(2)
      expect(range.truncated).toBe(true)
    }

    const image = files.read("image.png")
    expect(image).toMatchObject({ kind: "image", mimeType: "image/png", truncated: false })
    if (image.kind === "image") {
      expect(Buffer.from(image.dataBase64 ?? "", "base64")[0]).toBe(137)
    }
    expect(files.read("blob.bin")).toMatchObject({ kind: "binary", mimeType: "application/octet-stream" })
  })

  test("rejects traversal, absolute paths, symlink escapes and git metadata", () => {
    const { root, files } = filesFixture()
    const outside = join(tempDir("openagent-outside-"), "secret.txt")
    writeFileSync(outside, "secret", "utf8")
    for (const bad of ["../outside.txt", "src/../../secret.txt", "/etc/passwd", "C:/Windows/win.ini", "src\\app.ts", "a/./b"]) {
      expect(() => files.read(bad)).toThrow(WorkspaceFileError)
    }
    expect(() => files.read(".git/config")).toThrow(WorkspaceFileError)
    expect(() => files.tree("../")).toThrow(WorkspaceFileError)
    expect(() => files.tree("", 9)).toThrow(WorkspaceFileError)
    try {
      symlinkSync(root, join(root, "link-outside"), "junction")
      expect(() => files.tree("link-outside")).toThrow(WorkspaceFileError)
    } catch (error) {
      expect(String(error)).toMatch(/EPERM|EACCES|operation not permitted|privilege/i)
    }
  })

  test("searches file names and bounded text content", () => {
    const { files } = filesFixture()
    const nameMatches = files.search("README", 10)
    expect(nameMatches.some((match) => match.path === "README.md" && match.kind === "name")).toBe(true)
    const contentMatches = files.search("needle", 10)
    expect(contentMatches).toContainEqual({
      path: "README.md",
      kind: "content",
      line: 2,
      preview: "workspace search needle",
    })
    expect(() => files.search("", 10)).toThrow(WorkspaceFileError)
    expect(() => files.search("x", 0)).toThrow(WorkspaceFileError)
  })

  test("serves tree, content and search routes without accepting path escapes", async () => {
    const { files } = filesFixture()
    const app = createSidecarApp({ token, workspaceFiles: files })
    const tree = await app(new Request("http://127.0.0.1/v1/workspace/files/tree?depth=2", { headers }))
    expect(tree.status).toBe(200)
    const treeJson = await tree.json() as { nodes: Array<{ path: string }> }
    expect(treeJson.nodes.some((node) => node.path === "README.md")).toBe(true)

    const content = await app(new Request("http://127.0.0.1/v1/workspace/files/content?path=src/app.ts&startLine=1&endLine=1", { headers }))
    expect(content.status).toBe(200)
    expect(await content.json()).toMatchObject({ kind: "text", content: "line one", startLine: 1, endLine: 1 })

    const escape = await app(new Request("http://127.0.0.1/v1/workspace/files/content?path=../outside.txt", { headers }))
    expect(escape.status).toBe(400)
    expect(await escape.json()).toMatchObject({ error: { code: "WORKSPACE_INVALID_PATH" } })

    const search = await app(new Request("http://127.0.0.1/v1/workspace/files/search?q=needle&limit=5", { headers }))
    expect(search.status).toBe(200)
    const searchJson = await search.json() as { matches: Array<{ path: string }> }
    expect(searchJson.matches[0]?.path).toBe("README.md")

    const badDepth = await app(new Request("http://127.0.0.1/v1/workspace/files/tree?depth=0", { headers }))
    expect(badDepth.status).toBe(400)
    const unauth = await app(new Request("http://127.0.0.1/v1/workspace/files/tree"))
    expect(unauth.status).toBe(401)
  })
})

const git = (cwd: string, args: ReadonlyArray<string>): string =>
  execFileSync("git", [...args], { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] })

const gitFixture = (): { repo: string; remote: string } => {
  const repo = tempDir("openagent-git-")
  git(repo, ["init", "-b", "main"])
  git(repo, ["config", "user.email", "test@openagent.invalid"])
  git(repo, ["config", "user.name", "OpenAgent Test"])
  git(repo, ["config", "commit.gpgsign", "false"])
  writeFileSync(join(repo, "README.md"), "# fixture\n", "utf8")
  const remote = tempDir("openagent-remote-")
  git(remote, ["init", "--bare"])
  git(repo, ["remote", "add", "origin", remote])
  return { repo, remote }
}

describe("6.4 workspace git service", () => {
  test("requires approval for writes, stages/commits and never accepts force push arguments", async () => {
    const { repo } = gitFixture()
    const service = createWorkspaceGit({ repoPath: repo })
    const initial = await service.status()
    expect(initial.branch).toBe("main")
    expect(initial.clean).toBe(false)
    expect(initial.files).toContainEqual({
      path: "README.md",
      indexStatus: "?",
      worktreeStatus: "?",
      untracked: true,
    })

    let allow = false
    const app = createSidecarApp({
      token,
      workspaceFiles: createWorkspaceFiles({ root: repo }),
      workspaceGit: service,
      authorizeGit: () => allow,
    })
    const denied = await app(new Request("http://127.0.0.1/v1/workspace/git/stage", {
      method: "POST", headers, body: JSON.stringify({ paths: ["README.md"] }),
    }))
    expect(denied.status).toBe(403)
    expect(await denied.json()).toMatchObject({ error: { code: "GIT_APPROVAL_REQUIRED" } })

    allow = true
    const staged = await app(new Request("http://127.0.0.1/v1/workspace/git/stage", {
      method: "POST", headers, body: JSON.stringify({ paths: ["README.md"] }),
    }))
    expect(staged.status).toBe(200)
    const diff = await app(new Request("http://127.0.0.1/v1/workspace/git/diff?staged=true", { headers }))
    expect(diff.status).toBe(200)
    const diffJson = await diff.json() as { staged: boolean; diff: string }
    expect(diffJson.staged).toBe(true)
    expect(diffJson.diff).toContain("README.md")

    const committed = await app(new Request("http://127.0.0.1/v1/workspace/git/commit", {
      method: "POST", headers, body: JSON.stringify({ message: "Initial commit" }),
    }))
    expect(committed.status).toBe(200)
    const commitJson = await committed.json() as { hash: string }
    expect(commitJson.hash.length).toBeGreaterThan(8)
    const status = await app(new Request("http://127.0.0.1/v1/workspace/git/status", { headers }))
    expect(await status.json()).toMatchObject({ clean: true, files: [] })
    const log = await app(new Request("http://127.0.0.1/v1/workspace/git/log?limit=5", { headers }))
    const logJson = await log.json() as { commits: Array<{ summary: string }> }
    expect(logJson.commits[0]?.summary).toBe("Initial commit")
    const branches = await app(new Request("http://127.0.0.1/v1/workspace/git/branches", { headers }))
    expect(await branches.json()).toEqual({ branches: [{ name: "main", current: true }] })

    const pushed = await app(new Request("http://127.0.0.1/v1/workspace/git/push", {
      method: "POST", headers, body: JSON.stringify({ branch: "main" }),
    }))
    expect(pushed.status).toBe(200)
    expect(await pushed.json()).toMatchObject({ branch: "main" })

    for (const branch of ["--force", "+main", "-f", "main..other", "bad branch"]) {
      const rejected = await app(new Request("http://127.0.0.1/v1/workspace/git/push", {
        method: "POST", headers, body: JSON.stringify({ branch }),
      }))
      expect(rejected.status).toBe(400)
      expect(await rejected.json()).toMatchObject({ error: { code: "GIT_INVALID_BRANCH" } })
    }

    const badPath = await app(new Request("http://127.0.0.1/v1/workspace/git/stage", {
      method: "POST", headers, body: JSON.stringify({ paths: ["../outside.txt"] }),
    }))
    expect(badPath.status).toBe(400)
    expect(await badPath.json()).toMatchObject({ error: { code: "GIT_INVALID_PATH" } })

    const untrackedForUnstage = await app(new Request("http://127.0.0.1/v1/workspace/git/unstage", {
      method: "POST", headers, body: JSON.stringify({ paths: ["README.md"] }),
    }))
    expect(untrackedForUnstage.status).toBe(200)
    expect(await untrackedForUnstage.json()).toEqual({ unstaged: ["README.md"] })
  })
})

describe("6.3 diff parser and changes panel", () => {
  test("parses unified diffs into hunks with unified and side-by-side rows", () => {
    const raw = [
      "diff --git a/src/a.txt b/src/a.txt",
      "index 1111111..2222222 100644",
      "--- a/src/a.txt",
      "+++ b/src/a.txt",
      "@@ -1,3 +1,3 @@",
      " keep",
      "-old value",
      "+new value",
      " tail",
      "",
    ].join("\n")
    const parsed = parseUnifiedDiff(raw)
    expect(parsed).toHaveLength(1)
    const file = parsed[0]!
    expect(file.oldPath).toBe("src/a.txt")
    expect(file.newPath).toBe("src/a.txt")
    expect(file.additions).toBe(1)
    expect(file.deletions).toBe(1)
    const hunk = file.hunks[0]!
    expect(hunk.lines).toEqual([
      { kind: "context", oldLine: 1, newLine: 1, text: "keep" },
      { kind: "remove", oldLine: 2, newLine: null, text: "old value" },
      { kind: "add", oldLine: null, newLine: 2, text: "new value" },
      { kind: "context", oldLine: 3, newLine: 3, text: "tail" },
    ])
    expect(hunk.sideBySide).toEqual([
      { kind: "context", left: { line: 1, text: "keep" }, right: { line: 1, text: "keep" } },
      { kind: "change", left: { line: 2, text: "old value" }, right: { line: 2, text: "new value" } },
      { kind: "context", left: { line: 3, text: "tail" }, right: { line: 3, text: "tail" } },
    ])
    expect(parseUnifiedDiff("diff --git a/img.png b/img.png\nBinary files a/img.png and b/img.png differ\n"))
      .toEqual([{ oldPath: "img.png", newPath: "img.png", binary: true, additions: 0, deletions: 0, hunks: [] }])
  })

  test("lists changes, returns parsed diffs and rejects stale-digest reverts", async () => {
    const { repo } = gitFixture()
    git(repo, ["add", "README.md"])
    git(repo, ["commit", "-m", "baseline"])
    writeFileSync(join(repo, "README.md"), "# fixture\nchanged line\n", "utf8")
    writeFileSync(join(repo, "new.txt"), "brand new\n", "utf8")
    const gitService = createWorkspaceGit({ repoPath: repo })
    const changes = createWorkspaceChanges({ git: gitService, repoPath: repo })

    const listed = await changes.list()
    expect(listed.changes.map((file) => `${file.status}:${file.path}`).sort()).toEqual([
      "added:new.txt",
      "modified:README.md",
    ])
    const readme = listed.changes.find((file) => file.path === "README.md")!
    expect(readme.digest).not.toBeNull()
    expect(readme.staged).toBe(false)
    const untracked = listed.changes.find((file) => file.path === "new.txt")!
    expect(untracked.untracked).toBe(true)

    const diff = await changes.diff("README.md")
    expect(diff.unstaged).toHaveLength(1)
    expect(diff.unstaged[0]?.additions).toBe(1)
    expect(diff.unstaged[0]?.hunks[0]?.sideBySide.some((row) => row.kind === "add" && row.right?.text === "changed line")).toBe(true)

    let allow = false
    const app = createSidecarApp({
      token,
      workspaceChanges: changes,
      authorizeGit: () => allow,
    })
    const changesRoute = await app(new Request("http://127.0.0.1/v1/workspace/changes", { headers }))
    expect(changesRoute.status).toBe(200)
    const diffRoute = await app(new Request("http://127.0.0.1/v1/workspace/changes/diff?path=README.md", { headers }))
    expect(diffRoute.status).toBe(200)
    expect(await diffRoute.json()).toMatchObject({ path: "README.md", staged: [] })

    const denied = await app(new Request("http://127.0.0.1/v1/workspace/changes/revert", {
      method: "POST", headers, body: JSON.stringify({ path: "README.md", expectedDigest: readme.digest }),
    }))
    expect(denied.status).toBe(403)
    expect(await denied.json()).toMatchObject({ error: { code: "GIT_APPROVAL_REQUIRED" } })

    allow = true
    const conflict = await app(new Request("http://127.0.0.1/v1/workspace/changes/revert", {
      method: "POST", headers, body: JSON.stringify({ path: "README.md", expectedDigest: "stale-digest" }),
    }))
    expect(conflict.status).toBe(409)
    expect(await conflict.json()).toMatchObject({ error: { code: "CHANGES_CONFLICT" } })

    const reverted = await app(new Request("http://127.0.0.1/v1/workspace/changes/revert", {
      method: "POST", headers, body: JSON.stringify({ path: "README.md", expectedDigest: readme.digest }),
    }))
    expect(reverted.status).toBe(200)
    expect(await reverted.json()).toEqual({ path: "README.md", reverted: true })
    expect(readFileSync(join(repo, "README.md"), "utf8").replace(/\r\n/g, "\n")).toBe("# fixture\n")

    const removed = await app(new Request("http://127.0.0.1/v1/workspace/changes/revert", {
      method: "POST", headers, body: JSON.stringify({ path: "new.txt", expectedDigest: untracked.digest }),
    }))
    expect(removed.status).toBe(200)
    expect(existsSync(join(repo, "new.txt"))).toBe(false)

    const noChanges = await app(new Request("http://127.0.0.1/v1/workspace/changes/revert", {
      method: "POST", headers, body: JSON.stringify({ path: "README.md", expectedDigest: readme.digest }),
    }))
    expect(noChanges.status).toBe(404)
    expect(await noChanges.json()).toMatchObject({ error: { code: "CHANGES_NOT_FOUND" } })

    const escape = await app(new Request("http://127.0.0.1/v1/workspace/changes/diff?path=../secret", { headers }))
    expect(escape.status).toBe(400)
    expect(await escape.json()).toMatchObject({ error: { code: "CHANGES_INVALID_PATH" } })
  })
})

describe("6.4 git fetch, fast-forward pull and stash", () => {
  test("requires approval for network/stash writes and validates arguments", async () => {
    const { repo } = gitFixture()
    const service = createWorkspaceGit({ repoPath: repo })
    const initial = await service.status()
    expect(initial.clean).toBe(false)
    git(repo, ["add", "README.md"])
    git(repo, ["commit", "-m", "base"])
    git(repo, ["push", "-u", "origin", "main"])

    expect(await service.fetch()).toHaveProperty("output")
    expect(await service.pull()).toHaveProperty("output")
    expect(await service.stashList()).toEqual([])
    writeFileSync(join(repo, "README.md"), "# modified\n", "utf8")
    await service.stashPush("wip work")
    const stashes = await service.stashList()
    expect(stashes).toHaveLength(1)
    expect(stashes[0]?.message).toContain("wip work")
    expect((await service.status()).clean).toBe(true)
    await service.stashApply(0)
    expect((await service.status()).clean).toBe(false)
    await service.stashDrop(0)
    expect(await service.stashList()).toEqual([])
    await expect(service.stashApply(-1)).rejects.toMatchObject({ code: "INVALID_REQUEST" })
    await expect(service.stashPush("bad\nmessage")).rejects.toMatchObject({ code: "INVALID_REQUEST" })

    let allow = false
    const app = createSidecarApp({ token, workspaceGit: service, authorizeGit: () => allow })
    const deniedFetch = await app(new Request("http://127.0.0.1/v1/workspace/git/fetch", { method: "POST", headers }))
    expect(deniedFetch.status).toBe(403)
    expect(await deniedFetch.json()).toMatchObject({ error: { code: "GIT_APPROVAL_REQUIRED" } })
    const deniedStash = await app(new Request("http://127.0.0.1/v1/workspace/git/stash", {
      method: "POST", headers, body: JSON.stringify({ message: "blocked" }),
    }))
    expect(deniedStash.status).toBe(403)

    allow = true
    const fetched = await app(new Request("http://127.0.0.1/v1/workspace/git/fetch", { method: "POST", headers }))
    expect(fetched.status).toBe(200)
    const pulled = await app(new Request("http://127.0.0.1/v1/workspace/git/pull", { method: "POST", headers }))
    expect(pulled.status).toBe(200)
    const pushed = await app(new Request("http://127.0.0.1/v1/workspace/git/stash", {
      method: "POST", headers, body: JSON.stringify({ message: "route stash" }),
    }))
    expect(pushed.status).toBe(200)
    const listed = await app(new Request("http://127.0.0.1/v1/workspace/git/stash", { headers }))
    const listedJson = await listed.json() as { stashes: Array<{ index: number }> }
    expect(listedJson.stashes).toHaveLength(1)
    const applied = await app(new Request("http://127.0.0.1/v1/workspace/git/stash/apply", {
      method: "POST", headers, body: JSON.stringify({ index: 0 }),
    }))
    expect(applied.status).toBe(200)
    const dropped = await app(new Request("http://127.0.0.1/v1/workspace/git/stash/drop", {
      method: "POST", headers, body: JSON.stringify({ index: 0 }),
    }))
    expect(dropped.status).toBe(200)
    const badIndex = await app(new Request("http://127.0.0.1/v1/workspace/git/stash/apply", {
      method: "POST", headers, body: JSON.stringify({ index: "zero" }),
    }))
    expect(badIndex.status).toBe(400)
  })
})

describe("6.4 git managed worktrees", () => {
  test("adds, lists and removes managed worktrees behind approval", async () => {
    const { repo } = gitFixture()
    git(repo, ["add", "README.md"])
    git(repo, ["commit", "-m", "base"])
    const worktreesRoot = tempDir("openagent-worktrees-")
    const service = createWorkspaceGit({ repoPath: repo, worktreesRoot })
    let allow = false
    const app = createSidecarApp({ token, workspaceGit: service, authorizeGit: () => allow })

    const initial = await app(new Request("http://127.0.0.1/v1/workspace/git/worktrees", { headers }))
    expect(initial.status).toBe(200)
    expect(await initial.json()).toEqual({ worktrees: [{ branch: expect.any(String), current: true, detached: false, prunable: false }] })

    const denied = await app(new Request("http://127.0.0.1/v1/workspace/git/worktrees", {
      method: "POST", headers, body: JSON.stringify({ branch: "feature/worktree" }),
    }))
    expect(denied.status).toBe(403)
    allow = true
    const added = await app(new Request("http://127.0.0.1/v1/workspace/git/worktrees", {
      method: "POST", headers, body: JSON.stringify({ branch: "feature/worktree" }),
    }))
    expect(added.status).toBe(201)
    const addedJson = await added.json() as { worktree: { branch: string; current: boolean; detached: boolean; prunable: boolean } }
    expect(addedJson.worktree).toEqual({ branch: "feature/worktree", current: false, detached: false, prunable: false })
    const listed = await app(new Request("http://127.0.0.1/v1/workspace/git/worktrees", { headers }))
    const listedJson = await listed.json() as { worktrees: Array<{ branch: string | null; current: boolean; detached: boolean; prunable: boolean }> }
    expect(listedJson.worktrees).toHaveLength(2)
    expect(listedJson.worktrees.some((entry) => entry.branch === "feature/worktree" && !entry.current)).toBe(true)
    expect(JSON.stringify(listedJson)).not.toContain(repo.replaceAll("\\", "\\\\"))

    const duplicate = await app(new Request("http://127.0.0.1/v1/workspace/git/worktrees", {
      method: "POST", headers, body: JSON.stringify({ branch: "feature/worktree" }),
    }))
    expect(duplicate.status).toBe(409)
    const current = await app(new Request("http://127.0.0.1/v1/workspace/git/worktrees/remove", {
      method: "POST", headers, body: JSON.stringify({ branch: (await service.status()).branch }),
    }))
    expect(current.status).toBe(409)
    const removed = await app(new Request("http://127.0.0.1/v1/workspace/git/worktrees/remove", {
      method: "POST", headers, body: JSON.stringify({ branch: "feature/worktree" }),
    }))
    expect(removed.status).toBe(200)
    expect(await removed.json()).toEqual({ removed: "feature/worktree" })
    const missing = await app(new Request("http://127.0.0.1/v1/workspace/git/worktrees/remove", {
      method: "POST", headers, body: JSON.stringify({ branch: "feature/worktree" }),
    }))
    expect(missing.status).toBe(404)
    const unavailable = createWorkspaceGit({ repoPath: repo })
    await expect(unavailable.addWorktree("other")).rejects.toMatchObject({ code: "GIT_WORKTREE_UNAVAILABLE" })
    await expect(unavailable.worktrees()).resolves.toHaveLength(1)
  })
})
