# 014 data model

Runtime parsers own canonical types. Derive TypeScript results from validated input. No new database, transcript copy or global registry. Scope maps to one harness instance.

## Canonical field dictionary

Each fully qualified name is normative. Brackets identify each child record. [Worker](contracts/worker.md), [ACP](contracts/acp.md) and [bridge](contracts/bridge.md) define the nested value schemas and bounds.

| Entity | Exact fields | Owner and invariants |
| --- | --- | --- |
| WorkerConfig | `WorkerConfig.manifest`, `WorkerConfig.distro`, `WorkerConfig.user`, `WorkerConfig.dataRoot`, `WorkerConfig.homeId`, `WorkerConfig.cwd`, `WorkerConfig.connectionId`, `WorkerConfig.pinnedModel`, `WorkerConfig.timeouts`, `WorkerConfig.handshakeOnly` | Supervisor validates InstallationManifest v1 and mode per worker contract. Require trusted absolute roots, nonempty identifiers and positive deadlines within contract bounds. Reject profile, workspace and symlink escapes. Memory only. |
| Lease | `Lease.schemaVersion`, `Lease.homeId`, `Lease.generation`, `Lease.owner.pid`, `Lease.owner.birthTime`, `Lease.children[].platform`, `Lease.children[].pid`, `Lease.children[].birthTime`, `Lease.children[].wslBootId`, `Lease.children[].processGroup` | Supervisor atomically persists version 1 recovery metadata only. One exclusive lease per canonical home. Random generation, positive PIDs and verified creation times. Require boot ID and group for Linux children. Refuse ambiguous recovery. |
| Worker | `Worker.generation`, `Worker.state`, `Worker.handles`, `Worker.stderrRing`, `Worker.outcome` | Supervisor owns one client and optional relay and grant per generation. Keep handles private and ring bounded and redacted. Outcome absent until terminal. |
| Session | `Session.generation`, `Session.sessionId`, `Session.cwd`, `Session.phase`, `Session.currentPromptId`, `Session.replayEpoch`, `Session.deliveryOrdinal` | ACP client keys by generation and validated sessionId. At most 64 sessions. Existing canonical cwd. Prompt ID present while prompting or draining. Increment epoch on load and ordinal per delivery. Freehand owns history. |
| Request | `Request.generation`, `Request.id`, `Request.method`, `Request.sessionId`, `Request.deadline`, `Request.completion` | Client keys by generation and increasing positive safe integer id starting at 1. At most 64 pending. Use declared methods and deadlines. Omit sessionId when unknown. Settle once, retain only drain correlation. |
| Update | `Update.sessionKey`, `Update.epoch`, `Update.ordinal`, `Update.sessionUpdate`, `Update.content`, `Update.toolCallId`, `Update.snapshot` | Client orders by session and replay epoch. Apply ACP discriminated variants, typed content and tool identity with replacement snapshots where applicable. Never execute or log content. |
| Grant | `Grant.generation`, `Grant.nonce`, `Grant.connectionId`, `Grant.pinnedModel`, `Grant.hostSessionBinding`, `Grant.expiresAt`, `Grant.activeRunId` | Bridge holds one active grant per worker and at most one per run. Use verified scope, random nonce, session binding and expiry per bridge contract. Require active run for forwarding. No raw session secret in grant state. |
| RunLedger | `RunLedger.runId`, `RunLedger.snapshot.pricingVersion`, `RunLedger.snapshot.providerId`, `RunLedger.snapshot.pinnedModel`, `RunLedger.snapshot.contextWindow`, `RunLedger.snapshot.maxOutputTokens`, `RunLedger.snapshot.inputRate`, `RunLedger.snapshot.outputRate`, `RunLedger.ceilings.requests`, `RunLedger.ceilings.tokens`, `RunLedger.ceilings.cost`, `RunLedger.spent`, `RunLedger.reserved`, `RunLedger.attemptSequence`, `RunLedger.status` | Bridge owns immutable ModelPricingAndLimitsSnapshot and positive ceilings per bridge contract. Track nonnegative spent and reserved amounts by dimension and increasing attempt sequence. Preserve on reload, rotation and replacement. Sidecar restart ends the run. |
| Attempt | `Attempt.runId`, `Attempt.attemptNumber`, `Attempt.reservation`, `Attempt.abortController`, `Attempt.finalUsage`, `Attempt.status` | Bridge keys by runId and increasing attemptNumber. Reserve before dispatch. Count each POST and finalize once. AbortController is local to each attempt. Usage optional until verified, detail counts remain subsets. |

## Transitions

| Owner | Legal transitions and effects |
| --- | --- |
| Supervisor | idle → acquiring → starting → initializing → ready. Stop or fault from any owned phase → stopping → stopped or failed. Acquisition denial fails without touching the other owner. Cleanup uncertainty retains recovery evidence. Restart creates a fresh generation. |
| Session | new or loading → idle on success. Idle → loading or prompting. Prompting → idle on terminal reply, or draining on abort. Draining → idle only on matching terminal reply. Timeout while draining or ambiguous open/load failure retires the connection. Disconnect closes all sessions. |
| Request | allocated → pending → resolved, rejected, cancelled or timed out. Pre-abort goes directly to cancelled. Disconnect rejects pending requests. Remove timer and listener on every terminal transition. |
| Grant | issued → active on verified readiness → revoked on expiry, disconnection, teardown or loss of authorization. A revoked grant cannot reactivate. |
| RunLedger | open → exhausted on limit, uncertain on unverified spend, or closed on run end. All three deny admissions. In-flight settlement remains permitted. No reset on retry. |
| Attempt | reserved → dispatched → streaming → reconciled. Pre-dispatch rejection releases reservation. Post-dispatch interruption without reliable accounting retains the reservation and marks uncertainty. |

Use pure discriminated unions with transition functions returning next state and effects. Duplicate stop, abort and late terminal notifications are idempotent. Unknown replies are counted and discarded. Other illegal commands return a typed state conflict without mutation. Effects execute under the owning instance, with injectable clock, entropy, child control, lease storage, credential lookup and fetch. See [worker](contracts/worker.md), [ACP](contracts/acp.md) and [bridge](contracts/bridge.md).
