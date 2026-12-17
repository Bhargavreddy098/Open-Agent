import { createHash } from "node:crypto"
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs"
import { homedir } from "node:os"
import { delimiter, join, resolve } from "node:path"

/**
 * Provisions the pinned, isolated Hound MCP runtime from the repo's hash-locked
 * requirements. The desktop host resolves this manifest and launches Hound
 * from its own directory; nothing is installed from PATH at runtime.
 */

const HOUND_PACKAGE = "hound-mcp"
const HOUND_VERSION = "12.4.1"
const HOUND_MCP_VERSION = "1.30.0"
const HOUND_WHEEL_SHA256 =
  "d3991ef05187671183aed1e8c5092a92258c42d0616b19d6652752b78f062f36"
const HOUND_SOURCE_REPOSITORY = "https://github.com/dondai1234/master-fetch"
const HOUND_SOURCE_TAG = "v12.4.1"
const HOUND_SOURCE_COMMIT = "1dab81b7fc03721688cfb7775fc1222c7f9805ba"
const MIN_PYTHON_MINOR = 11

/**
 * OpenAgent source patch for Hound 12.4.1. Hound's auto-managed stealthy
 * session (used by mcp_screenshot and the startup prewarm) calls open_session
 * without a proxy, so it would connect directly around OpenAgent's egress
 * guard. The patch passes the first configured proxy from Hound's own
 * search_proxies.json, which the sidecar points at the guard before Hound
 * registers. Applied idempotently and verified by marker.
 */
const HOUND_PROXY_PATCH_NAME = "proxy-auto-session-v3"
const HOUND_PROXY_PATCH_MARKER = "OPENAGENT_PROXY_PATCH_V3"
const HOUND_PROXY_PATCH_TARGET =
  "            sid = await self.open_session(session_type=session_type, headless=True)"
const HOUND_PREWARM_TARGET = '            await self._ensure_auto_session("stealthy")'
const HOUND_PROXY_PATCH_INSTALLED_V1 = `            # OPENAGENT_PROXY_PATCH_V1: the auto stealthy session (screenshot,
            # prewarm) must use OpenAgent's configured egress proxy. The sidecar
            # writes that proxy into ~/.hound/search_proxies.json before
            # registering Hound, and the guard fails closed when it is down.
            _oa_proxy = None
            try:
                from master_fetch.search_proxy import load_proxies as _oa_load_proxies
                _oa_entries = _oa_load_proxies()
                if _oa_entries:
                    _oa_proxy = _oa_entries[0]
            except Exception:
                _oa_proxy = None
            sid = await self.open_session(session_type=session_type, headless=True, proxy=_oa_proxy)`
const HOUND_PROXY_PATCH_INSTALLED_V2 = `            # OPENAGENT_PROXY_PATCH_V2: the auto stealthy session (screenshot,
            # prewarm) must use OpenAgent's configured egress proxy and must
            # never fall back to a direct connection. The sidecar writes that
            # proxy into ~/.hound/search_proxies.json before registering Hound;
            # a startup prewarm that runs earlier simply fails closed.
            _oa_proxy = None
            try:
                from master_fetch.search_proxy import load_proxies as _oa_load_proxies
                _oa_entries = _oa_load_proxies()
                if _oa_entries:
                    _oa_proxy = _oa_entries[0]
            except Exception:
                _oa_proxy = None
            if not _oa_proxy:
                raise RuntimeError(
                    "OpenAgent egress proxy is not configured; refusing a direct browser session"
                )
            sid = await self.open_session(session_type=session_type, headless=True, proxy=_oa_proxy)`
const HOUND_PROXY_PATCH_REPLACEMENT = `            # OPENAGENT_PROXY_PATCH_V3: the auto stealthy session (screenshot)
            # must use OpenAgent's configured egress proxy and must never fall
            # back to a direct connection. The sidecar writes that proxy into
            # ~/.hound/search_proxies.json before any tool can run.
            _oa_proxy = None
            try:
                from master_fetch.search_proxy import load_proxies as _oa_load_proxies
                _oa_entries = _oa_load_proxies()
                if _oa_entries:
                    _oa_proxy = _oa_entries[0]
            except Exception:
                _oa_proxy = None
            if not _oa_proxy:
                raise RuntimeError(
                    "OpenAgent egress proxy is not configured; refusing a direct browser session"
                )
            sid = await self.open_session(session_type=session_type, headless=True, proxy=_oa_proxy)`
const HOUND_PREWARM_REPLACEMENT = `            # OPENAGENT_PROXY_PATCH_V3: no startup prewarm. The browser stays
            # cold until the sidecar has written a fresh egress-proxy config,
            # so a stale config from a previous run cannot strand a launch.
            return`

interface ProvisionOptions {
  readonly force: boolean
  readonly python: string | undefined
  readonly home: string | undefined
  readonly profiles: ReadonlyArray<HoundProfile>
}

type HoundProfile = "core" | "browser" | "documents"

interface ProfileDefinition {
  readonly lockfile: string
  readonly modules: ReadonlyArray<string>
}

interface HoundManifest {
  readonly schemaVersion: 1
  readonly package: string
  readonly version: string
  readonly wheelSha256: string
  readonly profiles: ReadonlyArray<HoundProfile>
  readonly sourceRepository: string
  readonly sourceTag: string
  readonly sourceCommit: string
  readonly lockfileSha256: string
  readonly pythonVersion: string
  readonly pythonExecutable: string
  readonly executable: string
  readonly mcpVersion: string
  /** Source patches applied to the installed package after pip install. */
  readonly patches: ReadonlyArray<string>
  readonly installedAt: string
}

const ROOT = resolve(import.meta.dir, "..")
const HOUND_ROOT = join(ROOT, "integrations", "hound")
const LOCKFILE_PATH = join(HOUND_ROOT, "requirements.lock.txt")
const PROFILE_DEFINITIONS: Readonly<Record<HoundProfile, ProfileDefinition>> = {
  core: { lockfile: LOCKFILE_PATH, modules: [] },
  documents: {
    lockfile: join(HOUND_ROOT, "requirements.documents.lock.txt"),
    modules: ["pdfplumber", "pypdfium2", "rapidocr", "onnxruntime"],
  },
  browser: {
    lockfile: join(HOUND_ROOT, "requirements.browser.lock.txt"),
    modules: ["patchright", "playwright", "browserforge"],
  },
}
const PROFILE_NAMES: ReadonlyArray<HoundProfile> = ["core", "documents", "browser"]

const parseProfile = (raw: string): HoundProfile => {
  const candidate = raw.trim().toLowerCase()
  if ((PROFILE_NAMES as ReadonlyArray<string>).includes(candidate)) {
    return candidate as HoundProfile
  }
  throw new Error(`Unknown profile: ${raw} (expected one of: ${PROFILE_NAMES.join(", ")})`)
}

const parseArgs = (argv: ReadonlyArray<string>): ProvisionOptions => {
  let force = false
  let python: string | undefined
  let home: string | undefined
  const profiles: Array<HoundProfile> = []
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index]
    if (argument === "--force") {
      force = true
      continue
    }
    if (argument === "--python" || argument === "--home" || argument === "--profile") {
      const value = argv[index + 1]
      if (value === undefined || value.trim().length === 0) {
        throw new Error(`${argument} needs a value`)
      }
      if (argument === "--python") {
        python = resolve(value)
      } else if (argument === "--home") {
        home = resolve(value)
      } else {
        const profile = parseProfile(value)
        if (!profiles.includes(profile)) {
          profiles.push(profile)
        }
      }
      index += 1
      continue
    }
    throw new Error(`Unknown argument: ${argument}`)
  }
  if (!profiles.includes("core")) {
    profiles.unshift("core")
  }
  return { force, python, home, profiles }
}

const resolveDataRoot = (): string => {
  const explicit = process.env.OPENAGENT_DATA_DIR?.trim()
  if (explicit !== undefined && explicit.length > 0) {
    return resolve(explicit)
  }
  const home = process.env.USERPROFILE?.trim() || homedir()
  return join(home, ".openagent", "desktop")
}

const resolveHoundHome = (explicit: string | undefined): string => {
  if (explicit !== undefined) {
    return explicit
  }
  const envHome = process.env.OPENAGENT_HOUND_HOME?.trim()
  if (envHome !== undefined && envHome.length > 0) {
    return resolve(envHome)
  }
  return join(resolveDataRoot(), "tools", "hound", HOUND_VERSION)
}

const minimalProcessEnv = (extra: Readonly<Record<string, string>> = {}): Record<string, string> => {
  const env: Record<string, string> = {}
  const keep = [
    "SYSTEMROOT",
    "SystemRoot",
    "WINDIR",
    "windir",
    "COMSPEC",
    "ComSpec",
    "PATHEXT",
    "TEMP",
    "TMP",
    "TMPDIR",
  ]
  for (const key of keep) {
    const value = process.env[key]
    if (value !== undefined && value.length > 0) {
      env[key] = value
    }
  }
  return { ...env, ...extra }
}

const capture = (
  command: ReadonlyArray<string>,
  env: Record<string, string>,
): { readonly ok: boolean; readonly stdout: string; readonly stderr: string } => {
  const result = Bun.spawnSync([...command], {
    cwd: ROOT,
    env,
    stdout: "pipe",
    stderr: "pipe",
  })
  return {
    ok: result.exitCode === 0,
    stdout: result.stdout.toString().trim(),
    stderr: result.stderr.toString().trim(),
  }
}

const runInherit = (command: ReadonlyArray<string>, env: Record<string, string>): void => {
  const result = Bun.spawnSync([...command], {
    cwd: ROOT,
    env,
    stdout: "inherit",
    stderr: "inherit",
  })
  if (result.exitCode !== 0) {
    throw new Error(`Command failed (${result.exitCode}): ${command.join(" ")}`)
  }
}

const readPythonVersion = (
  python: string,
): { readonly version: string; readonly major: number; readonly minor: number } | null => {
  const result = capture(
    [
      python,
      "-c",
      "import sys; print(f'{sys.version_info[0]}.{sys.version_info[1]}.{sys.version_info[2]}')",
    ],
    minimalProcessEnv(),
  )
  if (!result.ok) {
    return null
  }
  const match = /^(\d+)\.(\d+)\.(\d+)$/.exec(result.stdout)
  if (match === null) {
    return null
  }
  return {
    version: result.stdout,
    major: Number.parseInt(match[1] ?? "", 10),
    minor: Number.parseInt(match[2] ?? "", 10),
  }
}

const resolvePython = (explicit: string | undefined): string => {
  const candidates: string[] = []
  if (explicit !== undefined) {
    candidates.push(explicit)
  }
  const envExplicit = process.env.OPENAGENT_HOUND_PYTHON?.trim()
  if (envExplicit !== undefined && envExplicit.length > 0) {
    candidates.push(resolve(envExplicit))
  }

  if (process.platform === "win32") {
    const roots: string[] = []
    const localAppData = process.env.LOCALAPPDATA?.trim()
    const userProfile = process.env.USERPROFILE?.trim()
    const programFiles = process.env.ProgramFiles?.trim()
    const programFilesX86 = process.env["ProgramFiles(x86)"]?.trim()
    if (localAppData !== undefined) {
      roots.push(join(localAppData, "Programs", "Python"), join(localAppData, "Python"))
    }
    if (userProfile !== undefined) {
      roots.push(join(userProfile, "AppData", "Local", "Python"))
    }
    if (programFiles !== undefined) {
      roots.push(programFiles)
    }
    if (programFilesX86 !== undefined) {
      roots.push(programFilesX86)
    }
    for (const root of roots) {
      if (!existsSync(root)) {
        continue
      }
      let entries: Array<string>
      try {
        entries = readdirSync(root).filter((entry) => entry.toLowerCase().startsWith("python"))
      } catch {
        continue
      }
      for (const entry of entries.sort().reverse()) {
        const candidate = join(root, entry, "python.exe")
        if (existsSync(candidate)) {
          candidates.push(candidate)
        }
      }
    }
  } else {
    candidates.push("/usr/local/bin/python3", "/usr/bin/python3")
  }

  const seen = new Set<string>()
  for (const candidate of candidates) {
    const normalized = resolve(candidate)
    if (seen.has(normalized)) {
      continue
    }
    seen.add(normalized)
    if (!existsSync(normalized) || !statSync(normalized).isFile()) {
      continue
    }
    const version = readPythonVersion(normalized)
    if (version === null) {
      continue
    }
    if (version.major !== 3 || version.minor < MIN_PYTHON_MINOR) {
      continue
    }
    return normalized
  }

  throw new Error(
    `No Python >= 3.${MIN_PYTHON_MINOR} found in trusted locations. Set OPENAGENT_HOUND_PYTHON or pass --python <absolute path>.`,
  )
}

const sha256File = (path: string): string =>
  createHash("sha256").update(readFileSync(path)).digest("hex")

const directorySize = (path: string): number => {
  let total = 0
  const stack = [path]
  while (stack.length > 0) {
    const current = stack.pop()
    if (current === undefined) {
      continue
    }
    let stats
    try {
      stats = statSync(current)
    } catch {
      continue
    }
    if (stats.isDirectory()) {
      for (const entry of readdirSync(current)) {
        stack.push(join(current, entry))
      }
    } else {
      total += stats.size
    }
  }
  return total
}

const manifestIsValid = (home: string, manifest: HoundManifest): boolean => {
  if (
    manifest.schemaVersion !== 1 ||
    manifest.package !== HOUND_PACKAGE ||
    manifest.version !== HOUND_VERSION ||
    manifest.wheelSha256 !== HOUND_WHEEL_SHA256 ||
    manifest.sourceCommit !== HOUND_SOURCE_COMMIT ||
    manifest.mcpVersion !== HOUND_MCP_VERSION ||
    !Array.isArray(manifest.profiles) ||
    manifest.profiles.some((profile) => !PROFILE_NAMES.includes(profile))
  ) {
    return false
  }
  const executable = join(home, ...manifest.executable.split("/"))
  const python = join(home, ...manifest.pythonExecutable.split("/"))
  return existsSync(executable) && existsSync(python)
}

const readManifest = (path: string): HoundManifest | null => {
  if (!existsSync(path)) {
    return null
  }
  try {
    const parsed = JSON.parse(readFileSync(path, "utf8")) as HoundManifest & {
      readonly profiles?: ReadonlyArray<HoundProfile>
      readonly patches?: ReadonlyArray<string>
    }
    // Manifests written before profiles existed describe the core install only.
    return {
      ...parsed,
      profiles: parsed.profiles ?? ["core"],
      patches: Array.isArray(parsed.patches) ? parsed.patches : [],
    }
  } catch {
    return null
  }
}

const venvPaths = (home: string): {
  readonly dir: string
  readonly bin: string
  readonly python: string
  readonly consoleScript: (name: string) => string
} => {
  const dir = join(home, "venv")
  const bin = join(dir, process.platform === "win32" ? "Scripts" : "bin")
  const python = join(bin, process.platform === "win32" ? "python.exe" : "python")
  return {
    dir,
    bin,
    python,
    consoleScript: (name: string) =>
      join(bin, process.platform === "win32" ? `${name}.exe` : name),
  }
}

// Playwright resolves its browser directory from LOCALAPPDATA on Windows and
// from HOME elsewhere. The host launches Hound with both pointing inside the
// managed home, so the managed browser install targets the same directory.
const houndBrowsersPath = (home: string): string =>
  join(home, "runtime-home", "AppData", "Local", "ms-playwright")

const installEnvFor = (home: string, venvBin: string): Record<string, string> => {
  const installEnv = minimalProcessEnv({
    PYTHONNOUSERSITE: "1",
    PIP_DISABLE_PIP_VERSION_CHECK: "1",
    PIP_NO_INPUT: "1",
    PYTHONIOENCODING: "utf-8",
  })
  const pathParts = [venvBin]
  const systemRoot = process.env.SYSTEMROOT ?? process.env.SystemRoot
  if (systemRoot !== undefined) {
    pathParts.push(join(systemRoot, "System32"), systemRoot)
  }
  installEnv.PATH = pathParts.join(delimiter)
  installEnv.PLAYWRIGHT_BROWSERS_PATH = houndBrowsersPath(home)
  return installEnv
}

const verifyProfileModules = (
  home: string,
  profile: HoundProfile,
): { readonly ok: boolean; readonly missing: ReadonlyArray<string> } => {
  const definition = PROFILE_DEFINITIONS[profile]
  if (definition.modules.length === 0) {
    return { ok: true, missing: [] }
  }
  const venv = venvPaths(home)
  const result = capture(
    [
      venv.python,
      "-c",
      "import importlib.util, json, sys; print(json.dumps([m for m in sys.argv[1:] if importlib.util.find_spec(m) is None]))",
      ...definition.modules,
    ],
    installEnvFor(home, venv.bin),
  )
  if (!result.ok) {
    return { ok: false, missing: definition.modules }
  }
  try {
    const missing = JSON.parse(result.stdout) as ReadonlyArray<string>
    return { ok: missing.length === 0, missing }
  } catch {
    return { ok: false, missing: definition.modules }
  }
}

const installProfile = (
  home: string,
  profile: HoundProfile,
  pythonVersion: string,
): void => {
  const definition = PROFILE_DEFINITIONS[profile]
  if (!existsSync(definition.lockfile)) {
    throw new Error(`Missing Hound ${profile} lockfile: ${definition.lockfile}`)
  }
  const venv = venvPaths(home)
  const installEnv = installEnvFor(home, venv.bin)
  console.log(`Installing Hound ${profile} profile`)
  runInherit(
    [
      venv.python,
      "-m",
      "pip",
      "install",
      "--disable-pip-version-check",
      "--no-input",
      "--require-hashes",
      "--no-deps",
      "-r",
      definition.lockfile,
    ],
    installEnv,
  )
  if (profile === "browser") {
    const patchright = venv.consoleScript("patchright")
    if (!existsSync(patchright)) {
      throw new Error(`patchright console script was not installed at ${patchright}`)
    }
    console.log(`Installing managed Chromium into ${houndBrowsersPath(home)}`)
    runInherit([patchright, "install", "chromium"], installEnv)
  }
  const verdict = verifyProfileModules(home, profile)
  if (!verdict.ok) {
    throw new Error(
      `Hound ${profile} profile is incomplete: missing ${verdict.missing.join(", ")} (Python ${pythonVersion})`,
    )
  }
}

const houndSitePackages = (home: string): string => {
  const venv = venvPaths(home)
  const windowsPath = join(venv.dir, "Lib", "site-packages")
  if (existsSync(windowsPath)) {
    return windowsPath
  }
  const lib = join(venv.dir, "lib")
  if (existsSync(lib)) {
    for (const entry of readdirSync(lib)) {
      if (!entry.startsWith("python")) {
        continue
      }
      const candidate = join(lib, entry, "site-packages")
      if (existsSync(candidate)) {
        return candidate
      }
    }
  }
  throw new Error(`Unable to locate Hound site-packages under ${venv.dir}`)
}

/** Applies every pinned source patch to the installed Hound package. */
const applyHoundPatches = (home: string): void => {
  const serverPath = join(houndSitePackages(home), "master_fetch", "server.py")
  const original = readFileSync(serverPath, "utf8")
  if (original.includes(HOUND_PROXY_PATCH_MARKER)) {
    return
  }
  let updated = original
  if (updated.includes(HOUND_PREWARM_TARGET)) {
    if (updated.split(HOUND_PREWARM_TARGET).length - 1 !== 1) {
      throw new Error(
        `Hound ${HOUND_VERSION} source has an ambiguous prewarm patch target`,
      )
    }
    updated = updated.replace(HOUND_PREWARM_TARGET, HOUND_PREWARM_REPLACEMENT)
  } else if (!updated.includes("no startup prewarm")) {
    throw new Error(
      `Hound ${HOUND_VERSION} source does not match the ${HOUND_PROXY_PATCH_NAME} prewarm target`,
    )
  }
  if (updated.includes(HOUND_PROXY_PATCH_INSTALLED_V2)) {
    updated = updated.replace(HOUND_PROXY_PATCH_INSTALLED_V2, HOUND_PROXY_PATCH_REPLACEMENT)
  } else if (updated.includes(HOUND_PROXY_PATCH_INSTALLED_V1)) {
    updated = updated.replace(HOUND_PROXY_PATCH_INSTALLED_V1, HOUND_PROXY_PATCH_REPLACEMENT)
  } else {
    if (updated.split(HOUND_PROXY_PATCH_TARGET).length - 1 !== 1) {
      throw new Error(
        `Hound ${HOUND_VERSION} source does not match the ${HOUND_PROXY_PATCH_NAME} session target`,
      )
    }
    updated = updated.replace(HOUND_PROXY_PATCH_TARGET, HOUND_PROXY_PATCH_REPLACEMENT)
  }
  writeFileSync(serverPath, updated, "utf8")
  console.log(`Applied Hound patch ${HOUND_PROXY_PATCH_NAME}`)
}

const writeManifest = (home: string, manifest: HoundManifest): void => {
  const manifestPath = join(home, "manifest.json")
  const temporaryPath = `${manifestPath}.tmp`
  writeFileSync(temporaryPath, `${JSON.stringify(manifest, null, 2)}\n`, {
    encoding: "utf8",
    mode: 0o600,
  })
  renameSync(temporaryPath, manifestPath)
}

const provision = (options: ProvisionOptions): void => {
  if (!existsSync(LOCKFILE_PATH)) {
    throw new Error(`Missing Hound lockfile: ${LOCKFILE_PATH}`)
  }
  const home = resolveHoundHome(options.home)
  const manifestPath = join(home, "manifest.json")
  const existing = readManifest(manifestPath)

  if (!options.force && existing !== null && manifestIsValid(home, existing)) {
    const missing = options.profiles.filter(
      (profile) =>
        !existing.profiles.includes(profile) || !verifyProfileModules(home, profile).ok,
    )
    const patchMissing = !existing.patches.includes(HOUND_PROXY_PATCH_NAME)
    if (missing.length === 0 && !patchMissing) {
      applyHoundPatches(home)
      const sizeMb = (directorySize(home) / (1024 * 1024)).toFixed(1)
      console.log(
        `Hound ${HOUND_VERSION} is already provisioned at ${home} (${sizeMb} MiB; profiles: ${existing.profiles.join(", ")})`,
      )
      return
    }
    for (const profile of missing) {
      if (profile === "core") {
        throw new Error(
          `Existing Hound installation at ${home} is missing the core runtime. Re-run with --force to rebuild it.`,
        )
      }
      installProfile(home, profile, existing.pythonVersion)
    }
    applyHoundPatches(home)
    const profiles = PROFILE_NAMES.filter(
      (profile) => existing.profiles.includes(profile) || missing.includes(profile),
    )
    writeManifest(home, {
      ...existing,
      profiles,
      patches: [HOUND_PROXY_PATCH_NAME],
      installedAt: new Date().toISOString(),
    })
    const sizeMb = (directorySize(home) / (1024 * 1024)).toFixed(1)
    console.log(
      `Updated Hound ${HOUND_VERSION} at ${home} (${sizeMb} MiB; profiles: ${profiles.join(", ")})`,
    )
    return
  }
  if (existing !== null && !options.force) {
    throw new Error(
      `Existing Hound installation at ${home} does not match the pinned manifest. Re-run with --force to rebuild it.`,
    )
  }
  if (existsSync(home) && !options.force) {
    throw new Error(
      `Existing directory ${home} has no valid Hound manifest. Re-run with --force to rebuild it.`,
    )
  }

  const python = resolvePython(options.python)
  const pythonVersion = readPythonVersion(python)
  if (pythonVersion === null) {
    throw new Error("Unable to read selected Python version")
  }

  if (options.force && existsSync(home)) {
    rmSync(home, { recursive: true, force: true })
  }
  mkdirSync(home, { recursive: true, mode: 0o700 })
  const venv = venvPaths(home)
  const installEnv = installEnvFor(home, venv.bin)

  console.log(`Creating isolated Hound venv at ${venv.dir} using Python ${pythonVersion.version}`)
  runInherit([python, "-m", "venv", venv.dir], installEnv)

  if (!existsSync(venv.python)) {
    throw new Error(`Virtual environment Python was not created at ${venv.python}`)
  }

  console.log("Installing hash-locked Hound requirements")
  runInherit(
    [
      venv.python,
      "-m",
      "pip",
      "install",
      "--disable-pip-version-check",
      "--no-input",
      "--require-hashes",
      "--no-deps",
      "-r",
      LOCKFILE_PATH,
    ],
    installEnv,
  )

  const verify = capture(
    [
      venv.python,
      "-c",
      "import importlib.metadata as m, json; print(json.dumps({'hound': m.version('hound-mcp'), 'mcp': m.version('mcp')}))",
    ],
    installEnv,
  )
  if (!verify.ok) {
    throw new Error(`Failed to verify installed Hound metadata: ${verify.stderr}`)
  }
  let versions: { readonly hound?: unknown; readonly mcp?: unknown }
  try {
    versions = JSON.parse(verify.stdout) as { readonly hound?: unknown; readonly mcp?: unknown }
  } catch {
    throw new Error("Installed Hound metadata was not readable JSON")
  }
  if (versions.hound !== HOUND_VERSION || versions.mcp !== HOUND_MCP_VERSION) {
    throw new Error(
      `Unexpected installed versions: hound-mcp=${String(versions.hound)}, mcp=${String(versions.mcp)}`,
    )
  }

  const executable = venv.consoleScript("hound")
  if (!existsSync(executable)) {
    throw new Error(`Hound executable was not installed at ${executable}`)
  }

  const profiles: Array<HoundProfile> = ["core"]
  for (const profile of options.profiles) {
    if (profile === "core") {
      continue
    }
    installProfile(home, profile, pythonVersion.version)
    profiles.push(profile)
  }

  applyHoundPatches(home)
  const manifestPayload: HoundManifest = {
    schemaVersion: 1,
    package: HOUND_PACKAGE,
    version: HOUND_VERSION,
    wheelSha256: HOUND_WHEEL_SHA256,
    profiles: PROFILE_NAMES.filter((profile) => profiles.includes(profile)),
    sourceRepository: HOUND_SOURCE_REPOSITORY,
    sourceTag: HOUND_SOURCE_TAG,
    sourceCommit: HOUND_SOURCE_COMMIT,
    lockfileSha256: sha256File(LOCKFILE_PATH),
    pythonVersion: pythonVersion.version,
    pythonExecutable: `venv/${process.platform === "win32" ? "Scripts/python.exe" : "bin/python"}`,
    executable: `venv/${process.platform === "win32" ? "Scripts/hound.exe" : "bin/hound"}`,
    mcpVersion: HOUND_MCP_VERSION,
    patches: [HOUND_PROXY_PATCH_NAME],
    installedAt: new Date().toISOString(),
  }
  writeManifest(home, manifestPayload)

  const sizeMb = (directorySize(home) / (1024 * 1024)).toFixed(1)
  console.log(
    `Provisioned Hound ${HOUND_VERSION} at ${home} (${sizeMb} MiB; profiles: ${manifestPayload.profiles.join(", ")})`,
  )
}

const options = parseArgs(process.argv.slice(2))
provision(options)
