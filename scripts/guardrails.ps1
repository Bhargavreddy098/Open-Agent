$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $runner = Get-Command bun -ErrorAction SilentlyContinue
    if (-not $runner) { $runner = Get-Command node -ErrorAction SilentlyContinue }
    if (-not $runner) {
        throw "guardrails requires Bun or Node.js 18+ on PATH."
    }
    & $runner.Source "scripts/guardrails/run.mjs"
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
