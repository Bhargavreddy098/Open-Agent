//! Native PTY backend built on Bun.Terminal (ConPTY on Windows, POSIX PTY elsewhere).
//!
//! Shells are resolved from an explicit allowlist and spawned without a shell
//! wrapper. The child receives a minimal environment with no sidecar tokens,
//! provider keys or OpenAgent integration variables.

import type {
  TerminalBackend,
  TerminalExit,
  TerminalProcessHandle,
  TerminalSpawnRequest,
} from "./index.ts"

const SHELL_TABLE: Readonly<Record<string, { readonly name: string; readonly args: ReadonlyArray<string> }>> = {
  powershell: { name: "powershell", args: ["-NoLogo", "-NoProfile"] },
  pwsh: { name: "pwsh", args: ["-NoLogo", "-NoProfile"] },
  cmd: { name: "cmd", args: [] },
  bash: { name: "bash", args: [] },
  sh: { name: "sh", args: [] },
  zsh: { name: "zsh", args: [] },
  fish: { name: "fish", args: [] },
}

const ENV_KEYS = [
  "PATH", "Path", "PATHEXT", "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "TMPDIR",
  "SystemRoot", "SYSTEMROOT", "SystemDrive", "ComSpec", "windir", "ProgramFiles", "ProgramFiles(x86)",
  "ProgramData", "USERNAME", "USER", "LOGNAME", "LANG", "LC_ALL", "TERM", "COLORTERM",
]

export const buildTerminalEnvironment = (
  source: Readonly<Record<string, string | undefined>> = process.env,
  platform: NodeJS.Platform = process.platform,
): Record<string, string> => {
  const env: Record<string, string> = {
    TERM: "xterm-256color",
    COLORTERM: "truecolor",
  }
  for (const key of ENV_KEYS) {
    const value = source[key]
    if (value !== undefined && value.length > 0) env[key] = value
  }
  if (env.LANG === undefined) env.LANG = platform === "win32" ? "C" : "C.UTF-8"
  return env
}

export const resolveShellCommand = (
  shell: string,
  platform: NodeJS.Platform,
  which: (executable: string) => string | null,
): { readonly executable: string; readonly args: ReadonlyArray<string> } => {
  const entry = SHELL_TABLE[shell]
  if (entry === undefined) {
    throw new Error("Unsupported terminal shell")
  }
  if ((shell === "cmd" || shell === "powershell") && platform !== "win32") {
    throw new Error(`Shell ${shell} is only available on Windows`)
  }
  let candidates: Array<string>
  if (platform === "win32") {
    const executable = entry.name.endsWith(".exe") ? entry.name : `${entry.name}.exe`
    candidates = [executable, entry.name]
  } else if (shell === "powershell") {
    candidates = ["pwsh"]
  } else {
    candidates = [entry.name]
  }
  for (const candidate of candidates) {
    const resolved = which(candidate)
    if (resolved !== null) return { executable: resolved, args: entry.args }
  }
  throw new Error(`Shell ${shell} is not installed or not on PATH`)
}

const waitSettled = async (promise: Promise<unknown>): Promise<void> => {
  try {
    await promise
  } catch (error: unknown) {
    void error
  }
}

const waitBounded = async (promise: Promise<unknown>, timeoutMs: number): Promise<void> => {
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    await Promise.race([
      waitSettled(promise),
      new Promise<void>((resolveWait) => {
        timer = setTimeout(resolveWait, timeoutMs)
      }),
    ])
  } finally {
    if (timer !== undefined) clearTimeout(timer)
  }
}

const createNativeProcess = (request: TerminalSpawnRequest): TerminalProcessHandle => {
  const command = resolveShellCommand(request.shell, process.platform, (executable) => Bun.which(executable))
  const dataListeners = new Set<(chunk: Uint8Array) => void>()
  const exitListeners = new Set<(exit: TerminalExit) => void>()
  const earlyChunks: Array<Uint8Array> = []
  let terminal: Bun.Terminal | undefined
  let exitInfo: TerminalExit | null = null
  let closed = false

  const emitData = (chunk: Uint8Array): void => {
    if (chunk.byteLength === 0) return
    const copy = new Uint8Array(chunk)
    if (dataListeners.size === 0) {
      earlyChunks.push(copy)
      if (earlyChunks.length > 64) earlyChunks.shift()
      return
    }
    for (const listener of dataListeners) listener(copy)
  }

  const finish = (exit: TerminalExit): void => {
    if (exitInfo !== null) return
    exitInfo = exit
    closed = true
    try {
      terminal?.close()
    } catch (error: unknown) {
      void error
    }
    for (const listener of exitListeners) listener(exit)
  }

  const pty = new Bun.Terminal({
    cols: request.cols,
    rows: request.rows,
    name: "xterm-256color",
    data: (_terminal, chunk) => emitData(chunk),
    exit: () => undefined,
  })
  terminal = pty

  let proc: Bun.Subprocess
  try {
    proc = Bun.spawn([command.executable, ...command.args], {
      cwd: request.cwd,
      env: buildTerminalEnvironment(),
      terminal: pty,
      stdout: "ignore",
      stderr: "ignore",
    })
  } catch (error: unknown) {
    closed = true
    try {
      pty.close()
    } catch (closeError: unknown) {
      void closeError
    }
    throw error instanceof Error ? error : new Error("Unable to start terminal shell")
  }

  const signalName = (): string | null => {
    const signal = proc.signalCode
    if (signal === null || signal === undefined) return null
    return typeof signal === "string" ? signal : String(signal)
  }

  void (async () => {
    try {
      const exitCode = await proc.exited
      finish({ exitCode: typeof exitCode === "number" ? exitCode : null, signal: signalName() })
    } catch (error: unknown) {
      void error
      finish({ exitCode: null, signal: signalName() })
    }
  })()

  const requireOpen = (): void => {
    if (closed || exitInfo !== null || terminal === undefined) {
      throw new Error("Terminal process is not running")
    }
  }

  return {
    write: (data) => {
      requireOpen()
      terminal.write(data)
    },
    resize: (cols, rows) => {
      requireOpen()
      terminal.resize(cols, rows)
    },
    interrupt: () => {
      requireOpen()
      terminal.write("\u0003")
    },
    kill: async () => {
      if (exitInfo === null) {
        try {
          proc.kill()
        } catch (error: unknown) {
          void error
        }
        try {
          if (terminal !== undefined && !terminal.closed) terminal.close()
        } catch (error: unknown) {
          void error
        }
        await waitBounded(proc.exited, 500)
      }
      if (exitInfo === null) {
        const finalExit: TerminalExit = { exitCode: null, signal: signalName() }
        exitInfo = finalExit
        for (const listener of exitListeners) listener(finalExit)
      }
      closed = true
    },
    onData: (listener) => {
      dataListeners.add(listener)
      if (earlyChunks.length > 0) {
        const queued = earlyChunks.splice(0, earlyChunks.length)
        for (const chunk of queued) listener(chunk)
      }
      return () => {
        dataListeners.delete(listener)
      }
    },
    onExit: (listener) => {
      exitListeners.add(listener)
      if (exitInfo !== null) {
        const current = exitInfo
        queueMicrotask(() => listener(current))
      }
      return () => {
        exitListeners.delete(listener)
      }
    },
  }
}

export const createNativeTerminalBackend = (): TerminalBackend => {
  return {
    kind: process.platform === "win32" ? "conpty" : "pty",
    spawn: (request) => createNativeProcess(request),
  }
}
