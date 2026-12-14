# P · Worker contract

FR-001–003, NFR-001–003. See [D1–D2](../research.md) and [lifecycle](../data-model.md).

## Public boundary

The sidecar module index exports validated FreehandWorkerConfig, startWorker(config, dependencies, signal), lifecycle errors and a handle exposing readiness on successful return, session operations, a closed outcome promise and idempotent stop(). The harness owns all handles. External callers receive neither raw pipes nor bearer values. Setup failures reject after cleanup. Failures carry category, generation and elapsed milliseconds only.

## Acquisition and startup

1. At harness startup scan only known home records beneath the trusted data root. Require an exclusive OS-backed file lease for each mutation. Use a Windows helper holding an exclusive file handle until control-pipe EOF. Store recovery JSON separately via atomic replacement. A live lease denies takeover. Reconcile dead owners only after checking generation, birth times, distro, boot ID and child identities. Unknown versions, malformed records, mismatched live PIDs or incomplete cleanup block reuse. Test contention and PID reuse.
2. Verify canonical paths, file identity and trusted installation manifest for Windows system launchers, WSL distro, interpreter, bootstrap, relay, venv entry and pinned package source. Reject ambiguous paths, untrusted writable ancestors and unexpected link targets. No runtime PATH search. Require a non-root WSL worker identity. Provision a private Windows sidecar root with restrictive verified ACL and corresponding Linux-native sidecar data directory with mode 0700 and files 0600. Reject unsafe ownership, links, personal profiles, saved auth, custom settings or MCP configuration. Use a fresh isolated HOME and separate empty fixture cwd outside FREEHAND_HOME.
3. Launch the verified absolute interpreter in isolated mode with `integrations/freehand/worker.py`, shell false, windowsHide true, dedicated stdin/stdout/stderr and absolute wsl.exe --exec with explicit distro and user. Allow only required Windows system paths and generated temp paths. Clear WSLENV, proxy, user Python, provider, BIFROST_*, DOCKER_* and management settings. Reconstruct HOME, FREEHAND_HOME, LANG=C.UTF-8 and PATH beginning /usr/bin:/bin before approved directories. Establish a dedicated process group. Record verified child identities before initialization.
4. Set OPENAGENT_BRIDGE_MODE=1 in both modes. Consume one length-prefixed private startup record (maximum 4 KiB) before ACP traffic. Install the guards below before invoking the pinned Freehand ACP entry in the same interpreter. Never exec a second unguarded CLI. Immediately [initialize](acp.md). A single 15 s deadline covers lease, any relay and handshake. Fail on missing guards, identity mismatch or early EOF. No prompts before readiness. Only the supervised host may choose the mode. Clear inherited OPENAGENT_BRIDGE_MODE and set it explicitly.

## InstallationManifest v1

The trusted host release process provisions a read-only, ACL-protected manifest outside the checkout and worker profile. Pin its SHA-256 in independently reviewed host configuration. Only a reviewed release update may replace that pin. Never learn expected hashes from the installation being checked. Tests use an independently pinned fixture manifest. Reject missing, duplicate or unknown fields.

| JSON field | Required value |
| --- | --- |
| schemaVersion, upstreamCommit, freehandVersion | Integer 1, exact string `67a968330f376e5b3791e2778caf27cd908c5781`, exact string `0.1.5` |
| workerSha256, requirementsSha256 | SHA-256 of exact bytes of integrations/freehand/worker.py and integrations/freehand/requirements.lock.txt |
| executables | Closed role map for wsl, taskkill, lease interpreter, Linux interpreter and Freehand entry. Each value contains canonical absolute path and sha256. |
| files | Canonical path to SHA-256 map covering lease helper, imported pinned source and installed dependency files. Require the relay helper for bridge launches only. |

All digests use 64 lowercase hexadecimal digits. Before acquiring execution authority verify the manifest pin, resolved file identities, ownership, hashes, package metadata, source revision and complete dependency inventory against the lock. Reject substitutions at the same path, extra importable code, missing files or drift. Bind checks to immutable installation roots and recheck identities at launch. Repeat for every generation. A mismatch prevents executing the affected component.

## Startup modes and containment

- Required boolean `handshakeOnly=true` (P and A) starts no relay, supplies no endpoint, run or grant and denies every provider call. Permit initialization and local session/new and session/load for this mode only within its own clean profile. Reject session/prompt before dispatch. Saved routing must be absent or disabled. A uses a scripted peer for prompt behavior.
- `handshakeOnly=false` requires the host-owned text fixture and a live [relay](bridge.md). Derive the sole permitted api_base from that relay's verified ready record. Set provider openai-chat, the pinned model and api_key_env OPENAGENT_WORKER_GRANT. Only this temporary grant enters the worker via the private startup record and process-local environment. Never put credentials in argv or files. Deny arbitrary mock URLs even on loopback. Reject absent mode, inconsistent configuration and fallback to an unguarded entry.
- In both modes worker.py must replace the pinned Agent.tool_bash with an immediate TOOL_DISABLED failure before ACP dispatch. Never call the original method or subprocess.Popen. Refuse startup if the expected hook is absent or incompatible. At session creation, reload and every provider send enforce the selected mode and exact destination. Deny changed api_base, accounts, proxies, redirects, alternate provider routes and custom request overrides. Keep MCP disabled. This guard does not authorize general tool use.
- Negative test the installed guards inside the pinned interpreter via a fixture-only self-check before ACP, outside the ACP command surface. Attempt the actual guarded Bash method with a harmless marker and an alternate local canary URL through the provider path. Require explicit denials, zero Popen calls during the probe, no marker and zero canary connections. Also reject a tampered saved route and missing mode. No external network or model-generated tool invocation is needed.

## Shutdown

Revoke first, abort upstream, reject outstanding work and close worker stdin. Allow 2 s for orderly exit. For survivors revalidate identities, terminate the owned Linux process groups including relay children and force the Windows trees with absolute taskkill.exe /PID <pid> /T /F where still alive. Verify both sides within another 3 s, including after launcher death. Never terminate an entire distro. Close descriptors, listeners and timers in finally. Release the lease last. Preserve blocked records and report cleanup failure on uncertainty.

Use a 64 KiB byte ring for stderr. Retain only allowlisted diagnostic categories, timestamps and counts. Discard raw text including split, oversized and unterminated lines. Never include prompt content, raw arguments or child error strings. Distinguish unsafe installation, unsafe home, ownership conflict, timeout, bad handshake, crash, relay loss and cleanup failure.
