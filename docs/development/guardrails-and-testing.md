# Guardrails, configuration, and testing

Reference for workspace lint configuration, automated structural checks under `scripts/guardrails/`, and workspace unit and integration tests.

## Running verification

Run these commands from `d:\craft\claude-code-desktop`:

```powershell
cargo test -j 1 --workspace
cargo clippy -j 1 --workspace --all-targets
powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
cargo build -j 1 --release -p openagent-desktop
```

Use `-j 1` (or `-j 2`) on Windows machines with limited paging file space; linking all 8 test binaries in parallel can fail with `os error 1455`. On POSIX shells, run `sh scripts/guardrails.sh`. Both guardrail wrappers prefer `bun` and fall back to `node` (Node.js 18+).

## Workspace toolchain and lint configuration

| File | Key settings |
| --- | --- |
| `Cargo.toml` | Workspace resolver `3`, version `2.0.0`, edition `2024`, MSRV `1.85`, MIT license. Single UI dependency `gpui-kit = "1.0.0"`. Workspace deps: `serde`, `serde_json`, `reqwest` (`0.12`, `default-features = false`, `["json", "rustls-tls", "blocking"]`). |
| `[workspace.lints.rust]` | `unsafe_code = "forbid"`, `missing_docs = "warn"`. |
| `[workspace.lints.clippy]` | `all = "warn"`, `pedantic = "warn"`, `unwrap_used = "warn"`, `expect_used = "warn"`, `panic = "warn"`. Allowed: `module_name_repetitions`, `missing_errors_doc`, `missing_panics_doc`, `must_use_candidate`. |
| `clippy.toml` | `msrv = "1.85"`, `cognitive-complexity-threshold = 25`, `too-many-arguments-threshold = 7`, `max-fn-params-bools = 1`, `max-struct-bools = 1`. |
| `.rustfmt.toml` | `max_width = 100`, `tab_spaces = 4`, `edition = "2024"`, `merge_derives = true`, `use_field_init_shorthand = true`, `use_try_shorthand = true`. |
| `rust-toolchain.toml` | `channel = "stable"`, components `clippy` and `rustfmt`. |
| `.cargo/config.toml` | `[net] git-fetch-with-cli = true`. |
| `.env.example` | Optional env var fallbacks: `OPENROUTER_API_KEY`, `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`, `BIFROST_VIRTUAL_KEY`. |

## Automated guardrails (`scripts/guardrails/`)

`run.mjs` runs three scripts in order and exits non-zero if any script fails:

1. **`arch-check.mjs`.** Verifies `unsafe_code = "forbid"` in root `Cargo.toml`, queries `cargo metadata --no-deps`, enforces the four-tier downward DAG (`openagent-protocol` leaf, `openagent-feature-*` naming, zero cross-feature deps, zero feature-to-runtime deps, zero upward deps), blocks `Command::new("git")` in `features/`, caps `apps/desktop/src/` at 10 root `.rs` files (currently 5: `app.rs`, `exports.rs`, `extensions.rs`, `lib.rs`, `main.rs`), and forbids `use crate::*;` in `apps/desktop/src/`.
	- Gap: only scans `Command::new("git")` in `features/`, so direct `powershell.exe` / `sh` spawns in `features/inspector/src/inspector_view.rs` pass unflagged.
2. **`file-size.mjs`.** Monitor-only script warning on `.rs` files over **800 lines** (never fails the run). Run `scripts/guardrails.ps1` to see the current list of files over the monitor threshold.
3. **`folder-shape.mjs`.** Warns when a folder exceeds 40 `.rs` files (errors above 60) and errors when sibling `prefix_*.rs` files should move into a `prefix/` directory.

## Test inventory (run `cargo test -j 1 --workspace` for live counts)

| File | Count | Coverage |
| --- | ---: | --- |
| `crates/openagent-protocol/src/models.rs` | 4 | Usage rollups, legacy JSON deserialization, run-ID ring caps |
| `crates/openagent-protocol/src/stream.rs` | 2 | SSE token parsing and comment/blank ignoring |
| `crates/openagent-runtime/src/agent.rs` | 7 | Overflow/stream-options errors, SSE parsing, cancel sleep, `OnSessionStart` hooks |
| `crates/openagent-runtime/src/context.rs` | 6 | Compaction, tool-pair preservation, Freehand metrics, 11-section summary |
| `crates/openagent-runtime/src/freehand.rs` | 38 | Core prompt and 3 tools, host shell, timeouts, transcript edits/reverts, budgets, subagents, `load_skill` + traversal, MCP permissions + hooks |
| `crates/openagent-runtime/src/lib.rs` | 8 | Redaction, URL normalization, SSE, path traversal, permissions, tool parity, categories, skill frontmatter |
| `crates/openagent-runtime/src/mcp.rs` | 5 | Session reuse/recovery, real timeout + secret injection, per-server concurrency, `Content-Length` framing, Streamable HTTP JSON/SSE/auth/`Mcp-Session-Id` |
| `crates/openagent-runtime/src/openai_plugins.rs` | 1 | OpenAI `marketplace.json` + `.codex-plugin/plugin.json` overlay parsing |
| `crates/openagent-runtime/src/plugin_catalog.rs` | 2 | 11-category catalog integrity, prerequisite binary/secret detection |
| `crates/openagent-runtime/src/plugins.rs` | 3 | Plugin ID validation, local install/toggle/update/remove round-trip, Claude `.mcp.json` manifest |
| `crates/openagent-runtime/src/secrets.rs` | 5 | Redacted `Debug`, short-prefix non-early-break, multi-vendor/Bearer redaction, 64 KiB exact-value perf, scoped DPAPI atomic round-trip |
| `crates/openagent-runtime/src/skills.rs` | 4 | CRLF + full Agent Skills fields, resource read/traversal block, bounded progressive catalog, 6 bundled gap-fill skills |
| `crates/openagent-runtime/src/store.rs` | 7 | Session ID validation, atomic writes, corrupt store backup, deletion traversal guard, startup reconciliation, legacy extension compatibility |
| `crates/openagent-runtime/src/tools.rs` | 3 | Tool definition sync, read-only bash guard allow/block lists |
| `features/inspector/src/inspector_view.rs` | 2 | URL detection and terminal CWD sentinel splitting |

Crates and modules with zero inline tests: `openagent-theme`, `openagent-feature-workspace`, `openagent-feature-chat`, `openagent-feature-settings`, `openagent-desktop`, `git.rs`, `ids.rs`, `extensions.rs`, and `settings.rs`.

## Reproducing file and test counts

```powershell
$files = Get-ChildItem -Path apps,crates,features -Recurse -Filter "*.rs" -File | Sort-Object FullName
$lines = 0; $tests = 0
foreach ($f in $files) {
	$content = Get-Content $f.FullName
	$lines += $content.Count
	$tests += ($content | Select-String -Pattern "#\[test\]").Count
}
Write-Output "files=$($files.Count) lines=$lines tests=$tests"
```
