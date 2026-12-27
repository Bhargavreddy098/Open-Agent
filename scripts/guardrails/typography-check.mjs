// Typography guardrail: feature and app crates must name a semantic role instead of a raw
// font size. Runs on Bun or Node >= 18 from the repo root.
//
// scripts/guardrails/typography-grandfather.json records the exact current usage counts:
//   { "<repo-relative file>": <count> }
// Rules:
//   - A file not in the list with any hit is an error.
//   - A file whose count exceeds the recorded count is an error (new raw size).
//   - A file whose count is below the recorded count is an error (lower or remove the entry
//     in the same change; the list only shrinks).
//   - A recorded entry for a missing file, a count of 0, or a file with no hits is an error.
//
// The design system crate is exempt: it owns the scale.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const root = process.cwd();
const errors = [];

const rawSizePattern = /\.(?:text_size|font_size)\(\s*(?:px|rem)\(/g;

const countRawSizes = (text) => {
  const matches = text.match(rawSizePattern);
  return matches ? matches.length : 0;
};

const scanFiles = [];
const walk = (dir) => {
  if (!existsSync(dir)) return;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "target" || entry.name === "node_modules") continue;
      walk(full);
    } else if (entry.isFile() && entry.name.endsWith(".rs")) {
      scanFiles.push(relative(root, full).replace(/\\/g, "/"));
    }
  }
};
walk(join(root, "features"));
walk(join(root, "apps"));
scanFiles.sort();

const current = new Map();
for (const rel of scanFiles) {
  const text = readFileSync(join(root, rel), "utf8");
  const count = countRawSizes(text);
  if (count > 0) current.set(rel, count);
}

const grandfatherPath = join(root, "scripts/guardrails/typography-grandfather.json");
const recorded = existsSync(grandfatherPath)
  ? JSON.parse(readFileSync(grandfatherPath, "utf8"))
  : {};

for (const [rel, count] of current) {
  const allowed = recorded[rel];
  if (allowed === undefined) {
    errors.push(
      `${rel}: ${count} raw font size(s) with no grandfather entry. Use a TypeRole instead.`,
    );
  } else if (count > allowed) {
    errors.push(`${rel}: ${count} raw font sizes, recorded ${allowed}. New raw sizes are not allowed.`);
  } else if (count < allowed) {
    errors.push(
      `${rel}: ${count} raw font sizes, recorded ${allowed}. Lower the entry in the same change.`,
    );
  }
}

for (const [rel, allowed] of Object.entries(recorded)) {
  if (!allowed || allowed <= 0) {
    errors.push(`${rel}: grandfather entry must record a positive count.`);
    continue;
  }
  if (!current.has(rel)) {
    if (!existsSync(join(root, rel))) {
      errors.push(`${rel}: grandfather entry for a missing file.`);
    } else {
      errors.push(`${rel}: grandfather entry recorded ${allowed} but the file now has none. Remove the entry.`);
    }
  }
}

const remaining = [...current.values()].reduce((sum, count) => sum + count, 0);
const files = current.size;

for (const error of errors) console.error(error);

if (errors.length > 0) {
  console.error(`typography-check failed with ${errors.length} error(s).`);
  process.exit(1);
}

console.log(
  `Checked ${scanFiles.length} feature and app files: ${remaining} raw font size(s) in ${files} file(s), all grandfathered.`,
);
