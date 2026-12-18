import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createTerminalManager } from "../../src/terminal/index.ts"
import { buildTerminalEnvironment, createNativeTerminalBackend, resolveShellCommand } from "../../src/terminal/native.ts"

const cleanup: Array<() => Promise<void> | void> = []
afterEach(async () => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) await fn()
  }
})

const waitFor = async (condition: () => boolean, timeoutMs: number): Promise<void> => {
  const deadline = Date.now() + timeoutMs
  while (!condition()) {
    if (Date.now() > deadline) throw new Error("Timed out waiting for terminal output")
    await new Promise<void>((resolveWait) => setTimeout(resolveWait, 25))
  }
}

describe("6.5 native PTY backend", () => {
  test("builds a minimal environment without sidecar or provider secrets", () => {
    const env = buildTerminalEnvironment({
      PATH: "/usr/bin",
      HOME: "/home/user",
      SystemRoot: "C:/Windows",
      BIFROST_VIRTUAL_KEY: "bf-secret",
      OPENAGENT_TOKEN: "sidecar-secret",
      OPENAI_API_KEY: "provider-secret",
      GH_TOKEN: "gh-secret",
    }, "linux")
    expect(env.PATH).toBe("/usr/bin")
    expect(env.HOME).toBe("/home/user")
    expect(env.TERM).toBe("xterm-256color")
    expect(env.BIFROST_VIRTUAL_KEY).toBeUndefined()
    expect(env.OPENAGENT_TOKEN).toBeUndefined()
    expect(env.OPENAI_API_KEY).toBeUndefined()
    expect(env.GH_TOKEN).toBeUndefined()
  })

  test("resolves only allowlisted shells for the current platform", () => {
    const winWhich = (executable: string): string | null =>
      executable === "cmd.exe" || executable === "powershell.exe" ? `C:/Windows/${executable}` : null
    expect(resolveShellCommand("cmd", "win32", winWhich)).toEqual({
      executable: "C:/Windows/cmd.exe", args: [],
    })
    expect(resolveShellCommand("powershell", "win32", winWhich)).toEqual({
      executable: "C:/Windows/powershell.exe", args: ["-NoLogo", "-NoProfile"],
    })
    expect(() => resolveShellCommand("cmd", "linux", winWhich)).toThrow()
    expect(() => resolveShellCommand("pwsh", "win32", winWhich)).toThrow()
    expect(() => resolveShellCommand("sh", "linux", () => "/bin/sh")).not.toThrow()
  })

  test("spawns a real shell, streams output, resizes and reports exit", async () => {
    const root = mkdtempSync(join(tmpdir(), "openagent-native-pty-"))
    cleanup.push(() => rmSync(root, { recursive: true, force: true }))
    const manager = createTerminalManager({
      backend: createNativeTerminalBackend(),
      workspaceRoot: root,
    })
    cleanup.push(() => manager.close())
    const shell = process.platform === "win32" ? "cmd" : "sh"
    const created = manager.create({ cwd: ".", shell, cols: 80, rows: 24, title: "Native" })
    expect(created.backend).toBe(process.platform === "win32" ? "conpty" : "pty")
    manager.resize(created.id, 100, 30)
    manager.write(created.id, shell === "cmd" ? "set /a 6*7\r\n" : "echo $((6*7))\n")
    await waitFor(() => /42/.test(manager.output(created.id)?.output ?? ""), 8_000)
    manager.write(created.id, shell === "cmd" ? "exit\r\n" : "exit\n")
    await waitFor(() => manager.get(created.id)?.status === "exited", 8_000)
    expect(manager.get(created.id)?.exitCode).toBe(0)
    await manager.remove(created.id)
    expect(manager.get(created.id)).toBeNull()
  })
})
