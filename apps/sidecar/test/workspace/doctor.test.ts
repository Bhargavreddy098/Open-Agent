import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { createDoctorService, type DoctorCommandProbe } from "../../src/workspace/doctor.ts"

const cleanup: Array<() => void> = []
afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const token = "1".repeat(64)
const headers = { Authorization: `Bearer ${token}` }

const fixture = () => {
  const dataDir = mkdtempSync(join(tmpdir(), "openagent-doctor-"))
  cleanup.push(() => rmSync(dataDir, { recursive: true, force: true }))
  const store = new LifecycleStore(join(dataDir, "lifecycle.sqlite"))
  cleanup.push(() => store.close())
  return { dataDir, store }
}

describe("6.7 service doctor prerequisites", () => {
  test("reports ok with fixed-argv probe versions and no path leakage", async () => {
    const { dataDir, store } = fixture()
    const seen: string[] = []
    const probe: DoctorCommandProbe = async (command, args) => {
      seen.push(`${command} ${args.join(" ")}`)
      if (command === "git") return { ok: true, output: "git version 2.45.1\n" }
      return { ok: true, output: "27.1.0\n" }
    }
    const doctor = createDoctorService({ store, dataDir, sandboxConfigured: true, probeCommand: probe })
    const report = await doctor.report()
    expect(report.status).toBe("ok")
    expect(report.summary).toEqual({ ok: 6, warn: 0, fail: 0 })
    expect(report.checks.map((check) => check.id)).toEqual(["runtime", "database", "dataDir", "git", "docker", "sandbox"])
    expect(report.checks.find((check) => check.id === "database")?.detail).toContain(`v${store.schemaVersion()}`)
    expect(report.checks.find((check) => check.id === "git")?.detail).toBe("git 2.45.1")
    expect(report.checks.find((check) => check.id === "docker")?.detail).toBe("docker 27.1.0")
    expect(seen).toEqual(["git --version", "docker version --format {{.Server.Version}}"])
    expect(JSON.stringify(report)).not.toContain(dataDir)
  })

  test("degrades on unwritable data dir and hides raw probe errors", async () => {
    const { dataDir, store } = fixture()
    const secretPath = dataDir + "/host-secret-path"
    const probe: DoctorCommandProbe = async (command) => {
      if (command === "git") return { ok: false, output: `fatal: ${secretPath} token=secret-value` }
      throw new Error(`docker exploded at ${secretPath}`)
    }
    const missingDir = join(dataDir, "missing")
    const doctor = createDoctorService({ store, dataDir: missingDir, sandboxConfigured: false, probeCommand: probe })
    const report = await doctor.report()
    expect(report.status).toBe("degraded")
    expect(report.summary).toEqual({ ok: 2, warn: 3, fail: 1 })
    expect(report.checks.find((check) => check.id === "dataDir")).toEqual({
      id: "dataDir", status: "fail", detail: "data directory not writable",
    })
    expect(report.checks.find((check) => check.id === "git")?.detail).toBe("git unavailable")
    expect(report.checks.find((check) => check.id === "docker")?.status).toBe("warn")
    expect(report.checks.find((check) => check.id === "sandbox")?.status).toBe("warn")
    const serialized = JSON.stringify(report)
    expect(serialized).not.toContain("host-secret-path")
    expect(serialized).not.toContain("secret-value")
    expect(serialized).not.toContain(missingDir)
  })

  test("serves GET /v1/doctor and rejects other methods", async () => {
    const { dataDir, store } = fixture()
    const doctor = createDoctorService({
      store,
      dataDir,
      sandboxConfigured: false,
      probeCommand: async (command) => command === "git"
        ? { ok: true, output: "git version 2.45.1" }
        : { ok: true, output: "27.1.0" },
    })
    const app = createSidecarApp({ token, lifecycle: store, dataDir })
    const defaultReport = await app(new Request("http://127.0.0.1/v1/doctor", { headers }))
    expect(defaultReport.status).toBe(200)
    expect(await defaultReport.json()).toMatchObject({ status: expect.any(String), checks: expect.any(Array) })

    const injected = createSidecarApp({ token, lifecycle: store, dataDir, doctor })
    const response = await injected(new Request("http://127.0.0.1/v1/doctor", { headers }))
    expect(response.status).toBe(200)
    expect(await response.json()).toEqual(await doctor.report())
    const rejected = await injected(new Request("http://127.0.0.1/v1/doctor", { method: "POST", headers }))
    expect(rejected.status).toBe(405)
  })
})
