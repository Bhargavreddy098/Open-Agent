# Contributing to openagent

Thank you for contributing to `openagent`, a native Rust and GPUI Kit desktop coding assistant.

## Prerequisites

- Rust stable toolchain (Edition `2024`, MSRV `1.85`) with `clippy` and `rustfmt` (`rust-toolchain.toml`).
- Node.js 18+ (or Bun) for running `scripts/guardrails/` and the `mcp` / `freehand` MCP tests.
- On Windows, pass `-j 1` (or `-j 2`) to Cargo test/clippy commands to avoid exhausting the paging file while linking multiple `gpui-kit` binaries.

## Development Workflow

```powershell
# Launch the desktop app
cargo run -p openagent-desktop

# Check formatting, lints, tests, and structural guardrails
cargo fmt --all -- --check
cargo clippy -j 1 --workspace --all-targets -- -D warnings
cargo test -j 1 --workspace -- --test-threads=1
powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
```

On POSIX shells, run `sh scripts/guardrails.sh`.

## Branch and Commit Style

- Keep branches short and descriptive (hyphen-separated, e.g. `fix-model-picker-docs`).
- Use conventional commit titles: `type(scope): summary` (`feat`, `fix`, `docs`, `refactor`, `test`, `chore`).
- Keep each change focused on one logical unit. Do not mix unrelated rewrites with bug fixes.

## Before Opening a Pull Request

1. Follow the architectural rules in [`AGENTS.md`](AGENTS.md) (strict downward crate DAG, zero cross-feature dependencies, no direct I/O in `features/`, `unsafe` confined to `crates/openagent-sandbox-windows`).
2. Keep `openagent-theme` as the single source of color, typography, and motion tokens.
3. Update affected docs and [`docs/known-gaps.md`](docs/known-gaps.md) in the same change when behavior, paths, or limits change. Update [`scripts/guardrails/doc-symbols.json`](scripts/guardrails/doc-symbols.json) if a documented symbol moves.
4. For UI changes, verify the affected views in both light and dark themes with `cargo run -p openagent-desktop`.
5. Never commit API keys, tokens, `.env` files, or local screenshot/test dumps.

## Where Things Live

- [`ARCHITECTURE.md`](ARCHITECTURE.md) — four-tier workspace DAG and module layout.
- [`docs/README.md`](docs/README.md) — reading paths and documentation ownership.
- [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md) — lint config, all 7 guardrail checks, and CI gates.
