// One-off codemod: replace raw `.text_size(px(N))` call sites with a semantic
// typography role. Run one folder at a time:
//
//   node scripts/migrate/typography-roles.mjs features/workspace
//
// Size to role mapping follows the approved compact scale. Monospace call sites
// map to the monospace roles. After each folder, run the workspace checks and
// lower scripts/guardrails/typography-grandfather.json in the same change.
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";

const target = process.argv[2];
if (!target) {
  console.error("usage: node scripts/migrate/typography-roles.mjs <folder>");
  process.exit(1);
}

const root = process.cwd();
const sizePattern = /\.text_size\(\s*px\(([0-9.]+)\)\s*\)/g;

const roleFor = (size, mono) => {
  if (mono) return size <= 11.0 ? "ToolOutput" : "Code";
  if (size <= 10.0) return "Micro";
  if (size <= 11.0) return "Metadata";
  if (size <= 12.5) return "Navigation";
  if (size <= 13.5) return "ChatMessage";
  if (size <= 15.0) return "BodyLarge";
  if (size <= 17.0) return "Title";
  return "Heading";
};

const isMonoContext = (text, index) => {
  const head = text.slice(Math.max(0, index - 300), index);
  const tail = text.slice(index, index + 300);
  const near = head + tail;
  return /mono_font_family|\bfont_family\(\s*&\s*mono\b|\bfont_family\(mono\b/.test(near);
};

const collect = (dir, acc) => {
  if (!existsSync(dir)) return;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "target") continue;
      collect(full, acc);
    } else if (entry.isFile() && entry.name.endsWith(".rs")) {
      acc.push(full);
    }
  }
};

const files = [];
collect(join(root, target), files);
files.sort();

let changedFiles = 0;
let changedSites = 0;
const counts = new Map();

for (const file of files) {
  const text = readFileSync(file, "utf8");
  if (!sizePattern.test(text)) {
    sizePattern.lastIndex = 0;
    continue;
  }
  sizePattern.lastIndex = 0;

  let sites = 0;
  const replaced = text.replace(sizePattern, (match, raw, offset) => {
    const size = Number.parseFloat(raw);
    const mono = isMonoContext(text, offset);
    const role = roleFor(size, mono);
    sites += 1;
    counts.set(role, (counts.get(role) ?? 0) + 1);
    return `.typography(TypeRole::${role})`;
  });

  if (sites === 0) continue;

  let out = replaced;
  if (!/\bTypographyExt\b/.test(out) || !/\bTypeRole\b/.test(out)) {
    const needs = [];
    if (!/\bTypeRole\b/.test(out)) needs.push("TypeRole");
    if (!/\bTypographyExt\b/.test(out)) needs.push("TypographyExt");
    const lines = out.split("\n");
    let lastUse = -1;
    for (let i = 0; i < lines.length; i += 1) {
      if (/^\s*use\s+[^;]+;\s*$/.test(lines[i])) lastUse = i;
      if (lines[i].startsWith("fn ") || lines[i].startsWith("pub fn ") || lines[i].startsWith("impl ")) break;
    }
    const importLine = `use openagent_theme::${needs.join(", ")};`;
    if (lastUse >= 0) lines.splice(lastUse + 1, 0, importLine);
    else lines.unshift(importLine);
    out = lines.join("\n");
  }

  writeFileSync(file, out);
  changedFiles += 1;
  changedSites += sites;
  console.log(`${relative(root, file).split("\\").join("/")}: ${sites}`);
}

console.log(
  `\n${target}: ${changedSites} sites in ${changedFiles} files ->`,
  [...counts.entries()].map(([role, n]) => `${role}=${n}`).join(" "),
);
