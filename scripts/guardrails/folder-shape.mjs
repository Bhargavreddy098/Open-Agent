// Checks folder breadth (> 40 warn, > 60 error) and prefix-family subfolders.
import { existsSync, readdirSync } from "node:fs";
import { join, relative } from "node:path";

const root = process.cwd();
const errors = [];
const warnings = [];

const walk = (dir) => {
  if (!existsSync(dir)) return;
  const entries = readdirSync(dir, { withFileTypes: true });
  const files = entries.filter((e) => e.isFile() && e.name.endsWith(".rs")).map((e) => e.name);
  const dirs = new Set(entries.filter((e) => e.isDirectory()).map((e) => e.name));
  const rel = relative(root, dir).replace(/\\/g, "/");

  if (files.length > 60) {
    errors.push(`${rel}: ${files.length} .rs files (max 60).`);
  } else if (files.length > 40) {
    warnings.push(`${rel}: ${files.length} .rs files (warn > 40).`);
  }

  const byPrefix = new Map();
  for (const name of files) {
    const stem = name.slice(0, -3);
    const idx = stem.indexOf("_");
    if (idx > 0) {
      const prefix = stem.slice(0, idx);
      byPrefix.set(prefix, (byPrefix.get(prefix) || 0) + 1);
    }
  }
  for (const [prefix, count] of byPrefix) {
    const hasOwner = files.includes(`${prefix}.rs`) || dirs.has(prefix);
    if ((hasOwner && count >= 2) || count >= 3) {
      errors.push(`${rel}: prefix family "${prefix}_*.rs" (${count} siblings) should move into "${prefix}/".`);
    }
  }

  for (const d of dirs) {
    if (d === "examples" || d === "benches" || d === "bin" || d === "target") continue;
    walk(join(dir, d));
  }
};

for (const top of ["apps", "crates", "features"]) walk(join(root, top));

for (const w of warnings) console.log(`WARN: ${w}`);
for (const e of errors) console.error(`ERROR: ${e}`);
if (errors.length > 0) process.exit(1);
console.log("Folder shape check clean.");
