# Phase 0 · Freehand 014 decisions

These decisions follow inspection of the [pinned installation](../../integrations/freehand/README.md), upstream sources and the current sidecar. They are design evidence only. No upstream patch or dependency upgrade is required by the design.

## D1 · Contain the worker before prompting

**Decision** — Keep composition inside an opt-in sidecar test harness. Only a harness-owned loopback mock with fixed text responses may drive the real worker. Exercise tool deltas against an inert stream consumer. The real-worker fixture must reject unexpected tool deltas before forwarding. Keep the production entry point disconnected. Require host composition to own the destination and integrations/freehand/worker.py to install fail-closed tool_bash and api_base guards under OPENAGENT_BRIDGE_MODE=1. Probe the guarded methods directly with process and network sentinels.

**Rationale** — [agent.py](../../third_party/freehand/src/freehand/runtime/agent.py) executes Bash inside Freehand. Merely omitting an OpenAgent tool adapter does not disable it. The [integration policy](../../integrations/freehand/POLICY.md) favors wrappers.

**Alternatives** — Prompt instructions cannot enforce isolation. Enabling live inference or patching execution now would pull later sandbox work into 014.

## D2 · Trust startup and recover ownership

**Decision** — Resolve a trusted installation manifest before isolating HOME. Launch the absolute WSL executable with direct arguments. Use an isolated Python bootstrap to clear inherited settings, receive a grant privately only for bridge mode and invoke pinned ACP in-process. A second exec would discard the guards. Use handshakeOnly without a relay for P and A. Keep a live exclusive home lease plus a private versioned identity record for crash recovery.

**Rationale** — The [verifier](../../integrations/freehand/scripts/verify-freehand-env.sh) locates the venv relative to the original home. [cli.py](../../third_party/freehand/src/freehand/cli.py) accepts global overrides before acp. [auth.py](../../third_party/freehand/src/freehand/runtime/auth.py) and [providers.py](../../third_party/freehand/src/freehand/runtime/providers.py) can consult saved credentials. Restrict the worker to a clean profile.

**Alternatives** — Searching PATH permits substitution. Passing a credential through env assignments in command arguments exposes it. A PID alone cannot establish ownership after reuse. A Windows process kill alone cannot prove WSL cleanup.

## D3 · Keep session order independent of replies

**Decision** — Route notifications before sending load, validate persisted configuration under the lease and reject stale endpoints. Quarantine a cancelled session until the original reply or retire its worker. Bind one active inference run to each worker. Use separate workers for overlapping real runs.

**Rationale** — [acp.py](../../third_party/freehand/src/freehand/acp.py) applies overrides only on new, replays before load returns, identifies updates by session alone and limits open sessions to 64. Its writer tolerates five seconds of stall. [Upstream tests](../../third_party/freehand/tests/test_acp.py) cover replay, concurrency and interruption. Inference traffic has no trusted ACP request ID.

**Alternatives** — Waiting for the load reply loses history. Guessing association from the latest prompt can charge or abort the wrong run. Multiplexing remains supported by the ACP client independently of bridge composition.

## D4 · Preserve session authority across NAT

**Decision** — Use a worker-scoped bearer derived from the host session secret and a fresh nonce. Validate it alongside the independent Rust-issued session secret on the private listener. Only the host relay adapter injects X-OpenAgent-Session. A derived grant alone cannot satisfy Constitution §227. Forward through a supervised WSL loopback relay using framed pipes. Require the host session secret at composition, synthetic in tests.

**Rationale** — [main.ts](../../apps/sidecar/src/main.ts) requires the shell-issued token. The worker must never receive management authority. A session-bound grant allows revocation without sharing that token. [providers.py](../../third_party/freehand/src/freehand/runtime/providers.py) appends /chat/completions to api_base, so the relay advertises a bare origin.

**Alternatives** — Shared routes expand authority. Wildcard binding exposes traffic outside loopback. Unframed piping cannot independently convey cancellation while a response streams.

## D5 · Resolve every admitted call and reserve before forwarding

**Decision** — Share only the trusted URL validation from [model-resolver.ts](../../apps/sidecar/src/model-resolver.ts). Inject the bound [connection service](../../apps/sidecar/src/gateway/connection-service.ts) resolver. Freeze a verified ModelPricingAndLimitsSnapshot per run. Deny unknown prices. Enforce complete SSE termination and reconcile final usage once.

**Rationale** — The resolver rechecks connection state after vault access. Freehand can retry a POST, change stream options and accept a finish reason before the end marker. Usage-only frames may follow the final choice. The pinned [agent retry loop](../../third_party/freehand/src/freehand/runtime/agent.py) can continue connection retries or sleep through Retry-After. Enforce the host-side turn threshold in the [bridge contract](contracts/bridge.md#admission-cancellation-and-terminal-failures) and immediately abort terminal failures independent of worker backoff. Preserve those frames and withhold successful termination until validated.

**Alternatives** — gatewayConfig reads a global key. Caching resolved secrets breaks rotation. Post-hoc charging cannot protect concurrent admissions. Approximate character counts cannot guarantee a cost ceiling. Conservative reservations can deny otherwise affordable requests, which is preferable to exceeding a hard limit.
