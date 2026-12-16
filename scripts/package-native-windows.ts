import { createHash } from "node:crypto"
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs"
import { join, relative, resolve } from "node:path"

/**
 * Stages a self-contained Windows folder for the native GPUI Kit shell.
 *
 * Layout produced (no installer, no bundler — the whole "bundling" story is
 * this folder):
 *
 *   <out>/openagent-native.exe     release executable with the embedded icon
 *   <out>/sidecar/main.js          single-file Bun bundle of apps/sidecar
 *   <out>/LAUNCH.txt               prerequisites and launch instructions
 *   <out>/manifest.json            revision, tool versions and file hashes
 *
 * The executable resolves `sidecar/main.js` next to itself, so the folder can
 * be copied anywhere. Bun itself is a documented prerequisite: the app does
 * not embed a JavaScript runtime.
 */

interface PackageOptions {
  readonly outDir: string
  readonly skipBuild: boolean
}

const ROOT = process.cwd()
const NATIVE_DIR = join(ROOT, "apps", "desktop", "native")
const SIDECAR_ENTRY = join(ROOT, "apps", "sidecar", "src", "main.ts")
const RELEASE_EXE = join(NATIVE_DIR, "target", "release", "openagent-native.exe")
const DEFAULT_OUT = join(ROOT, "dist", "native-windows")

const parseArgs = (argv: ReadonlyArray<string>): PackageOptions => {
  let outDir = DEFAULT_OUT
  let skipBuild = false
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index]
    if (argument === "--skip-build") {
      skipBuild = true
      continue
    }
    if (argument === "--out") {
      const value = argv[index + 1]
      if (value === undefined) {
        throw new Error("--out needs a directory")
      }
      outDir = resolve(value)
      index += 1
      continue
    }
    throw new Error(`Unknown argument: ${argument}`)
  }
  return { outDir, skipBuild }
}

const run = (command: ReadonlyArray<string>, cwd: string): void => {
  const result = Bun.spawnSync([...command], { cwd, stdout: "inherit", stderr: "inherit" })
  if (result.exitCode !== 0) {
    throw new Error(`Command failed (${result.exitCode}): ${command.join(" ")}`)
  }
}

const capture = (command: ReadonlyArray<string>, cwd: string): string => {
  const result = Bun.spawnSync([...command], { cwd, stdout: "pipe", stderr: "pipe" })
  if (result.exitCode !== 0) {
    return "unknown"
  }
  return result.stdout.toString().trim()
}

const sha256 = (path: string): string =>
  createHash("sha256").update(readFileSync(path)).digest("hex")

const launchText = `OpenAgent (native GPUI Kit shell) — Windows launch notes
==========================================================

There is no installer and no Tauri bundle: this folder is the whole release.
Copy it anywhere and run it.

What is in this folder
----------------------
    openagent-native.exe   the GPUI Kit desktop shell; the app icon and version
                           resource are embedded in the executable
    sidecar/main.js        the Bun sidecar bundled into one file
    manifest.json          revision, tool versions and file hashes
    LAUNCH.txt             this file

Prerequisites
-------------
1. Windows 10 or 11 (x64).
2. Bun 1.4.x on PATH, or set OPENAGENT_BUN_PATH to bun.exe.
   The app does not embed a JavaScript runtime; without Bun the window
   still opens and Settings > Runtime shows the missing-prerequisite error.
3. No WebView2, no Tauri, no .NET runtime is used or required.

Launch
------
    openagent-native.exe

The executable resolves sidecar/main.js next to itself, so the working
directory it is started from does not matter. Run it with no arguments.

Optional environment
--------------------
    OPENAGENT_DATA_DIR=<dir>       overrides %LOCALAPPDATA% for preferences
    OPENAGENT_BUN_PATH=<bun.exe>   explicit Bun executable
    OPENAGENT_SIDECAR_ENTRY=<file> explicit sidecar entry (default: sidecar/main.js)
    OPENAGENT_VAULT_TOKEN / OPENAGENT_SIDECAR_TOKEN are generated per launch.

Where things live
-----------------
    preferences : %LOCALAPPDATA%\\openagent\\preferences.json
    credentials : Windows Credential Manager, service "dev.openagent.desktop",
                  account "provider:<providerId>" (unchanged from the legacy app)
    logs        : diagnostics go to stderr; run from a console to capture them
                  (the sidecar's own stderr is forwarded with a [sidecar] prefix)

Upgrade
-------
Replace this folder with the newer one (or point at another copy). There is no
installer, no service and no registry entry to migrate, and user data is not
stored in the folder: preferences stay in %LOCALAPPDATA% and credentials stay in
Windows Credential Manager, so a folder swap keeps them. The sidecar is bundled
per release, so the new folder carries its own sidecar/main.js.

Rollback
--------
Keep the previous working folder and copy it back over this one. User data in
%LOCALAPPDATA% and Windows Credential Manager is never touched by a folder swap.
`

const main = (): void => {
  const options = parseArgs(Bun.argv.slice(2))

  if (!options.skipBuild) {
    run(
      [
        "cargo",
        "build",
        "--manifest-path",
        join("apps", "desktop", "native", "Cargo.toml"),
        "--locked",
        "--release",
      ],
      ROOT,
    )
  }

  if (!existsSync(RELEASE_EXE)) {
    throw new Error(
      `Missing release executable at ${relative(ROOT, RELEASE_EXE)}. Run without --skip-build first.`,
    )
  }

  rmSync(options.outDir, { recursive: true, force: true })
  mkdirSync(join(options.outDir, "sidecar"), { recursive: true })

  const stagedExe = join(options.outDir, "openagent-native.exe")
  copyFileSync(RELEASE_EXE, stagedExe)
  const sidecarBundle = join(options.outDir, "sidecar", "main.js")
  run(
    ["bun", "build", SIDECAR_ENTRY, "--target=bun", "--outfile", sidecarBundle],
    ROOT,
  )

  writeFileSync(join(options.outDir, "LAUNCH.txt"), launchText, "utf8")

  const files = ["openagent-native.exe", "sidecar/main.js", "LAUNCH.txt"].map((entry) => {
    const full = join(options.outDir, entry)
    return {
      path: entry,
      bytes: statSync(full).size,
      sha256: sha256(full),
    }
  })

  const revision = capture(["git", "rev-parse", "HEAD"], ROOT)
  const dirty = capture(["git", "status", "--short"], ROOT).length > 0
  const manifest = {
    name: "openagent-native",
    platform: "windows-x64",
    revision,
    workingTreeDirty: dirty,
    stagedAtUtc: new Date().toISOString(),
    tools: {
      rustc: capture(["rustc", "--version"], ROOT),
      cargo: capture(["cargo", "--version"], ROOT),
      bun: capture(["bun", "--version"], ROOT),
    },
    prerequisites: {
      bun: "1.4.x on PATH or OPENAGENT_BUN_PATH",
      webview2: "not required",
    },
    files,
  }
  writeFileSync(
    join(options.outDir, "manifest.json"),
    `${JSON.stringify(manifest, null, 2)}\n`,
    "utf8",
  )

  process.stdout.write(`Staged ${relative(ROOT, options.outDir)} (${files.length} files)\n`)
  for (const file of files) {
    process.stdout.write(`  ${file.path}  ${file.bytes} bytes  ${file.sha256.slice(0, 12)}\n`)
  }
}

main()
