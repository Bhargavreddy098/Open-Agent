# openagent (Rust and GPUI Desktop)

Native desktop AI coding assistant built with Rust and GPUI Kit (`gpui-kit`), organized using a four-tier layout (`plugins/` -> `features/` -> `crates/` -> `apps/`) modeled on OpenCode's progressive-disclosure structure.

## Quick start

```powershell
cd d:\craft\claude-code-desktop
cargo run -p openagent-desktop
```

## Configure a provider

1. Launch the app with `cargo run -p openagent-desktop`.
2. Open **Settings -> Providers & Models** (`Ctrl+,`).
3. Choose a preset (`Preset: OpenRouter (DeepSeek)` or `Preset: Bifrost Local`) or enter a Name, Base URL, and API Key. On Windows, keys are encrypted via DPAPI into `%APPDATA%\openagent\provider-secrets.json`.
4. Click **Save & Fetch Models** and pick a default model.

Optional environment variable fallbacks live in `.env.example`: `OPENROUTER_API_KEY`, `DEEPSEEK_API_KEY`, `OPENAI_API_KEY`, and `BIFROST_VIRTUAL_KEY`.

## Workspace commands

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets
powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
cargo build --release -p openagent-desktop
```

On POSIX shells, run `sh scripts/guardrails.sh`.

## Workspace layout

| Tier | Path | Contents |
| --- | --- | --- |
| Tier 4 | `apps/desktop/` | `openagent-desktop` host shell (`openagent_desktop` library + thin `openagent` binary) |
| Tier 2 | `features/` | `workspace`, `chat`, `inspector`, `settings` (zero cross-feature dependencies) |
| Tier 3 | `crates/` | `openagent-protocol`, `openagent-theme`, `openagent-runtime` (includes `agent.rs` and `freehand.rs`) |
| Tier 1 | `plugins/` | No-recompile extension contract docs (skills, MCP stdio servers, lifecycle hooks) |

## Documentation

Start at [`docs/README.md`](docs/README.md) for reading paths across the full system.

- [`AGENTS.md`](AGENTS.md) covers contributor rules, guardrails, and quick routing.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) explains the four-tier DAG, complete file inventory, execution flows, and security boundaries.
- [`FEATURES.md`](FEATURES.md) catalogs implemented user-facing features and keyboard shortcuts.
- [`docs/runtime/agent-loop.md`](docs/runtime/agent-loop.md) documents the active SSE streaming agent loop, guardrails, and inline subagents.
- [`docs/runtime/freehand.md`](docs/runtime/freehand.md) documents the direct host FREEHAND harness (`HostShellExecutor`, editable `transcript.json`, and budgets).
- [`docs/runtime/tools-and-permissions.md`](docs/runtime/tools-and-permissions.md) documents the 12 built-in tools, path containment, and permission engine.
- [`docs/runtime/persistence-and-security.md`](docs/runtime/persistence-and-security.md) documents `store.json`, DPAPI secrets, context compaction, and git helpers.
- [`docs/extensions/mcp.md`](docs/extensions/mcp.md) documents the pooled stdio MCP client.
- [`docs/extensions/skills-hooks-memory.md`](docs/extensions/skills-hooks-memory.md) documents `SKILL.md` discovery, lifecycle hooks, and `AGENTS.md` memory.
- [`docs/protocol-and-theme.md`](docs/protocol-and-theme.md) documents `openagent-protocol` and `openagent-theme`.
- [`docs/desktop/shell-and-wiring.md`](docs/desktop/shell-and-wiring.md) documents `OpenAgentShell`, event pumping, and the command palette.
- [`docs/desktop/feature-crates.md`](docs/desktop/feature-crates.md) documents the four Tier 2 feature crates.
- [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md) documents lints, structural checks, and all 37 tests.
- [`docs/known-gaps.md`](docs/known-gaps.md) lists verified discrepancies, unwired features, and risks.
