# Foundation 006 verification report

## Implementation

- `apps/sidecar/src/lifecycle-store.ts` owns the SQLite schema, transactional state and events, checkpoint validation, and approval decisions.
- `apps/sidecar/src/lifecycle-routes.ts` exposes the authenticated lifecycle API. `server.ts` opens and reconciles the database before listening.
- `agent-runtime.ts`, `agent-routes.ts`, `validation.ts`, and `sse.ts` connect existing run entry points and streams to durable records and cursors.
- `lifecycle-store.test.ts` and `lifecycle-runtime.test.ts` cover store invariants and process restart. `agent.test.ts` and `sidecar.test.ts` close Windows SQLite handles before removing temporary fixtures.
- `docs/architecture/contracts.json` inventories the public transport. `docs/architecture/ownership.json` records sidecar persistence ownership. The [coverage matrix](../../docs/006-architecture-coverage-append.md) links checks to the implementation.

## Verified

| Check | Result |
|---|---|
| Focused lifecycle suite | 9 passed. Includes cross-run, corrupt and incompatible checkpoints, terminal transition conflicts, complete approval binding, decision retries, expiry and cancellation, cursor order, cascades and recognized credential redaction. |
| Authenticated Windows sidecar subprocess | Passed. Started a stalled fixture run over HTTP, saved its checkpoint, raced approval decisions, force-terminated the process, restarted against the same database, and observed one interruption event. Retrieved checkpoint context and verified the run remained interrupted. Reconnected with the prior SSE ID, then observed a later committed draft event on the same stream. Verified unauthorized, malformed, unknown, cross-session and deleted-session cursor handling. Also verified explicit interruption and rejection of deletion during an unfinished run. |
| Relevant non-sandbox sidecar regressions | 34 passed in the targeted run. |
| AI SDK regression suite | 59 passed. |
| Windows sandbox unit and hardening regressions | 22 passed outside the Codex filesystem sandbox. Inside it, the native authorized-root walk returned access denied. |
| Sidecar typecheck and repository lint | Passed. |

## Open checks and limits

- The repository architecture CLI is a placeholder and analyzes zero files. The architecture fixture import invokes the CLI exit path before test execution. Repository-wide typecheck also reports existing architecture script errors. The architecture gate remains open.
- The broad desktop-inclusive test invocation reported UI assertion failures and then exhausted Bun memory. No desktop component was changed. This run provides no complete desktop regression result.
- Runtime testing used a real Windows Bun sidecar with a fixture model. A packaged Tauri launch, Linux or macOS file-permission verification, and performance benchmarks remain unverified.
- Arbitrary secrets in free-form conversation or drafts may lack recognizable patterns. Provider credentials stay in the vault. Tool argument and output projections are empty, and the approval fingerprint uses a separate owner-restricted key file. A party that obtains both the database and the key can test guesses.
- A sidecar process has exclusive operational ownership of its data directory. The desktop supervisor is expected to enforce the single-process topology. Multi-process failover against one data directory is outside the verified scope.
- The local bearer identifies one local decision actor. Approval dispatch consumption, automatic run resumption, automatic tool replay, and the full harness are deferred.
