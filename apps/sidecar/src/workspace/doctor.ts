//! Service doctor: deterministic prerequisite checks with fixed-argv probes
//! and redacted detail output (no paths, raw errors or environment dumps).

import { execFile } from "node:child_process"
import { accessSync, constants, statSync } from "node:fs"
import type { LifecycleStore } from "../sessions/store.ts"

export type DoctorCheckStatus = "ok" | "warn" | "fail"

export interface DoctorCheck {
  readonly id: string
  readonly status: DoctorCheckStatus
  readonly detail: string
}

export interface DoctorReport {
  readonly status: "ok" | "degraded"
  readonly checks: ReadonlyArray<DoctorCheck>
  readonly summary: { readonly ok: number; readonly warn: number; readonly fail: number }
}

export interface DoctorCommandResult {
  readonly ok: boolean
  readonly output: string
}

export type DoctorCommandProbe = (command: string, args: ReadonlyArray<string>) => Promise<DoctorCommandResult>

export interface DoctorServiceOptions {
  readonly store: LifecycleStore
  readonly dataDir?: string
  readonly sandboxConfigured?: boolean
  readonly probeCommand?: DoctorCommandProbe
}

export interface DoctorService {
  report(): Promise<DoctorReport>
}

const defaultProbe: DoctorCommandProbe = (command, args) => new Promise((resolvePromise) => {
  execFile(command, [...args], { timeout: 4000, windowsHide: true, maxBuffer: 64 * 1024 }, (error, stdout) => {
    if (error !== null) {
      resolvePromise({ ok: false, output: "" })
      return
    }
    resolvePromise({ ok: true, output: stdout.slice(0, 500) })
  })
})

const bounded = (value: string): string => value.replace(/[\u0000-\u001f\u007f]/g, " ").trim().slice(0, 120)

export const createDoctorService = (options: DoctorServiceOptions): DoctorService => {
  const probe = options.probeCommand ?? defaultProbe
  const safeProbe = async (command: string, args: ReadonlyArray<string>): Promise<DoctorCommandResult> => {
    try {
      return await probe(command, args)
    } catch {
      return { ok: false, output: "" }
    }
  }

  return {
    report: async () => {
      const checks: Array<DoctorCheck> = []

      const runtimeVersion = process.versions.bun
      checks.push({
        id: "runtime",
        status: "ok",
        detail: runtimeVersion !== undefined
          ? `bun ${bounded(runtimeVersion)} on ${bounded(process.platform)} ${bounded(process.arch)}`
          : `${bounded(process.platform)} ${bounded(process.arch)}`,
      })

      let schema = 0
      try {
        schema = options.store.schemaVersion()
      } catch {
        schema = 0
      }
      checks.push({
        id: "database",
        status: schema > 0 ? "ok" : "fail",
        detail: schema > 0 ? `sqlite schema v${schema}` : "sqlite schema unavailable",
      })

      const dataDir = options.dataDir
      if (dataDir === undefined) {
        checks.push({ id: "dataDir", status: "warn", detail: "data directory not configured" })
      } else {
        let writable = false
        try {
          accessSync(dataDir, constants.R_OK | constants.W_OK)
          writable = statSync(dataDir).isDirectory()
        } catch {
          writable = false
        }
        checks.push({
          id: "dataDir",
          status: writable ? "ok" : "fail",
          detail: writable ? "data directory writable" : "data directory not writable",
        })
      }

      const gitProbe = await safeProbe("git", ["--version"])
      const gitVersion = /^git version\s+([0-9A-Za-z._-]+)/.exec(gitProbe.output.trim())
      if (gitProbe.ok && gitVersion !== null) {
        checks.push({ id: "git", status: "ok", detail: `git ${bounded(gitVersion[1] ?? "unknown")}` })
      } else {
        checks.push({ id: "git", status: "warn", detail: "git unavailable" })
      }

      const dockerProbe = await safeProbe("docker", ["version", "--format", "{{.Server.Version}}"])
      const dockerVersion = dockerProbe.output.trim()
      if (dockerProbe.ok && /^[0-9A-Za-z._-]{1,40}$/.test(dockerVersion)) {
        checks.push({ id: "docker", status: "ok", detail: `docker ${bounded(dockerVersion)}` })
      } else {
        checks.push({ id: "docker", status: "warn", detail: "docker unavailable" })
      }

      checks.push({
        id: "sandbox",
        status: options.sandboxConfigured === true ? "ok" : "warn",
        detail: options.sandboxConfigured === true ? "sandbox configured" : "sandbox not configured",
      })

      const summary = {
        ok: checks.filter((check) => check.status === "ok").length,
        warn: checks.filter((check) => check.status === "warn").length,
        fail: checks.filter((check) => check.status === "fail").length,
      }
      return {
        status: summary.fail > 0 ? "degraded" : "ok",
        checks,
        summary,
      }
    },
  }
}
