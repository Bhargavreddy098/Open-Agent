// Enforces OpenCode's four-tier dependency rules across the openagent workspace.
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const root = process.cwd();
const errors = [];

const rootCargo = readFileSync(join(root, "Cargo.toml"), "utf8");
if (!/unsafe_code\s*=\s*"forbid"/.test(rootCargo)) {
  errors.push('Root Cargo.toml must set unsafe_code = "forbid" under [workspace.lints.rust].');
}

const metaRes = spawnSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], {
  cwd: root,
  encoding: "utf8",
});
if (metaRes.status !== 0) {
  console.error(metaRes.stderr || "cargo metadata failed");
  process.exit(1);
}
const meta = JSON.parse(metaRes.stdout);
const workspaceIds = new Set(meta.workspace_members);
const pkgs = meta.packages.filter((p) => workspaceIds.has(p.id));
const byName = new Map(pkgs.map((p) => [p.name, p]));

const tierOf = (manifestPath) => {
  const rel = manifestPath.replace(/\\/g, "/");
  if (rel.includes("/apps/")) return "app";
  if (rel.includes("/features/")) return "feature";
  if (rel.includes("/crates/")) return "crate";
  return "other";
};

for (const pkg of pkgs) {
  const tier = tierOf(pkg.manifest_path);
  const internalDeps = pkg.dependencies
    .filter((d) => d.kind !== "dev" && byName.has(d.name))
    .map((d) => d.name);

  if (tier === "feature") {
    if (!pkg.name.startsWith("openagent-feature-")) {
      errors.push(`Feature crate "${pkg.name}" must use the openagent-feature-* naming convention.`);
    }
    for (const dep of internalDeps) {
      const depTier = tierOf(byName.get(dep).manifest_path);
      if (depTier === "feature") {
        errors.push(`Cross-feature dependency forbidden: ${pkg.name} -> ${dep}`);
      } else if (depTier === "app") {
        errors.push(`Upward dependency forbidden: ${pkg.name} -> ${dep}`);
      } else if (dep === "openagent-runtime") {
        errors.push(`Feature crate cannot depend on openagent-runtime: ${pkg.name} -> ${dep}`);
      }
    }
  } else if (tier === "crate") {
    if (pkg.name === "openagent-protocol" && internalDeps.length > 0) {
      errors.push(`openagent-protocol must be a leaf crate; found deps: ${internalDeps.join(", ")}`);
    }
    for (const dep of internalDeps) {
      const depTier = tierOf(byName.get(dep).manifest_path);
      if (depTier === "feature" || depTier === "app") {
        errors.push(`Upward dependency forbidden: ${pkg.name} -> ${dep}`);
      }
    }
  }
}

const featuresDir = join(root, "features");
if (existsSync(featuresDir)) {
  const scanFeatureCommands = (dir) => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      const full = join(dir, e.name);
      if (e.isDirectory()) scanFeatureCommands(full);
      else if (e.isFile() && e.name.endsWith(".rs")) {
        const text = readFileSync(full, "utf8");
        if (/Command::new\(\s*"git"\s*\)/.test(text)) {
          errors.push(`Feature crate must not invoke git directly; route through openagent-runtime: ${full}`);
        }
      }
    }
  };
  scanFeatureCommands(featuresDir);
}

const desktopSrc = join(root, "apps", "desktop", "src");
if (existsSync(desktopSrc)) {
  const entries = readdirSync(desktopSrc, { withFileTypes: true });
  const rootRs = entries.filter((e) => e.isFile() && e.name.endsWith(".rs"));
  if (rootRs.length > 10) {
    errors.push(`apps/desktop/src/ has ${rootRs.length} root .rs files (max 10).`);
  }
  const scanWildcards = (dir) => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      const full = join(dir, e.name);
      if (e.isDirectory()) scanWildcards(full);
      else if (e.isFile() && e.name.endsWith(".rs")) {
        const text = readFileSync(full, "utf8");
        if (/\buse\s+crate::\*\s*;/.test(text)) {
          errors.push(`Forbidden wildcard import \`use crate::*;\` in ${full}`);
        }
      }
    }
  };
  scanWildcards(desktopSrc);
}

if (errors.length > 0) {
  for (const err of errors) console.error(`ERROR: ${err}`);
  process.exit(1);
}
console.log(`Checked ${pkgs.length} workspace crates: downward layers and naming clean.`);
