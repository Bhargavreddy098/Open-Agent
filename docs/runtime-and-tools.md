# Runtime and tools documentation (moved)

This page was split into focused documents matching the modules in `crates/openagent-runtime/`:

- [`runtime/agent-loop.md`](runtime/agent-loop.md) covers `agent.rs` (shared HTTP/SSE helpers, model discovery, `AgentEvent`, and timed hooks).
- [`runtime/freehand.md`](runtime/freehand.md) covers `freehand.rs` (active direct host harness, editable JSON transcript, extensions, and budgets).
- [`runtime/tools-and-permissions.md`](runtime/tools-and-permissions.md) covers `tools.rs` (3 core built-in tools, dynamic MCP and `load_skill` definitions, path containment, and permissions).
- [`runtime/persistence-and-security.md`](runtime/persistence-and-security.md) covers `store.rs`, `secrets.rs`, `context.rs`, and `git.rs`.

See [`README.md`](README.md) for the full documentation map.
