// Line-count monitor matching OpenCode's scripts/file-size.sh (warns > 800 lines).
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const root = process.cwd();
const warnLimit = 800;
const warnings = [];

const walk = (dir) => {
  if (!existsSync(dir)) return;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      walk(full);
    } else if (entry.isFile() && entry.name.endsWith(".rs")) {
      const lines = readFileSync(full, "utf8").split(/\r?\n/).length;
      if (lines > warnLimit) {
        warnings.push({ path: relative(root, full).replace(/\\/g, "/"), lines });
      }
    }
  }
};

for (const top of ["apps", "crates", "features"]) walk(join(root, top));

warnings.sort((a, b) => b.lines - a.lines);
for (const w of warnings) {
  console.log(`WARN: ${w.path} (${w.lines} lines > ${warnLimit})`);
}
if (warnings.length === 0) {
  console.log("All .rs files are <= 800 lines.");
} else {
  console.log(`Reported ${warnings.length} file(s) over ${warnLimit} lines (monitor only).`);
}
