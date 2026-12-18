import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, mkdirSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { createWorkspacePr, PrError, type GhRunner } from "../../src/workspace/pr.ts"

const cleanup: Array<() => void> = []
afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const repoDir = (): string => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-pr-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

const summaryJson = {
  number: 12,
  title: "Add PR workflow",
  state: "OPEN",
  url: "https://github.com/example/repo/pull/12",
  headRefName: "feature/pr",
  baseRefName: "main",
  isDraft: false,
  mergeable: "MERGEABLE",
}

const token = "3".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }

describe("6.4 PR workflow", () => {
  test("uses fixed gh argv, validates inputs and parses summaries", async () => {
    const repo = repoDir()
    const calls: Array<{ readonly cwd: string; readonly args: ReadonlyArray<string> }> = []
    let mode: "list" | "current" | "missing" | "create" | "bad-url" = "list"
    const runGh: GhRunner = async (cwd, args) => {
      calls.push({ cwd, args })
      if (mode === "list") return { stdout: JSON.stringify([summaryJson]), stderr: "" }
      if (mode === "current") return { stdout: JSON.stringify(summaryJson), stderr: "" }
      if (mode === "missing") throw new PrError(409, "PR_COMMAND_FAILED", "no pull requests found for branch")
      if (mode === "create") return { stdout: "https://github.com/example/repo/pull/12\n", stderr: "" }
      return { stdout: "created pull request\n", stderr: "" }
    }
    const pr = createWorkspacePr({ repoPath: repo, runGh })

    const listed = await pr.list(7)
    expect(listed).toEqual([summaryJson])
    expect(calls[0]?.args).toEqual([
      "pr", "list", "--json", "number,title,state,url,headRefName,baseRefName,isDraft,mergeable", "--limit", "7",
    ])

    mode = "current"
    expect(await pr.current()).toEqual(summaryJson)
    expect(calls[1]?.args).toEqual([
      "pr", "view", "--json", "number,title,state,url,headRefName,baseRefName,isDraft,mergeable",
    ])
    mode = "missing"
    expect(await pr.current()).toBeNull()

    mode = "create"
    const created = await pr.create({ title: " Add PR workflow ", body: "Details", base: "main", head: "feature/pr", draft: true })
    expect(created).toEqual({ url: "https://github.com/example/repo/pull/12", title: "Add PR workflow" })
    expect(calls.at(-1)?.args).toEqual([
      "pr", "create", "--title", "Add PR workflow", "--body", "Details",
      "--base", "main", "--head", "feature/pr", "--draft",
    ])

    await expect(pr.list(0)).rejects.toMatchObject({ status: 400, code: "PR_INVALID_REQUEST" })
    await expect(pr.create({ title: "   " })).rejects.toMatchObject({ status: 400, code: "PR_INVALID_REQUEST" })
    await expect(pr.create({ title: `bad${String.fromCharCode(7)}title` })).rejects.toMatchObject({ status: 400 })
    await expect(pr.create({ title: "title", head: "--upload-pack=evil" })).rejects.toMatchObject({
      status: 400, code: "PR_INVALID_BRANCH",
    })
    await expect(pr.create({ title: "title", body: "x".repeat(20_001) })).rejects.toMatchObject({ status: 400 })
    mode = "bad-url"
    await expect(pr.create({ title: "title" })).rejects.toMatchObject({ status: 502, code: "PR_RESPONSE_INVALID" })
  })

  test("fails closed on malformed gh output", async () => {
    const repo = repoDir()
    const pr = createWorkspacePr({
      repoPath: repo,
      runGh: async () => ({ stdout: "not json", stderr: "" }),
    })
    await expect(pr.list()).rejects.toMatchObject({ status: 502, code: "PR_RESPONSE_INVALID" })
  })

  test("routes require approval for create and reject invalid limits and fields", async () => {
    const repo = repoDir()
    mkdirSync(join(repo, "nested"), { recursive: true })
    const calls: Array<ReadonlyArray<string>> = []
    const operation = { value: "" }
    const pr = createWorkspacePr({
      repoPath: repo,
      runGh: async (_cwd, args) => {
        calls.push(args)
        if (args[1] === "list") return { stdout: JSON.stringify([summaryJson]), stderr: "" }
        if (args[1] === "view") throw new PrError(409, "PR_COMMAND_FAILED", "no pull requests found")
        return { stdout: "https://github.com/example/repo/pull/12\n", stderr: "" }
      },
    })
    const app = createSidecarApp({
      token,
      workspacePr: pr,
      authorizeGit: (request) => {
        operation.value = request.operation
        return true
      },
    })

    const list = await app(new Request("http://127.0.0.1/v1/workspace/pr?limit=5", { headers }))
    expect(list.status).toBe(200)
    expect(await list.json()).toMatchObject({ pullRequests: [{ number: 12, title: "Add PR workflow" }] })
    expect(calls.at(-1)).toEqual([
      "pr", "list", "--json", "number,title,state,url,headRefName,baseRefName,isDraft,mergeable", "--limit", "5",
    ])

    const current = await app(new Request("http://127.0.0.1/v1/workspace/pr/current", { headers }))
    expect(current.status).toBe(200)
    expect(await current.json()).toEqual({ pullRequest: null })

    const badLimit = await app(new Request("http://127.0.0.1/v1/workspace/pr?limit=zero", { headers }))
    expect(badLimit.status).toBe(400)

    const created = await app(new Request("http://127.0.0.1/v1/workspace/pr", {
      method: "POST",
      headers,
      body: JSON.stringify({ title: "Add PR workflow", head: "feature/pr" }),
    }))
    expect(created.status).toBe(201)
    expect(operation.value).toBe("pr-create")
    expect(await created.json()).toMatchObject({ url: "https://github.com/example/repo/pull/12" })

    const unknown = await app(new Request("http://127.0.0.1/v1/workspace/pr", {
      method: "POST",
      headers,
      body: JSON.stringify({ title: "x", extra: true }),
    }))
    expect(unknown.status).toBe(400)

    const deniedApp = createSidecarApp({ token, workspacePr: pr })
    const denied = await deniedApp(new Request("http://127.0.0.1/v1/workspace/pr", {
      method: "POST",
      headers,
      body: JSON.stringify({ title: "x" }),
    }))
    expect(denied.status).toBe(403)
    expect(await denied.json()).toMatchObject({ error: { code: "GIT_APPROVAL_REQUIRED" } })
  })
})
