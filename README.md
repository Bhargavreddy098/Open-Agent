# openagent

Native desktop AI coding assistant built with Rust and GPUI Kit (`gpui-kit`), organized as a strict four-tier Cargo workspace (`plugins/` -> `features/` -> `crates/` -> `apps/`).

## Quick start

```powershell
cargo run -p openagent-desktop
```

## Configure a provider

1. **Managed backend gateway (default):** Copy `backend/.env.example` to `backend/.env`, then start Bifrost behind the gateway with:
   ```powershell
   docker compose --env-file backend/.env up --build
   ```
   Launch `openagent-desktop` — managed models sync automatically. The desktop app holds only a device session token in the OS keychain; the Bifrost endpoint and virtual key stay server-side. See [`backend/README.md`](backend/README.md) and [`docs/plans/gateway-implementation-plan.md`](docs/plans/gateway-implementation-plan.md).
2. **Optional BYOK:** Open **Settings -> Providers & Models** (`Ctrl+,`) and add a provider preset or custom endpoint. Keys are stored in the OS keychain (Windows Credential Manager, macOS Keychain, or Linux Secret Service), or in memory for the current session with a warning if no keychain is available. Optional env vars are documented in `.env.example`.

## Workspace commands

```powershell
cargo test -j 1 --workspace -- --test-threads=1
cargo clippy -j 1 --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
cargo bench -j 1 -p openagent-runtime --bench baseline
node scripts/bench/gate.mjs
cargo build -j 1 --release -p openagent-desktop
```

Use `-j 1` (or `-j 2`) on Windows machines with limited paging file space so linking multiple `gpui-kit` test binaries does not exhaust virtual memory. On POSIX shells, run `sh scripts/guardrails.sh`.

## Workspace layout

| Tier | Path | Contents |
| --- | --- | --- |
| Tier 4 | `apps/desktop/` | `openagent-desktop` host shell (`openagent_desktop` lib + `openagent` binary) |
| Tier 2 | `features/` | `workspace`, `chat`, `inspector`, `settings` (zero cross-feature dependencies) |
| Tier 3 | `crates/` | `openagent-protocol`, `openagent-theme`, `openagent-sandbox-windows`, `openagent-runtime` |
| Tier 1 | `plugins/` | Offline 11-category `catalog.json` and bundled Agent Skills (`SKILL.md`) |

## Documentation

- Start at [`docs/README.md`](docs/README.md) for ordered reading paths and ownership.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) — four-tier DAG, module layout, and execution flow.
- [`FEATURES.md`](FEATURES.md) — implemented user-facing features and keyboard shortcuts.
- [`AGENTS.md`](AGENTS.md) — contributor and coding-agent rules and quick routing.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — development workflow and PR checklist.
- [`SECURITY.md`](SECURITY.md) — security boundaries, secret hygiene, and reporting.
- [`docs/known-gaps.md`](docs/known-gaps.md) — open discrepancies, remaining spike, and unverified surfaces.
