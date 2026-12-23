# openagent (Rust and GPUI Desktop)

Native desktop AI coding assistant built with Rust and GPUI Kit (`gpui-kit`), organized using a four-tier layout (`plugins/` -> `features/` -> `crates/` -> `apps/`).

## Quick start

```powershell
cd d:\craft\code-desktop
cargo run -p openagent-desktop
```

## Configure a provider

1. Launch the app with `cargo run -p openagent-desktop`.
2. Open **Settings -> Providers & Models** (`Ctrl+,`).
3. Choose a preset (`Preset: OpenRouter (DeepSeek)` or `Preset: Bifrost Local`) or enter a Name, Base URL, and API Key. Provider keys are stored in the operating system keychain (Windows Credential Manager, macOS Keychain, or Linux Secret Service); when the keychain is unavailable they stay in memory for the session only and the app shows a warning.
4. Click **Save & Fetch Models** and pick a default model.

Optional environment variable fallbacks live in `.env.example`: `OPENROUTER_API_KEY`, `DEEPSEEK_API_KEY`, `OPENAI_API_KEY`, and `BIFROST_VIRTUAL_KEY`.

## Workspace commands

```powershell
cargo test -j 1 --workspace
cargo clippy -j 1 --workspace --all-targets
powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
cargo bench -j 1 -p openagent-runtime --bench baseline
node scripts/bench/gate.mjs
cargo build -j 1 --release -p openagent-desktop
```

Use `-j 1` (or `-j 2`) on Windows machines with tight paging file limits so multiple `gpui-kit` test binaries do not exhaust virtual memory. On POSIX shells, run `sh scripts/guardrails.sh`.

## Workspace layout

| Tier | Path | Contents |
| --- | --- | --- |
| Tier 4 | `apps/desktop/` | `openagent-desktop` host shell (`openagent_desktop` library + thin `openagent` binary) |
| Tier 2 | `features/` | `workspace`, `chat`, `inspector`, `settings` (zero cross-feature dependencies) |
| Tier 3 | `crates/` | `openagent-protocol`, `openagent-theme`, `openagent-runtime` |
| Tier 1 | `plugins/` | Offline 11-category `catalog.json` and 6 gap-fill Agent Skills (`SKILL.md`) |

## Documentation

Start at [`docs/README.md`](docs/README.md) for reading paths across the full system.

- [`AGENTS.md`](AGENTS.md) covers contributor rules, guardrails, and quick routing.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) explains the four-tier DAG, complete file inventory, execution flows, and security boundaries.
- [`FEATURES.md`](FEATURES.md) catalogs implemented user-facing features and keyboard shortcuts.
- [`docs/extensions/plugins-and-openai-marketplace.md`](docs/extensions/plugins-and-openai-marketplace.md) documents unified plugins, `plugins/catalog.json`, and the `OpenAI Plugins` section (`openai/plugins`).
- [`docs/extensions/mcp.md`](docs/extensions/mcp.md) documents the stdio and Streamable HTTP MCP client.
- [`docs/extensions/skills-hooks-memory.md`](docs/extensions/skills-hooks-memory.md) documents Agent Skills discovery, dynamic `load_skill`, timed lifecycle hooks, and `AGENTS.md` memory.
- [`docs/runtime/freehand.md`](docs/runtime/freehand.md) documents the active direct host Freehand harness.
- [`docs/runtime/agent-loop.md`](docs/runtime/agent-loop.md) documents shared HTTP/SSE helpers, model discovery, `AgentEvent`, and hooks in `agent.rs`.
- [`docs/runtime/tools-and-permissions.md`](docs/runtime/tools-and-permissions.md) documents the 3 core built-in tools, extension tool routing, path containment, and permission evaluation.
- [`docs/runtime/persistence-and-security.md`](docs/runtime/persistence-and-security.md) documents `store.json`, OS keychain secrets, context compaction, and git helpers.
- [`docs/protocol-and-theme.md`](docs/protocol-and-theme.md) documents `openagent-protocol` and `openagent-theme`.
- [`docs/desktop/shell-and-wiring.md`](docs/desktop/shell-and-wiring.md) documents `OpenAgentShell`, event pumping, extensions wiring, and the command palette.
- [`docs/desktop/feature-crates.md`](docs/desktop/feature-crates.md) documents the four Tier 2 feature crates.
- [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md) documents lints, structural checks, CI, and test coverage.
- [`docs/development/observability.md`](docs/development/observability.md) documents tracing, log redaction, crash reports, and diagnostics export.
- [`docs/development/policy.md`](docs/development/policy.md) documents the workspace trust, capability, and precedence model and the pure policy resolver (not yet enforced).
- [`docs/development/benchmarks.md`](docs/development/benchmarks.md) documents the benchmark baseline harness, the variance regression gate, and the `cua-driver` desktop smoke script.
- [`docs/known-gaps.md`](docs/known-gaps.md) lists verified discrepancies, unwired features, spike outcomes, and risks.
