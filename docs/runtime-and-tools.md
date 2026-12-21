# Runtime and tools documentation (moved)

This page was split into focused documents matching the modules in `crates/openagent-runtime/`:

- [`runtime/agent-loop.md`](runtime/agent-loop.md) covers `agent.rs` (streaming loop, retries, guardrails, inline subagents, hooks).
- [`runtime/freehand.md`](runtime/freehand.md) covers `freehand.rs` (single-tool container harness and editable JSON transcript).
- [`runtime/tools-and-permissions.md`](runtime/tools-and-permissions.md) covers `tools.rs` (12 built-in tools, path containment, permissions).
- [`runtime/persistence-and-security.md`](runtime/persistence-and-security.md) covers `store.rs`, `secrets.rs`, `context.rs`, and `git.rs`.

See [`README.md`](README.md) for the full documentation map.
