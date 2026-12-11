# Contract: Conformance Review and Existing Application Boundaries

## Review Contract

- The inventory covers the complete baseline under `apps/`. Classify generated and transient files by reproducible path rules and retain the covered paths. Inspect the maintained source for generated-code findings.
- A verification claim identifies the baseline and candidate, affected workflow or rule, exact command or inspection, environment, scope, observed result, and evidence reference. A required check with missing evidence is still open.
- Each proposed code edit references a reproducible finding and the owning module. Each finding records the local skill or binding repository rule and its existing contract, plus the regression check for affected behavior.
- Evidence is review documentation using the [data model](../data-model.md). It must exclude raw provider credentials, session tokens, vault tokens, and private payloads.

## Dependency and Runtime Contracts

| Direction | Contract to preserve | Owning source |
| --- | --- | --- |
| Desktop → sidecar | JSON commands and SSE over authenticated loopback HTTP. Keep typed payloads, terminal ordering, cancellation, and explicit interrupted streams. Desktop uses its HTTP adapter and local types. | `transport/sidecar-client.ts`, `types/sidecar.ts`, sidecar `server.ts`, `validation.ts`, and route modules |
| Desktop → native shell | Typed IPC for connection details, status, restart, and approved external URLs. Keep WebView capabilities restricted. | `transport/tauri-ipc.ts`, Rust `commands.rs`, `error.rs`, and `capabilities/` |
| Native shell → sidecar | Shell-owned launch, readiness, rotating session connection data, and bounded shutdown. | Rust `supervisor.rs`, `token.rs`, and sidecar `main.ts` |
| Sidecar → SDK | Public SDK imports and typed model/provider configuration. Root remains Promise/AsyncIterable-compatible. | Sidecar `server.ts`, provider modules, and SDK `package.json` exports |
| Sidecar → Rust vault | Provider credentials stay in the native store. The sidecar accesses the authenticated vault with bounded, redacted failure handling. | Sidecar `secret-vault.ts`, Rust `vault.rs` and `keychain.rs` |
| Sidecar lifecycle consumers | Keep supported session/run IDs, lifecycle transitions, approval binding, checkpoint recovery, and replay behavior. Preserve existing visible errors and avoid duplicate effects on recovery. | Sidecar `lifecycle-routes.ts`, `lifecycle-store.ts`, and `agent-runtime.ts` |

Consume the existing [layer rules](../../010-architecture-boundaries/contracts/architecture-rules.md), [sidecar transport](../../010-architecture-boundaries/contracts/client-transport-contract.md), [current contract registry](../../../docs/architecture/contracts.json), [native IPC](../../003-desktop-sidecar-shell/contracts/tauri-ipc-and-capabilities.md), and [durable lifecycle contracts](../../006-durable-state-persistence/contracts). These sources govern the exact shapes and routes. No new API is designed.

## Matrix Evidence Map

The shared matrix links its applicable rows to the groups below. Use each row's measurable criterion and planned assertion. Existing tests are starting points. Add a targeted test when a required guarantee lacks coverage and keep missing evidence open. Named source and suite paths are relative to their indicated workspaces.

| Group | Catalog IDs | Source owner and automated evidence |
| --- | --- | --- |
| A. Layer and transport | FE01, FE06, FE15 | Desktop transport, shell commands, and sidecar server. Use root AST lint, scoped manifest and import checks, typed boundary fixtures in `apps/sidecar/test/sidecar.test.ts`, and Rust `tests/provider_vault_ipc.rs`. Reuse the existing architecture resolver/graph helpers where they cover the input. Check actual scope and specific rule assertions. |
| B. Desktop state, rendering, and accessibility | FE02, FE03, FE04, FE05, FE08, FE11, FE13, FE14, AI15 | Desktop `chat-session.ts`, transport, and affected Astryx components. Reuse `chat-session.test.tsx`, `chat-streaming.test.tsx`, `agent-run.test.tsx`, `provider-ui.test.tsx`, and `workbench-layout.test.tsx`; assert the affected public states, focus, cleanup, inert content, and layout invariants. Supplement automated accessibility checks with native review. |
| C. Provider and capability lifecycle | FE07, AI13 | Sidecar provider manager, model discovery, and plugin registry. Reuse `providers.test.ts` and `sidecar.test.ts`. Assert existing cache scope/invalidation and plugin or capability availability changes where supported. |
| D. Run and stream behavior | AI01, AI02, AI03, AI04, AI05, AI07, AI16 | Sidecar `agent-runtime.ts` and `sse.ts`, Desktop stream adapter and session. Use `apps/sidecar/test/agent.test.ts`, `sidecar.test.ts`, and Desktop stream/session fixtures for ordered, bounded, isolated runs and cleanup. Keep the ten-cycle candidate check for affected chat cancellation. |
| E. Persistence and recovery | FE10, AI06, AI12 | Sidecar lifecycle and storage. Use `lifecycle-store.test.ts` and `lifecycle-runtime.test.ts` for storage compatibility, restore, ordering, and no duplicate effects. |
| F. Approvals, sandbox, and tool output | AI08, AI10, AI14 | Sidecar lifecycle and agent/tool/sandbox modules. Use `lifecycle-store.test.ts`, `lifecycle-runtime.test.ts`, `agent.test.ts`, and `sandbox.*.test.ts` for approval denial, bounded output, and unavailable/teardown states. Use backend-specific checks when the runtime boundary is changed. |
| G. Runtime evidence and budgets | FE16, FE17 | Desktop and native shell with sidecar. Reuse Desktop performance fixture tests, Rust lifecycle tests, and the isolated sidecar harness. Execute affected native flows and applicable capture workloads per the [quickstart](../quickstart.md). |
