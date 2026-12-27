// Single entry point for cheap structural workspace guardrails.
// Mirrors OpenCode's scripts/guardrails/run.mjs. Runs on Bun or Node >= 18.
import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));
const root = join(here, "../..");

const checks = [
  { name: "arch-check", script: join(here, "arch-check.mjs") },
  { name: "file-size", script: join(here, "file-size.mjs") },
  { name: "folder-shape", script: join(here, "folder-shape.mjs") },
  { name: "doc-check", script: join(here, "doc-check.mjs") },
  { name: "feature-io-check", script: join(here, "feature-io-check.mjs") },
  { name: "typography-check", script: join(here, "typography-check.mjs") },
  { name: "motion-check", script: join(here, "motion-check.mjs") },
];

const started = Date.now();
const failed = [];

for (const check of checks) {
  console.log(`==> ${check.name}`);
  const t0 = Date.now();
  const res = spawnSync(process.execPath, [check.script], {
    cwd: root,
    stdio: "inherit",
  });
  const ms = Date.now() - t0;
  if (res.status !== 0) {
    failed.push(check.name);
    console.log(`FAIL ${check.name} (${ms}ms)\n`);
  } else {
    console.log(`PASS ${check.name} (${ms}ms)\n`);
  }
}

const total = Date.now() - started;
if (failed.length > 0) {
  console.error(`Guardrails failed (${failed.join(", ")}) in ${total}ms.`);
  process.exit(1);
}
console.log(`All ${checks.length} guardrails passed in ${total}ms.`);
