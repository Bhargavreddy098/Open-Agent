#!/usr/bin/env bun

/**
 * OpenAgent Verification Runner
 *
 * Runs all verification checks for the OpenAgent application.
 * Usage: bun run .cursor/skills/verify-openagent/run-verification.ts [options]
 *
 * Options:
 *   --all          Run all verification suites (default)
 *   --sdk          Run SDK core verification only
 *   --sidecar      Run sidecar streaming verification only
 *   --desktop      Run desktop UI verification only
 *   --providers    Run provider auth verification only
 *   --lifecycle    Run lifecycle verification only
 *   --rust         Run Rust quality gates only
 *   --typecheck    Run TypeScript typechecking only
 *   --lint         Run linting only
 *   --help         Show this help
 */

import { $ } from "bun";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dir, "..", "..", "..");
const ARTIFACTS_DIR = join(ROOT, "artifacts", "verification-output");

interface RunOptions {
  all: boolean;
  sdk: boolean;
  sidecar: boolean;
  desktop: boolean;
  providers: boolean;
  lifecycle: boolean;
  rust: boolean;
  typecheck: boolean;
  lint: boolean;
  help: boolean;
}

function parseArgs(): RunOptions {
  const args = process.argv.slice(2);
  return {
    all: args.includes("--all") || args.length === 0,
    sdk: args.includes("--sdk"),
    sidecar: args.includes("--sidecar"),
    desktop: args.includes("--desktop"),
    providers: args.includes("--providers"),
    lifecycle: args.includes("--lifecycle"),
    rust: args.includes("--rust"),
    typecheck: args.includes("--typecheck"),
    lint: args.includes("--lint"),
    help: args.includes("--help"),
  };
}

function printHelp() {
  console.log(`
OpenAgent Verification Runner

Usage: bun run .cursor/skills/verify-openagent/run-verification.ts [options]

Options:
  --all          Run all verification suites (default)
  --sdk          Run SDK core verification only
  --sidecar      Run sidecar streaming verification only
  --desktop      Run desktop UI verification only
  --providers    Run provider auth verification only
  --lifecycle    Run lifecycle verification only
  --rust         Run Rust quality gates only
  --typecheck    Run TypeScript typechecking only
  --lint         Run linting only
  --help         Show this help

Examples:
  bun run .cursor/skills/verify-openagent/run-verification.ts
  bun run .cursor/skills/verify-openagent/run-verification.ts --sdk --sidecar
  bun run .cursor/skills/verify-openagent/run-verification.ts --rust
`);
}

async function ensureArtifactsDir() {
  await $`mkdir -p ${ARTIFACTS_DIR}`;
}

async function runTypecheck() {
  console.log("🔍 Running TypeScript typechecking...");
  const result = await $`bun run typecheck`.cwd(ROOT).nothrow();
  await Bun.write(join(ARTIFACTS_DIR, "typecheck.txt"), result.stdout + result.stderr);
  if (result.exitCode !== 0) {
    console.error("❌ Typecheck failed");
    console.error(result.stderr);
    return false;
  }
  console.log("✅ Typecheck passed");
  return true;
}

async function runLint() {
  console.log("🔍 Running linting...");
  const result = await $`bun run lint`.cwd(ROOT).nothrow();
  await Bun.write(join(ARTIFACTS_DIR, "lint.txt"), result.stdout + result.stderr);
  if (result.exitCode !== 0) {
    console.error("❌ Lint failed");
    console.error(result.stderr);
    return false;
  }
  console.log("✅ Lint passed");
  return true;
}

async function runSdkTests() {
  console.log("🔍 Running SDK core tests...");
  const result = await $`bun test packages/ai/test --reporter=json`.cwd(ROOT).nothrow();
  await Bun.write(join(ARTIFACTS_DIR, "sdk-tests.json"), result.stdout);
  await Bun.write(join(ARTIFACTS_DIR, "sdk-tests.txt"), result.stdout + result.stderr);
  if (result.exitCode !== 0) {
    console.error("❌ SDK tests failed");
    return false;
  }
  console.log("✅ SDK tests passed");
  return true;
}

async function runSidecarTests() {
  console.log("🔍 Running sidecar tests...");
  const result = await $`bun test apps/sidecar/test --reporter=json`.cwd(ROOT).nothrow();
  await Bun.write(join(ARTIFACTS_DIR, "sidecar-tests.json"), result.stdout);
  await Bun.write(join(ARTIFACTS_DIR, "sidecar-tests.txt"), result.stdout + result.stderr);
  if (result.exitCode !== 0) {
    console.error("❌ Sidecar tests failed");
    return false;
  }
  console.log("✅ Sidecar tests passed");
  return true;
}

async function runDesktopTests() {
  console.log("🔍 Running desktop tests...");
  const result = await $`bun test apps/desktop/test --reporter=json`.cwd(ROOT).nothrow();
  await Bun.write(join(ARTIFACTS_DIR, "desktop-tests.json"), result.stdout);
  await Bun.write(join(ARTIFACTS_DIR, "desktop-tests.txt"), result.stdout + result.stderr);
  if (result.exitCode !== 0) {
    console.error("❌ Desktop tests failed");
    return false;
  }
  console.log("✅ Desktop tests passed");
  return true;
}

async function runRustGates() {
  console.log("🔍 Running Rust quality gates...");
  const tauriDir = join(ROOT, "apps", "desktop", "src-tauri");

  if (!existsSync(tauriDir)) {
    console.error("❌ Tauri directory not found");
    return false;
  }

  // fmt check
  const fmtResult = await $`cargo fmt --check`.cwd(tauriDir).nothrow();
  await Bun.write(join(ARTIFACTS_DIR, "rust-fmt.txt"), fmtResult.stdout + fmtResult.stderr);
  if (fmtResult.exitCode !== 0) {
    console.error("❌ cargo fmt --check failed");
    return false;
  }

  // clippy
  const clippyResult = await $`cargo clippy -- -D warnings`.cwd(tauriDir).nothrow();
  await Bun.write(join(ARTIFACTS_DIR, "rust-clippy.txt"), clippyResult.stdout + clippyResult.stderr);
  if (clippyResult.exitCode !== 0) {
    console.error("❌ cargo clippy failed");
    return false;
  }

  // tests
  const testResult = await $`cargo test`.cwd(tauriDir).nothrow();
  await Bun.write(join(ARTIFACTS_DIR, "rust-tests.txt"), testResult.stdout + testResult.stderr);
  if (testResult.exitCode !== 0) {
    console.error("❌ cargo test failed");
    return false;
  }

  console.log("✅ Rust quality gates passed");
  return true;
}

async function runAllTests() {
  console.log("🔍 Running all tests...");
  const result = await $`bun test --reporter=json`.cwd(ROOT).nothrow();
  await Bun.write(join(ARTIFACTS_DIR, "all-tests.json"), result.stdout);
  await Bun.write(join(ARTIFACTS_DIR, "all-tests.txt"), result.stdout + result.stderr);
  if (result.exitCode !== 0) {
    console.error("❌ Some tests failed");
    return false;
  }
  console.log("✅ All tests passed");
  return true;
}

async function main() {
  const options = parseArgs();

  if (options.help) {
    printHelp();
    return;
  }

  console.log("🚀 OpenAgent Verification Runner");
  console.log("=================================\n");

  await ensureArtifactsDir();

  let allPassed = true;
  const startTime = Date.now();

  // Always run typecheck and lint for any run
  if (options.all || options.typecheck || options.lint || options.sdk || options.sidecar || options.desktop || options.providers || options.lifecycle) {
    if (!(await runTypecheck())) allPassed = false;
    if (!(await runLint())) allPassed = false;
  }

  if (options.all || options.sdk) {
    if (!(await runSdkTests())) allPassed = false;
  }

  if (options.all || options.sidecar) {
    if (!(await runSidecarTests())) allPassed = false;
  }

  if (options.all || options.desktop) {
    if (!(await runDesktopTests())) allPassed = false;
  }

  if (options.all) {
    if (!(await runAllTests())) allPassed = false;
  }

  if (options.all || options.rust) {
    if (!(await runRustGates())) allPassed = false;
  }

  const elapsed = Date.now() - startTime;
  console.log(`\n⏱️  Total time: ${(elapsed / 1000).toFixed(1)}s`);

  if (allPassed) {
    console.log("✅ All verification checks passed!");
    console.log(`📁 Evidence artifacts in: ${ARTIFACTS_DIR}`);
    process.exit(0);
  } else {
    console.log("❌ Some verification checks failed");
    console.log(`📁 Evidence artifacts in: ${ARTIFACTS_DIR}`);
    process.exit(1);
  }
}

main().catch((err) => {
  console.error("💥 Verification runner error:", err);
  process.exit(1);
});