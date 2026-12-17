# Open-Agent

Local-first AI agent desktop application with a TypeScript AI SDK, authenticated Bun sidecar runtime, and a native GPUI Kit desktop client.

## Architecture

- **`packages/ai` (`@openagent/ai`)**: UI-agnostic AI SDK (`Effect` internals isolated behind Promise public entry points).
- **`apps/sidecar` (`@openagent/sidecar`)**: Dedicated Bun HTTP/SSE runtime bound to `127.0.0.1:0` owning provider lifecycle, model discovery, and agent execution.
- **`apps/desktop/native` (Desktop — sole desktop since Phase 9)**: Native Rust + `gpui-kit` client. Owns the loopback vault bridge, supervised sidecar lifecycle, OS keychain access, and the `https:`-only external URL opener. Governed by [AGENTS.md](AGENTS.md), [apps/desktop/AGENTS.md](apps/desktop/AGENTS.md), and [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](docs/OpenAgent-GPUI-Kit-Migration-Plan.md).

The annotated folder tree for the backend, the desktop frontend, the SDK, and the rules for where new code goes lives in [docs/architecture/folder-structure.md](docs/architecture/folder-structure.md).

The legacy React/Vite/Astryx/Tauri desktop stack was removed in Phase 9; its specifications remain under `specs/` and `apps/desktop/specs/` as historical records only.

## Normative Guides & Verification

All agents working on `apps/desktop/native` must read the versioned normative guides under `.agents/skills/gpui-kit-design-guides/` and `.agents/skills/gpui-kit/` plus applicable `.agents/skills/rust-*/SKILL.md` skills in full before editing code.

```powershell
bun run typecheck
bun run build:types
bun run lint
bun run check:skills
bun run check:arch
bun test
cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check
cargo check --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets
cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/native/Cargo.toml --locked
bun run desktop:package
```

Windows release packaging writes `dist/native-windows/` (`openagent-native.exe`, `sidecar/main.js`, `LAUNCH.txt`).
