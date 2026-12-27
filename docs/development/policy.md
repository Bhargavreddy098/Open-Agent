# Workspace policy: trust, capabilities, precedence, and instructions

Reference and explanation for the Phase 0 foundational policy contracts, the Phase 1.1 pure policy resolver, and the enforcement wiring described in [`../refactor-plan.md`](../plans/refactor-plan.md). The protocol types live in [`crates/openagent-protocol/src/policy/`](../../crates/openagent-protocol/src/policy/); the pure resolver lives in [`crates/openagent-runtime/src/permission/policy/`](../../crates/openagent-runtime/src/permission/policy/).

Enforcement is wired: `run_freehand_turn` in [`crates/openagent-runtime/src/session/freehand/`](../../crates/openagent-runtime/src/session/freehand/) builds a `PolicyRequest` per run and calls `resolve_tool_permission` for every bash, subagent bash, and MCP tool decision. Rule precedence, session grants, mode defaults, default ask, MCP plugin policies, and protected-root hard deny are live. The trust ceiling and sandbox demand are staged placeholders (see [Runtime enforcement wiring](#runtime-enforcement-wiring)). The legacy matchers `evaluate_permission` and `evaluate_mcp_permission` in [`../runtime/tools-and-permissions.md`](../runtime/tools-and-permissions.md) stay exported as the legacy grammar the resolver mirrors.

## Layering

The refactor plan removes the trust/sandbox cycle by splitting three responsibilities:

| Layer | Responsibility | Knows about trust or settings? | Current state |
| --- | --- | --- | --- |
| `TrustStore` | Reads and writes persisted workspace trust records | Trust only; knows nothing about sandboxes | Implemented as the IO-free `openagent-runtime::trust` helpers over `PersistedData::workspace_trust`; the desktop shell resolves the active workspace's record into `FreehandTurnConfig::workspace_trust` |
| Pure resolver | Maps trust, user settings, session grants, permission mode, and capability probe results to `EffectivePolicy` and a `PolicyDecision` | Yes, as explicit inputs | Implemented in `openagent-runtime::policy`; no IO, globals, or clock reads; called by `run_freehand_turn` for every tool decision |
| `SandboxBackend` | Enforces `EffectivePolicy` on processes and files | No; consumes only `EffectivePolicy` | Deferred to Phase 2 |
| `WorkspaceFs` | Handle-relative filesystem operations rooted at one validated workspace directory | No | Implemented in `openagent-runtime::workspace_fs` on `cap-std`; consumed by the inspector editor read/write callbacks and the workspace file listing, not yet by Freehand tools (which act through `bash`) |
| `instructions` | Trusted `InstructionBundle` assembly, persistence, transcript v2 helpers, request compilation | No | Implemented in `openagent-runtime::instructions`; Freehand writes transcript v2, persists `instruction-bundle.json`, and compiles requests from the bundle |

Active runs are intended to pin a `PolicyGeneration`. A change to the effective policy produces a new generation so runs can be cancelled at the next boundary; pinning, cancellation, write leases, and recovery transaction identifiers belong to the phases that consume them.

## Types in `openagent_protocol::policy`

### Workspace roots and trust

- **`WorkspaceRoot`**: a validated, absolute, UTF-8 directory path stored in normalized component form. `WorkspaceRoot::new` rejects relative paths, rejects `..` components instead of resolving them, requires at least one normal component below the filesystem root (so bare `/` or `C:\` is rejected), and removes `.` components. It serializes as a transparent string and deserialization re-runs validation.
- **`TrustLevel`**: `Untrusted` (default) or `Trusted`.
- **`WorkspaceTrust`**: the single authority for the trust ceiling. It is an internally tagged enum (`level`): `Untrusted` has no payload, and `Trusted` records `grantedAtMs` and an optional `note`. Constructors are `WorkspaceTrust::untrusted`, `WorkspaceTrust::trusted`, and `WorkspaceTrust::trusted_with_note`; `level` and `is_trusted` expose the ceiling. It carries no sandbox knowledge.

### Capability probe result

- **`SandboxBackendKind`**: `Unsupported` (default, fail closed), `HostProcess` (path containment on the host, no OS sandbox), or `OsSandbox` (an admitted OS sandbox backend).
- **`SandboxCapability`**: `FsReadConfinement`, `FsWriteConfinement`, `ProcessIsolation`, `NetworkControl`, `EnvControl`.
- **`CapabilitySet`**: `backend` plus a `BTreeSet` of capabilities. `CapabilitySet::unavailable`, `CapabilitySet::host_process`, and `CapabilitySet::os_sandbox` build the three shapes. `mandatory_sandbox_available` is true only for `OsSandbox`; host-process execution is never treated as a mandatory sandbox. `supports` checks an individual capability.

### Effective policy value types

- **`NetworkPolicy`**: `Deny` (default), `AllowDomains(BTreeSet<String>)`, or `AllowAll`. It is adjacently tagged in JSON (`kind` and `domains`). `is_denied` reports whether all network access is denied, and `permits_host` matches allowlisted hosts ASCII case-insensitively; an empty allowlist permits no host.
- **`EnvPolicy`**: a transparent allowlist of environment variable names only; values are never stored. `EnvPolicy::new` builds the set, `empty` permits nothing, `allows` compares names case-insensitively on Windows and exactly elsewhere, and `names` and `is_empty` expose the set.
- **`PolicyGeneration`**: a transparent `u64` generation with `PolicyGeneration::initial` equal to `PolicyGeneration::INITIAL` (`1`), a saturating `next`, and `Display` formatting.
- **`HostExecution`**: `Forbidden` (default) or `Allowed`, with `is_allowed`.
- **`SandboxRequirement`**: `Required` (default) or `NotRequired`, with `is_required`.
- **`EffectivePolicy`**: the policy consumed by sandbox backends and process services. Its fields match the refactor plan: `generation`, `fs_read_roots`, `fs_write_roots`, `network`, `env`, `host_execution`, and `sandbox_required`. `has_same_content` compares every field except `generation`, and `with_generation` replaces the generation.

### Instruction provenance and bundles

- **`ContentOrigin`**: tagged by `kind` with variants `User`, `AgentTool { runId, toolCallId }`, `Subagent { runId }`, `External`, `Git`, `McpResource { serverId, uri }`, and `FileContent { path }`. `is_trusted_authority` is true only for `User`; `label` returns the variant label without payload, and `canonical_label` includes identity payloads for deterministic hashing and diagnostics.
- **`WorkspaceInstructions`**: immutable instruction text with its `TrustLevel` and `ContentOrigin` (fields are private; read them with `content`, `trust`, and `origin`). `is_trusted_authority` reflects the trust level, and `trust_label` returns `"trusted workspace instructions"` or `"untrusted workspace guidance"` for wrapping at request time.
- **`PinnedSkill`**: a skill `name` and pinned SHA-256 `content_hash`.
- **`InstructionBundle`**: immutable bundle with private `bundle_id`, `version`, `content_hash`, `system_prompt`, `global_memory`, `workspace_instructions`, `pinned_skills`, and `policy_summary`. `InstructionBundle::new` sorts pinned skills by name and hash so input order does not affect the digest, keeps workspace instruction order because it is semantically meaningful, and computes a deterministic SHA-256 hex `content_hash` over every field, including trust levels, origins, and order. Accessors expose each field. It serializes as camelCase JSON; deserialization recomputes the hash and rejects content that does not match `content_hash`, so tampered or stale bundles fail closed.

## Pure resolver API in `openagent_runtime::policy`

### Inputs

- **`PolicyRequest`**: the complete pure input: `trust`, `user_settings`, `session_grants`, `permission_mode`, `sandbox_capabilities`, `now_ms`, `workspace_root`, `protected_roots`, and `previous_policy`. `PolicyRequest::new(trust, permission_mode, sandbox_capabilities)` starts with default settings, no grants, no roots, `now_ms` of zero, and no previous policy; callers fill the remaining fields.
- **`UserPolicySettings`**: `deny_rules`, `allow_rules`, `network`, and `env_allowlist`. The default denies network access and allows no environment variables.
- **`PolicyAction`**: the concrete action evaluated: `tool_name`, `target`, `kind`, `sandbox`, `paths` checked against protected roots, and optional `run_id` and `tool_call_id` matched against grant scopes. `PolicyAction::new(tool_name, target, kind, sandbox)` leaves paths and run identifiers empty.
- **`ActionKind`**: `Read`, `Write`, `Execute`, or `Network`, used only for permission mode defaults.
- **`SandboxDemand`**: `HostOnly` (must run on the host), `HostOrSandbox` (runs in a sandbox when one is required), or `SandboxOnly` (must run in an admitted sandbox).
- **`GrantScope`** and **`SessionGrant`**: a grant pairs a rule with `GrantScope::Run { run_id }` or `GrantScope::ToolCall { run_id, tool_call_id }`, `issued_at_ms`, and optional exclusive `expires_at_ms`. `SessionGrant::is_active` is true when `now_ms >= issued_at_ms` and `expires_at_ms` is absent or `now_ms < expires_at_ms`; grants issued in the future and expired grants are ignored. `scope_matches` and `applies_to` check scope and rule so expired or out-of-scope grants fall through to lower precedence levels.

### Rule grammar

Rules are trimmed; an empty rule never matches. `*` matches everything. A bare tool name matches the action's `tool_name`; `run_command` is accepted as a legacy alias for `bash` (only when the action's tool is `bash`). A rule with `tool:target` requires a matching tool pattern (`*`, exact tool name, or the legacy alias) and matches the target either exactly or, for a trailing `*`, as a prefix after trimming leading whitespace from the action target.

### Entry points

- **`resolve_policy(&PolicyRequest) -> EffectivePolicy`**: resolves the effective policy only.
- **`resolve_tool_permission(&PolicyRequest, &PolicyAction) -> PolicyDecision`**: resolves the effective policy and returns the permission decision.
- **`resolve(&PolicyRequest, &PolicyAction) -> ResolvedPolicy`**: returns both the effective policy and the decision together.

### Effective policy mapping

`resolve_policy` sets both `fs_read_roots` and `fs_write_roots` to the validated workspace root when one is provided and leaves both empty otherwise. It copies `user_settings.network` and `user_settings.env_allowlist` into the effective policy. Trust and capability probe results map as follows:

| Workspace trust | Mandatory sandbox available (`OsSandbox`) | `host_execution` | `sandbox_required` |
| --- | --- | --- | --- |
| `Trusted` | Yes | `Allowed` | `Required` |
| `Trusted` | No | `Allowed` | `NotRequired` |
| `Untrusted` | Yes | `Forbidden` | `Required` |
| `Untrusted` | No | `Forbidden` | `Required` |

An untrusted workspace always requires a sandbox and forbids host execution, even when no admitted sandbox backend is available, so the resolver fails closed instead of silently substituting host execution.

Generation handling keeps the generation stable when inputs change without changing effective policy content (permission mode, rules, grants, `now_ms`, protected roots, trust metadata, and capability details that do not change availability). With no `previous_policy`, the result uses `PolicyGeneration::initial`. With a previous policy of identical content (`EffectivePolicy::has_same_content`), the previous generation is preserved; otherwise the generation is advanced with `PolicyGeneration::next`.

### Deterministic precedence

`Precedence` enumerates the levels in evaluation order with `rank` 1 as highest and `label` for diagnostics; `Precedence::ORDER` lists them highest first. `PolicySource::precedence` maps each decision source to its level. Evaluation stops at the first matching level:

| Rank | Precedence | `PolicySource` | Outcome | Trigger |
| --- | --- | --- | --- | --- |
| 1 | `HardDeny` | `HardDeny` | `Deny` | Any action path is within a protected root, or the action demands a mandatory sandbox that is unavailable. Protected path checks are component-wise and ASCII case-insensitive, so case variants match and sibling prefixes such as `vault-other` do not. |
| 2 | `ExplicitDeny` | `ExplicitDeny` | `Deny` | Any `deny_rules` entry matches the action. |
| 3 | `TrustCeiling` | `TrustCeiling` | `Deny` | Host execution is forbidden and the action is `HostOnly`. |
| 4 | `SessionGrant` | `SessionGrant` | `Allow` | An active, in-scope session grant matches the action. Expired, future, or wrong-scope grants are ignored. |
| 5 | `PersistentAllow` | `PersistentAllow` | `Allow` | Any `allow_rules` entry matches the action. |
| 6 | `ModeDefault` | `ModeDefault` | `Allow` or `Deny` | The permission mode defines a default for the action kind. |
| 7 | `DefaultAsk` | `DefaultAsk` | `Ask` | No higher level matched, or the mode defers to the user. |

A mandatory sandbox is unavailable for an action when `CapabilitySet::mandatory_sandbox_available` is false and the action either requires `SandboxOnly` or is `HostOrSandbox` under an effective policy with `SandboxRequirement::Required`. `HostOnly` actions do not demand a sandbox; on untrusted workspaces they are denied at rank 3 by the trust ceiling. Hard deny is never overridable. Explicit deny always wins over grants, allow rules, and bypass mode. The trust ceiling cannot be exceeded by allow rules, session grants, or `Bypass`.

### Permission mode defaults

Mode defaults apply only at rank 6, after hard deny, explicit deny, trust ceiling, session grants, and persistent allow rules. `Ask` defers non-read kinds to default ask; `Plan` denies every mutating kind; `Bypass` allows every kind only inside the ceiling already enforced by higher ranks.

| `PermissionMode` | `Read` | `Write` | `Execute` | `Network` |
| --- | --- | --- | --- | --- |
| `Ask` | `Allow` (`ModeDefault`) | `Ask` (`DefaultAsk`) | `Ask` (`DefaultAsk`) | `Ask` (`DefaultAsk`) |
| `AcceptEdits` | `Allow` (`ModeDefault`) | `Allow` (`ModeDefault`) | `Ask` (`DefaultAsk`) | `Ask` (`DefaultAsk`) |
| `Plan` | `Allow` (`ModeDefault`) | `Deny` (`ModeDefault`) | `Deny` (`ModeDefault`) | `Deny` (`ModeDefault`) |
| `Auto` | `Allow` (`ModeDefault`) | `Allow` (`ModeDefault`) | `Allow` (`ModeDefault`) | `Ask` (`DefaultAsk`) |
| `Bypass` | `Allow` (`ModeDefault`) | `Allow` (`ModeDefault`) | `Allow` (`ModeDefault`) | `Allow` (`ModeDefault`) |

`PermissionMode` is `#[non_exhaustive]`; unknown future modes defer to default ask.

## Runtime enforcement wiring

`run_freehand_turn` in [`crates/openagent-runtime/src/session/freehand/`](../../crates/openagent-runtime/src/session/freehand/) builds one `PolicyRequest` per run (`build_policy_request`) and calls `resolve_tool_permission` for every bash, subagent bash, and MCP tool decision. The decision maps straight onto the existing flow: `Allow` executes, `Ask` emits the same `PermissionNeeded` prompt and `ToolStatus::PendingApproval` record, `Deny` emits the same `ToolStatus::Denied` record and transcript feedback. Mid-run "Allow session"/"Allow always" approvals are appended to the request's grant list (`note_run_session_grant`) so later calls in the same run see them immediately.

### Input mapping

| Precedence level | Live input |
| --- | --- |
| `HardDeny` (protected roots) | `protected_policy_roots(data_dir)`: `store.json`, `provider-secrets.json`, `logs/`, `crashes/`, `diagnostics/` under the app data directory. The data directory itself is not protected because subagent worktrees live under `<data_dir>/worktrees`. Only actions that declare `paths` are checked; bash and MCP actions carry no paths today (bash command-string path parsing is out of scope), so the check is wired and inert until path-targeted tools land. Canonicalization is best-effort and containment is lexical; `WorkspaceRoot::new` rejects bare OS roots (`C:\`, `/`), relative paths, and `..` components, so degenerate candidates are skipped. |
| `ExplicitDeny` | `UserPolicySettings::deny_rules`: the persisted `PersistedData::deny_rules` list loaded into `FreehandTurnConfig::deny_rules` (editable from the Permissions settings section's Saved Deny Rules list), plus MCP plugin `denied_tools` and `Deny` default policies translated into `mcp__<server_id>:<pattern>` deny rules per call (`mcp_policy_request`). |
| `TrustCeiling` | `FreehandTurnConfig::workspace_trust`, resolved by the desktop shell from the persisted record (`trust::lookup` on `PersistedData::workspace_trust`). A missing or invalid record resolves to `Untrusted` (fail closed). With no admitted sandbox backend, an untrusted workspace both forbids host execution and requires a sandbox, so bash is hard-denied at rank 1 until the user clicks **Trust workspace** in the chat banner (`trust_active_workspace` in `apps/desktop/src/app.rs`). |
| `SessionGrant` | `FreehandTurnConfig::session_allowed` entries become `GrantScope::Run`-scoped `SessionGrant`s issued at run start with no expiry; mid-run approvals are appended. The scoped-grant net `session_grant_covers` still upgrades an `Ask` for exact/prefix `bash:<command>` grants. |
| `PersistentAllow` | `FreehandTurnConfig::persistent_rules` map to `allow_rules` (legacy `run_command` aliases keep matching `bash`); MCP plugin `allowed_tools` and `Allow` default policies become `mcp__<server_id>:<pattern>` allow rules. |
| `ModeDefault` | `FreehandTurnConfig::permission_mode` plus `bypass_enabled`: `Bypass` only reaches the resolver when the bypass toggle is on (otherwise the mode degrades to `Ask` for gating, matching the legacy gate). `Auto` keeps the safe-command gate: a mode-default allow for a non-safe bash command is downgraded to default ask by `auto_mode_gate` using `tools.rs::is_safe_auto_bash_command`, the same heuristic the legacy `evaluate_permission` uses. |
| `DefaultAsk` | Fallback when nothing matches. |
| Sandbox demand | STAGED: `CapabilitySet::host_process()` is passed because no mandatory sandbox backend exists yet; host-process execution is never a mandatory sandbox, so trusted workspaces resolve to `sandbox_required: NotRequired` and `HostOrSandbox` actions are never hard-denied. |

Bash actions are `ActionKind::Execute` with `SandboxDemand::HostOrSandbox` and keep command-string rule matching exactly as before (the action target is the raw command text). MCP actions are `ActionKind::Network` with the `mcp__<server_id>` tool name and the original MCP tool name as target; that kind reproduces the legacy mode behavior exactly (`Ask`/`AcceptEdits`/`Auto` prompt, `Plan` denies, `Bypass` allows inside the deny rules).

### Relationship to the legacy matchers

`evaluate_permission` and `evaluate_mcp_permission` in `tools.rs` stay exported (guardrail `doc-symbols`) as the legacy ad-hoc matchers and direct-test targets. The resolver mirrors their rule grammar rather than duplicating it: `match_rule` in `tools.rs` and the resolver's rule matching accept the same `tool`, `tool:exact-target`, `tool:prefix*`, `*`, and legacy `run_command` forms. No second rule grammar exists; the MCP action shape above lets the one frozen grammar cover the server-scoped `mcp__<id>:<tool>` and `mcp__<id>:*` session and persistent rule forms.

### Intentional behavior differences vs the old ad-hoc order

- Explicit deny rules (MCP plugin `denied_tools`, `Deny` defaults) beat `Bypass` for MCP exactly as before, and now also beat session grants, persistent allows, and mode defaults for bash (no bash deny channel is populated yet).
- Session grants and persistent allow rules now outrank the `Plan` mode denial: previously `Plan` denied unconditionally before rules were consulted. A granted or allowed command now executes in `Plan` mode.
- The frozen resolver's `Auto` mode default allows execution, which is looser than the legacy safe-command heuristic; `auto_mode_gate` keeps Auto prompting for non-safe commands, so the user-visible Auto behavior is unchanged.
- MCP session/persistent entries in the bare slug form (`mcp__<id>__<tool>`, from pre-wiring approvals) are no longer matched; the app only generates `mcp__<id>:<tool>` forms.
- Grant and rule matching is evaluated against the run's scoped grant list, so a grant issued in an earlier run never leaks into this run's decisions (the app re-seeds `session_allowed` per run).

### Workspace trust records and the trust banner

`openagent-runtime::trust` is the IO-free persistence side of workspace trust. `normalize_key` validates a path through `WorkspaceRoot::new` (rejects relative paths, `..`, and bare roots) and stores records under the normalized absolute path string; Windows keys match ASCII case-insensitively. `lookup`, `trust_level`, `set_trusted`, `set_untrusted`, `clear`, and `records` operate on a caller-supplied `PersistedData`, and a missing record always means `Untrusted`. Persistence goes through `LocalStore::save`.

The desktop shell reads the record when it builds a `FreehandTurnConfig` (`send_prompt` in `apps/desktop/src/app.rs`) and passes it as `workspace_trust`. `sync_views` sets the chat banner state from the same record; `ChatWorkspaceView::set_workspace_untrusted` shows an untrusted-workspace banner whose **Trust workspace** button fires the `set_on_trust_workspace` callback, wired to `OpenAgentShell::trust_active_workspace`, which records `set_trusted` and saves the store.

### Trusted instructions and transcript format v2 (`openagent-runtime::instructions`)

The instruction-bundle core is implemented and tested, and Freehand now consumes it: it writes transcript format v2 (conversation messages only, keeping a `transcript.json.v1.bak` backup on migration), persists the session bundle as `instruction-bundle.json`, and compiles each request through `compile_request_messages`. The shell supplies raw workspace `AGENTS.md` text as `FreehandTurnConfig::workspace_instructions` so the bundle labels it trusted or untrusted.

- **Assembly**: `ExpectedTrustedInputs` gathers the bundle inputs; `assemble` builds the hash-verified `InstructionBundle`. `workspace_instructions_from_file` creates `WorkspaceInstructions` entries with `ContentOrigin::FileContent { path }` and the workspace trust level.
- **Persistence**: `PersistedData::instruction_bundles` maps a session ID to `SessionBundles { current, history }`. `save_bundle` keeps identical content at the same version, otherwise bumps the version by one and retains a bounded history (`MAX_BUNDLE_HISTORY`). A tampered stored bundle fails the store load closed with a startup warning. `current_bundle`, `bundle_at_version`, and `bundle_history` read it back.
- **Transcript v2**: `new_v2_transcript` writes `{ version: 2, bundleId, revision, messages }`. `messages` holds conversation roles only (`user`, `assistant`, `tool`); `validate_conversation_messages` rejects a `system` role, and `compile_request_messages` refuses a transcript that smuggled one. `migrate_transcript_v1` verifies format v1 `system` entries against the expected trusted system prompt and harness memory message: matches are adopted into the bundle, anything else is recorded in `TranscriptMigration::tampered` and never adopted. Backup writing (`transcript.json.v1.bak`) is the caller's job.
- **Untrusted labeling**: `compile_request_messages` emits trusted workspace instructions as a labeled system section and untrusted workspace guidance in a block marked untrusted data, never as system authority.

### Handle-relative workspace filesystem (`openagent-runtime::workspace_fs`)

`WorkspaceFs` opens the validated `WorkspaceRoot` once as a `cap_std::fs::Dir` handle and performs every operation relative to that handle or a derived parent handle; no path is canonicalized and reopened by name.

- `validate_relative` rejects empty paths, NUL bytes, rooted/absolute/UNC and extended-length paths, drive prefixes, `.`/`..`/empty components, Windows-invalid characters, ADS colons, trailing dots or spaces, and reserved device names on every platform.
- `read`/`read_text`/`hash` are bounded by `MAX_READ_BYTES`; `write` refuses directory targets and symlink leaves, hash-checks an optional expected `sha256` before replacing, refuses targets with more than one hard link where the platform exposes the link count (Unix), and always writes a unique temp file inside the same parent handle before renaming it over the target, which breaks a hard link instead of rewriting shared bytes. Windows has no stable link-count accessor, so it relies on the rename-over behavior.
- `WorkspaceFs` backs the inspector editor read and write callbacks (`shell_exec::read_text_file_in` / `write_text_file_in`); Freehand tools and the file listing still use their existing paths.

### Follow-ups

- **WorkspaceFs integration.** Path-targeted tools should declare `PolicyAction::paths` so protected roots and `EffectivePolicy` roots are enforced beyond the lexical check. The inspector editor read/write callbacks now route through `WorkspaceFs` via `shell_exec::read_text_file_in` and `write_text_file_in`, but Freehand tool paths and the file listing still use their existing paths.
- **Per-run generation pinning and cancellation.** Runs do not pin a `PolicyGeneration` yet; pinning, cancellation of stale runs, write leases, and recovery transaction identifiers belong to the phases that consume them.
- **Finish instruction-bundle wiring.** Transcript v2, the `transcript.json.v1.bak` backup, per-session bundle persistence, and request-time bundle compilation are live. Still open: the bundle's pinned-skills list is empty, and the standalone `harness.rs` compiler (origin labels, revision-keyed context cache, compaction guard) is not called by Freehand yet - see [`runtime-services.md`](../runtime/services.md).

## Deferred gaps

- **Enforcement wiring (partial).** `run_freehand_turn` calls `resolve_tool_permission` for bash, subagent bash, and MCP decisions (see [Runtime enforcement wiring](#runtime-enforcement-wiring)). The trust ceiling is live from the persisted record; the sandbox demand stays staged at `CapabilitySet::host_process()`. `resolve_policy` is now consumed for Freehand host bash execution: `HostShellExecutor` runs through `ProcessService` with the resolved `EffectivePolicy` (baseline host env allowlist from `baseline_host_env_allowlist()`, subagent worktree/session roots added to the read/write roots, timeout, cancellation, output cap). Still unwired: hooks, git, MCP stdio, plugin helpers, and inspector shell commands still spawn directly, filesystem mounts and network policy are not enforced on host execution, and `evaluate_permission` / `evaluate_mcp_permission` in `tools.rs` remain exported as legacy matchers; the Auto safe-command heuristic stays live through `is_safe_auto_bash_command`.
- **Trust management surface.** Trust can be granted from the chat banner (**Trust workspace**) and revoked per workspace from Settings -> Permissions (**Trusted Workspaces** list, `SettingsView::set_trusted_workspaces` / `set_on_revoke_trust`, wired to `trust::set_untrusted` plus store save and view refresh). Trust changes bump the shell's live policy generation and cancel an active run at the next boundary (see below). Trust records persist in `store.json` under `workspaceTrust`, and pre-existing workspaces are not migrated to trusted — a workspace without a record is untrusted and blocks host execution until the user trusts it.
- **Generation pinning and cancellation.** Runs pin a `PolicyGeneration` at start (`FreehandTurnConfig::pinned_policy_generation`, seeded into `PolicyRequest::previous_policy` so every `resolve_policy` call in the run reports it). The shell owns the counter in `live_policy_generation` and bumps it through `bump_policy_generation` whenever workspace trust, the workspace itself, allow/deny rules, settings, plugin/MCP policy, or the composer permission-mode pill change. When the live generation differs from the pinned one, Freehand denies tools at the next tool boundary (main loop and subagent bash), stops the run with `Policy changed: workspace trust or permissions were revoked.`, and the shell cancels the active run. Approval decisions carry the generation they answered (`PermissionResponse.policy_generation`); a stale generation or a revoked live generation is treated as denied with explicit feedback. The lease and attempt modules are documented in [`runtime-services.md`](../runtime/services.md).
- **Sandbox backend and process service.** `process_service.rs` carries a fail-closed `SandboxAdmission` probe (every platform reports `Unsupported` until a backend passes admission) and a policy-scoped `ProcessService` that builds the child environment from `EnvPolicy` (plus explicit request-scoped `extra_env`) and enforces timeout, cancellation, and output caps. `HostShellExecutor` consumes it; hooks, git, MCP stdio, plugin helpers, and inspector shell commands are still spawned directly, and mounts or network enforcement remain sandbox-backend work.
- **TOCTOU-safe containment.** `WorkspaceFs` provides handle-relative containment with adversarial tests and backs the inspector editor read/write callbacks (`shell_exec::read_text_file_in` / `write_text_file_in`) and the workspace file listing (`WorkspaceFs::list_entries` via `shell_exec::list_workspace_files`, symlinks and junctions skipped). Protected-root checks in the resolver are still lexical over validated absolute paths, and Freehand's file mutations happen inside `bash`, which is not routed through `WorkspaceFs` (it is gated by the trust ceiling and the host process service).
- **Write leases and recovery transactions.** `lease.rs`, `db.rs`, `billing.rs`, and `recovery.rs` implement the lease state machine, SQLite authority, append-only ledger, and DB-backed recovery with tests; none is wired into the run loop, the terminal, or the shell's persistence yet (the shell still uses `store.json`).
- **Instruction bundle wiring.** `instructions` assembly, persistence, transcript v2 migration, validation, and request compilation are live: Freehand writes format v2, keeps `transcript.json.v1.bak` on migration, persists `instruction-bundle.json`, and compiles requests from the bundle. Request compilation runs through `harness::compile_request_with_revision` so tool and subagent outputs are wrapped with `ContentOrigin` untrusted markers ahead of the conversation; smuggled `system`/`developer` transcript roles are stripped and reported. Still open: the bundle's pinned-skills list is empty, and the `harness.rs` `ContextCache` and compaction guard are not called by Freehand yet (see [`runtime-services.md`](../runtime/services.md)).
- **Permission prompt metadata and model-proposed rules.** Prompt metadata is populated on every `PermissionRequest` (origin, cwd, pinned policy generation, effective sandbox, run id, subagent chain; the chain is empty because subagents fail closed on `Ask`) and rendered by the chat approval card. Permanent allow rules persist only through the `Finished` event's `new_permanent_rules`, and Freehand pushes to it only for an `AllowAlways` response whose `PermissionResponse.confirmed` flag is set - the shell sets that flag only from the approval card click. An unconfirmed `AllowAlways` degrades to a session-only grant, and nothing parses rules from model or tool text.
- **MCP and plugin policy integration (wired, partial).** Plugin allowed/denied tool lists and MCP server default policies are bridged into resolver deny/allow rules per MCP call (`mcp_policy_request`). Not yet represented: plugin `allow_network`/`allow_shell_hooks` flags are not mapped into `UserPolicySettings` or hook gating.

## Running the tests

From the workspace root:

```powershell
cargo test -j 1 -p openagent-protocol policy
cargo test -j 1 -p openagent-runtime policy
cargo test -j 1 -p openagent-runtime trust
cargo test -j 1 -p openagent-runtime instructions
cargo test -j 1 -p openagent-runtime workspace_fs
cargo clippy -j 1 -p openagent-protocol --all-targets
cargo clippy -j 1 -p openagent-runtime --all-targets
```

The protocol tests cover workspace root validation and normalization, trust serialization, capability sets, network and environment policies, effective policy round trips and content comparison, bundle hash determinism and tamper rejection, and origin trust classification. The resolver tests are table-driven truth tables for precedence conflicts, trust ceilings against allow rules, grants, and bypass, grant expiry and scope boundaries, sandbox availability, protected path containment, mode defaults, rule grammar, and generation stability. The Freehand wiring tests in `crates/openagent-runtime/src/session/freehand/` cover the request input mapping (including persisted deny rules), the trust ceiling from the config (an untrusted workspace hard-denying bash even in Bypass with a grant), config deny rules winning over grants, allow rules, and Bypass, explicit deny over grants, allows, and bypass, mode defaults through the loop (Plan denial, Auto safe/unsafe gating, AcceptEdits deferral), protected-root hard deny, generation stability, and MCP plugin deny/allow policies including deny-over-Bypass. The trust-store tests cover key normalization, fail-closed missing records, and Windows case-insensitive matching. The instructions tests cover bundle assembly determinism, versioning on memory change without a transcript rewrite, v1 migration and tamper recording, request compilation after tampering, untrusted guidance labeling, conversation-role validation, and store round-trip with fail-closed tamper detection. The `workspace_fs` tests cover path-hazard rejection, symlink and junction escapes, hard-link writes, case variants and path injections, atomic version-checked writes, and a swap-after-check race.

## Related reading

- [`../refactor-plan.md`](../plans/refactor-plan.md) for the Phase 0 foundational types and the Phase 1 policy layering and precedence requirements.
- [`../runtime/tools-and-permissions.md`](../runtime/tools-and-permissions.md) for the legacy `evaluate_permission` and `evaluate_mcp_permission` matchers that the resolver mirrors; the resolver is now the harness decision authority.
- [`runtime-services.md`](../runtime/services.md) for the Phase 2, 3, 4, 6, 7, and 9 runtime modules that consume `EffectivePolicy`.
- [`../known-gaps.md`](../known-gaps.md) for verified unwired features and limitations.
