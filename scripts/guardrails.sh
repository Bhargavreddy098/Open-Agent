#!/usr/bin/env sh
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
if command -v bun >/dev/null 2>&1; then
  exec bun scripts/guardrails/run.mjs
elif command -v node >/dev/null 2>&1; then
  exec node scripts/guardrails/run.mjs
else
  echo "guardrails requires Bun or Node.js 18+ on PATH." >&2
  exit 1
fi
