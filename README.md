# Open-Agent

Local-first AI agent desktop application with a TypeScript AI SDK, authenticated Bun sidecar runtime, and desktop presentation shell.

## Architecture & Desktop Migration Path Separation

- **`packages/ai` (`@openagent/ai`)**: UI-agnostic AI SDK (`Effect` internals isolated behind Promise public entry points).
- **`apps/sidecar` (`@openagent/sidecar`)**: Dedicated Bun HTTP/SSE runtime bound to `127.0.0.1:0` owning provider lifecycle, model discovery, and agent execution.
- **`apps/desktop` Legacy Frontend (`src/`, `src-tauri/` — Default through Phase 8)**: React + Astryx + Tauri v2 shell. Remains the default desktop until Phase 9 cutover; existing protections remain active.
- **`apps/desktop/native` Native Desktop (`Phase 2+` GPUI Kit Target)**: Native Rust + `gpui-kit` desktop client governed by [AGENTS.md](AGENTS.md), [apps/desktop/AGENTS.md](apps/desktop/AGENTS.md), and [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](docs/OpenAgent-GPUI-Kit-Migration-Plan.md).

## Normative Guides & Verification

All agents working on `apps/desktop/native` must read the versioned normative guides under `.agents/skills/gpui-kit-design-guides/` and `.agents/skills/gpui-kit/` plus applicable `.agents/skills/rust-*/SKILL.md` skills in full before editing code.

```powershell
bun run typecheck
bun run build:types
bun run lint
bun run check:skills
bun run check:arch
bun test
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --locked
```
