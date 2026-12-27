# Guardrails, configuration, and testing

Reference for workspace lint configuration, automated structural checks under `scripts/guardrails/`, the inline test inventory, and CI. File, line, and test counts change with every edit, so they are not hardcoded here; use the snippet in [Reproducing file and test counts](#reproducing-file-and-test-counts) when you need current values.

## Running verification

Run these commands from the repository root:

```powershell
cargo fmt --all -- --check
cargo test -j 1 --workspace
cargo clippy -j 1 --workspace --all-targets
powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
cargo build -j 1 --release -p openagent-desktop
```

Use `-j 1` (or `-j 2`) on Windows machines with limited paging file space; linking all test binaries in parallel can fail with `os error 1455`. On POSIX shells, run `sh scripts/guardrails.sh`. Both guardrail wrappers prefer `bun` and fall back to `node` (Node.js 18+). The `mcp.rs` and `freehand.rs` MCP tests require `node` on `PATH`.

## Workspace toolchain and lint configuration

| File | Key settings |
| --- | --- |
| `Cargo.toml` | Workspace resolver `3`, version `2.0.0`, edition `2024`, MSRV `1.85`, MIT license. Single UI dependency `gpui-kit = "1.0.0"`. Workspace deps: `serde`, `serde_json`, `reqwest` (`0.12`, `default-features = false`, `["json", "rustls-tls", "blocking"]`), plus observability and hashing crates `tracing = "0.1"`, `tracing-subscriber` (`0.3`, features `env-filter`, `fmt`, `json`), `tracing-appender = "0.2"`, and `sha2 = "0.10"`. |
| `[workspace.lints.rust]` | `unsafe_code = "forbid"`, `missing_docs = "warn"`. |
| `[workspace.lints.clippy]` | `all = "warn"`, `pedantic = "warn"`, `unwrap_used = "warn"`, `expect_used = "warn"`, `panic = "warn"`. Allowed: `module_name_repetitions`, `missing_errors_doc`, `missing_panics_doc`, `must_use_candidate`, plus two structural lints suppressed workspace-wide with justification comments in `Cargo.toml`: `too_many_lines` (giant legacy modules are monitored by `file-size.mjs`; splitting them risks behavior changes) and `struct_excessive_bools` (config/settings/UI-state structs carry boolean flags by design). |
| `clippy.toml` | `msrv = "1.85"`, `cognitive-complexity-threshold = 25`, `too-many-arguments-threshold = 7`, `max-fn-params-bools = 1`, `max-struct-bools = 1`. |
| `.rustfmt.toml` | `max_width = 100`, `tab_spaces = 4`, `edition = "2024"`, `merge_derives = true`, `use_field_init_shorthand = true`, `use_try_shorthand = true`. |
| `rust-toolchain.toml` | `channel = "stable"`, components `clippy` and `rustfmt`. |
| `.cargo/config.toml` | `[net] git-fetch-with-cli = true`. |
| `.env.example` | Desktop-only optional env vars: `OPENAGENT_MANAGED_GATEWAY_URL` and BYOK fallbacks (`OPENROUTER_API_KEY`, `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`). Server-side Bifrost settings live in `backend/.env.example`. |

## Automated guardrails (`scripts/guardrails/`)

`run.mjs` runs seven scripts in order and exits non-zero if any script fails:

1. **`arch-check.mjs`.** Verifies `unsafe_code = "forbid"` in root `Cargo.toml`, queries `cargo metadata --no-deps`, enforces the four-tier downward DAG (`openagent-protocol` leaf, `openagent-feature-*` naming, zero cross-feature deps, zero feature-to-runtime deps, zero upward deps), blocks `Command::new("git")` in `features/`, caps `apps/desktop/src/` at 10 root `.rs` files, and forbids `use crate::*;` in `apps/desktop/src/`.
2. **`file-size.mjs`.** Monitor-only script warning on `.rs` files over **800 lines** (never fails the run) and printing how many files are over the limit.
3. **`folder-shape.mjs`.** Warns when a folder exceeds 40 `.rs` files (errors above 60) and errors when sibling `prefix_*.rs` files should move into a `prefix/` directory.
4. **`doc-check.mjs`.** Scans root `*.md`, `docs/**/*.md`, and `plugins/**/*.md` (skipping `target/`, `node_modules/`, `.audit-*`, fenced code blocks, and inline code spans). It fails on:
	- Relative markdown links `[text](target)` whose path (after stripping `#anchor` / `?query` and decoding `%20`) does not resolve to an existing file or directory relative to the doc. `http(s)://`, `mailto:`, other schemes, and pure `#anchors` are skipped.
	- Symbol table violations in [`scripts/guardrails/doc-symbols.json`](../../scripts/guardrails/doc-symbols.json), an explicit list of `{ "doc", "symbol", "source" }` entries asserting that a doc references a symbol defined in that source file. The check fails closed when the doc or source file is missing, when the source has no `fn`/`struct`/`enum`/`trait`/`const`/`static`/`type`/`mod`/`macro_rules!` definition or `pub use` re-export of the symbol, or when the doc no longer mentions the symbol. Add or update entries in the same change that moves a symbol or rewrites its doc.
	- Known-stale hardcoded count phrases (the file, line, and test counts removed from these docs) returning to any scanned doc. `pendingCountCleanup` in `doc-check.mjs` is an empty, shrink-only escape hatch; an entry with no remaining stale phrase is an error.
5. **`feature-io-check.mjs`.** Scans `features/**/*.rs` for direct I/O, process, and network usage: `std::fs`, `std::process`, `Command::new`, `std::net`, `TcpStream`, `UdpSocket`, `reqwest::`, `hyper::`, `ureq::`. Current usage is recorded exactly in [`scripts/guardrails/feature-io-grandfather.json`](../../scripts/guardrails/feature-io-grandfather.json) (`{ "<file>": { "<pattern>": <count> } }`). A file not listed with any hit fails; a listed count above the recorded count fails as new usage; a count below the recorded count fails so the entry is lowered or removed in the same change; zero counts, unknown patterns, and entries for missing files or files with no hits fail. The list only shrinks: route new feature work through `openagent-runtime` callbacks instead. The grandfather file is now empty (`{}`): the last entry, the `features/chat/src/chat_view.rs` `std::fs::metadata` stat for attached-file sizes, was replaced by the `set_on_file_size` callback port wired to `openagent_runtime::shell_exec::file_size_bytes`. The inspector's former direct `std::fs` / `Command::new("powershell.exe")` / `Command::new("sh")` usage was removed earlier and routes through `openagent-runtime::shell_exec` callbacks wired in `apps/desktop/src/app.rs`.
6. **`typography-check.mjs`.** Scans `features/` and `apps/` `.rs` files for raw `.text_size(px/rem(...))` and `.font_size(px/rem(...))` calls so typography flows through `TypeRole` (`openagent_theme::typography`). Grandfathered legacy sites are tracked in `scripts/guardrails/typography-grandfather.json` (currently empty).
7. **`motion-check.mjs`.** Scans `features/` and `apps/` `.rs` files for raw animation calls so motion respects `openagent_theme::motion` and reduced-motion preferences. Grandfathered legacy sites are tracked in `scripts/guardrails/motion-grandfather.json` (currently empty).

## Test inventory

Every test is an inline `#[test]` function in the file listed; count them with the snippet below. The table tracks coverage areas, not counts.

| File | Coverage |
| --- | --- |
| `crates/openagent-protocol/src/models.rs` | Usage rollups, legacy JSON deserialization, run-ID ring caps |
| `crates/openagent-protocol/src/stream.rs` | SSE token parsing and comment/blank ignoring |
| `crates/openagent-runtime/src/agent.rs` | Overflow/stream-options errors, SSE parsing, cancel sleep, `OnSessionStart` hooks |
| `crates/openagent-runtime/src/context.rs` | Compaction, tool-pair preservation, Freehand metrics, 11-section summary |
| `crates/openagent-runtime/src/freehand.rs` | Core prompt and 3 tools, host shell, timeouts, transcript edits/reverts, budgets, subagents, `load_skill` + traversal, MCP permissions + hooks |
| `crates/openagent-runtime/src/lib.rs` | Redaction, URL normalization, SSE, path traversal, permissions, tool parity, categories, skill frontmatter |
| `crates/openagent-runtime/src/mcp.rs` | Session reuse/recovery, real timeout + secret injection, per-server concurrency, `Content-Length` framing, Streamable HTTP JSON/SSE/auth/`Mcp-Session-Id` |
| `crates/openagent-runtime/src/openai_plugins.rs` | OpenAI `marketplace.json` + `.codex-plugin/plugin.json` overlay parsing |
| `crates/openagent-runtime/src/plugin_catalog.rs` | 11-category catalog integrity, prerequisite binary/secret detection |
| `crates/openagent-runtime/src/plugins.rs` | Plugin ID validation, local install/toggle/update/remove round-trip, Claude `.mcp.json` manifest |
| `crates/openagent-runtime/src/secrets.rs` | Redacted `Debug`, short-prefix non-early-break, multi-vendor/Bearer redaction, 64 KiB exact-value perf, session-only fallback with explicit save errors, keychain round-trip when a keychain is available |
| `crates/openagent-runtime/src/skills.rs` | CRLF + full Agent Skills fields, resource read/traversal block, bounded progressive catalog, 6 bundled gap-fill skills |
| `crates/openagent-runtime/src/store.rs` | Session ID validation, atomic writes, corrupt store backup, deletion traversal guard, startup reconciliation, legacy extension compatibility |
| `crates/openagent-runtime/src/telemetry.rs` | Env-filter config parsing, redaction registry scrubbing, log writer buffering, crash-report redaction and write, diagnostics copy/truncation budgets |
| `crates/openagent-runtime/src/tools.rs` | Tool definition sync, read-only bash guard allow/block lists |
| `crates/openagent-protocol/src/policy.rs` | `WorkspaceRoot` validation, trust/capability/network/env semantics, generation handling, `InstructionBundle` hash determinism and tamper rejection |
| `crates/openagent-protocol/src/settings.rs` | `MotionPreference` default, serde round-trip, legacy settings fallback |
| `crates/openagent-theme/src/motion_system.rs` | Easing endpoint/monotonicity, preference scaling of durations/stagger/loops, interruptible `MotionPresence` reversal |
| `apps/desktop/src/app.rs` | Provider/model selection, palette navigation, shell defaults |
| `crates/openagent-runtime/src/policy.rs` | Seven-level precedence truth tables, session grant scoping/expiry, rule grammar matching, effective-policy mapping |
| `crates/openagent-runtime/src/trust.rs` | Trust key normalization, trusted/untrusted/clear semantics, corrupt-entry fail-closed, Windows case-insensitive keys |
| `crates/openagent-runtime/src/workspace_fs.rs` | Relative-path hazard rejection, symlink/junction escapes, hard-link writes, path injection, atomic version-checked writes, swap-after-check race |
| `crates/openagent-runtime/src/instructions.rs` | Bundle assembly determinism and persistence, version bump without transcript rewrite, v1 migration and tamper recording, request compilation, untrusted labeling, role validation, store fail-closed |
| `features/inspector/src/inspector_view.rs` | URL detection and terminal CWD sentinel splitting |

Crates and modules with zero inline tests: `openagent-feature-workspace`, `openagent-feature-chat`, `openagent-feature-settings`, `git.rs`, `ids.rs`, and `extensions.rs`.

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

## Continuous integration

[`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) runs on `push`, `pull_request`, and `workflow_dispatch` with `contents: read` permissions.

**Windows gate (blocking, `windows-latest`, `shell: bash`).** Checkout, stable Rust toolchain matching `rust-toolchain.toml` (`clippy`, `rustfmt`), Node 20 (the MCP tests spawn `node`), `Swatinem/rust-cache@v2`, then in order:

1. `cargo fmt --all -- --check`
2. `cargo clippy -j 1 --workspace --all-targets -- -D warnings`
3. `cargo test -j 1 --workspace`
4. `cargo test -j 1 -p openagent-runtime telemetry` (redaction canary filter; passes with zero matching tests if none exist yet)
5. `node scripts/guardrails/run.mjs` (covers `arch-check`, `file-size`, `folder-shape`, `doc-check`, and `feature-io-check`)
6. Advisory benchmark gate (`continue-on-error: true`): `cargo bench -j 1 -p openagent-runtime --bench baseline` then `node scripts/bench/gate.mjs`. A `REVIEW` verdict means a case slowed by more than 3 combined standard deviations against the recorded baseline; inspect the flagged case rather than treating it as a build failure. See [`benchmarks.md`](benchmarks.md).

**Advisory compile (`ubuntu-latest`, `macos-latest`).** A matrix job with `continue-on-error: true` and `fail-fast: false` runs `cargo check -j 1 --workspace`. These jobs stay non-blocking until the platform sandbox and credential backends pass their prototypes; Windows is the only blocking platform.
