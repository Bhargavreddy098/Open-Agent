# Workspace policy: trust, capabilities, precedence, and instructions

Reference and explanation for the Phase 0 foundational policy contracts, the Phase 1.1 pure policy resolver, and the enforcement wiring described in [`../refactor-plan.md`](../refactor-plan.md). The protocol types live in [`crates/openagent-protocol/src/policy.rs`](../../crates/openagent-protocol/src/policy.rs); the pure resolver lives in [`crates/openagent-runtime/src/policy.rs`](../../crates/openagent-runtime/src/policy.rs).

Enforcement is wired: `run_freehand_turn` in [`crates/openagent-runtime/src/freehand.rs`](../../crates/openagent-runtime/src/freehand.rs) builds a `PolicyRequest` per run and calls `resolve_tool_permission` for every bash, subagent bash, and MCP tool decision. Rule precedence, session grants, mode defaults, default ask, MCP plugin policies, and protected-root hard deny are live. The trust ceiling and sandbox demand are staged placeholders (see [Runtime enforcement wiring](#runtime-enforcement-wiring)). The legacy matchers `evaluate_permission` and `evaluate_mcp_permission` in [`../runtime/tools-and-permissions.md`](../runtime/tools-and-permissions.md) stay exported as the legacy grammar the resolver mirrors.

## Layering

The refactor plan removes the trust/sandbox cycle by splitting three responsibilities:

| Layer | Responsibility | Knows about trust or settings? | Current state |
| --- | --- | --- | --- |
| `TrustStore` | Reads and writes persisted workspace trust records | Trust only; knows nothing about sandboxes | Implemented as the IO-free `openagent-runtime::trust` helpers over `PersistedData::workspace_trust`; the desktop shell resolves the active workspace's record into `FreehandTurnConfig::workspace_trust` |
| Pure resolver | Maps trust, user settings, session grants, permission mode, and capability probe results to `EffectivePolicy` and a `PolicyDecision` | Yes, as explicit inputs | Implemented in `openagent-runtime::policy`; no IO, globals, or clock reads; called by `run_freehand_turn` for every tool decision |
| `SandboxBackend` | Enforces `EffectivePolicy` on processes and files | No; consumes only `EffectivePolicy` | Deferred to Phase 2 |
| `WorkspaceFs` | Handle-relative filesystem operations rooted at one validated workspace directory | No | Implemented in `openagent-runtime::workspace_fs` on `cap-std`; not yet consumed by tools or the inspector |
| `instructions` | Trusted `InstructionBundle` assembly, persistence, transcript v2 helpers, request compilation | No | Implemented in `openagent-runtime::instructions`; the Freehand harness still writes format v1 transcripts and does not call it yet |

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

`run_freehand_turn` in [`crates/openagent-runtime/src/freehand.rs`](../../crates/openagent-runtime/src/freehand.rs) builds one `PolicyRequest` per run (`build_policy_request`) and calls `resolve_tool_permission` for every bash, subagent bash, and MCP tool decision. The decision maps straight onto the existing flow: `Allow` executes, `Ask` emits the same `PermissionNeeded` prompt and `ToolStatus::PendingApproval` record, `Deny` emits the same `ToolStatus::Denied` record and transcript feedback. Mid-run "Allow session"/"Allow always" approvals are appended to the request's grant list (`note_run_session_grant`) so later calls in the same run see them immediately.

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

The instruction-bundle core is implemented and tested as a pure, IO-free module, but the Freehand harness does not consume it yet (it still writes the format v1 messages array with system entries).

- **Assembly**: `ExpectedTrustedInputs` gathers the bundle inputs; `assemble` builds the hash-verified `InstructionBundle`. `workspace_instructions_from_file` creates `WorkspaceInstructions` entries with `ContentOrigin::FileContent { path }` and the workspace trust level.
- **Persistence**: `PersistedData::instruction_bundles` maps a session ID to `SessionBundles { current, history }`. `save_bundle` keeps identical content at the same version, otherwise bumps the version by one and retains a bounded history (`MAX_BUNDLE_HISTORY`). A tampered stored bundle fails the store load closed with a startup warning. `current_bundle`, `bundle_at_version`, and `bundle_history` read it back.
- **Transcript v2**: `new_v2_transcript` writes `{ version: 2, bundleId, revision, messages }`. `messages` holds conversation roles only (`user`, `assistant`, `tool`); `validate_conversation_messages` rejects a `system` role, and `compile_request_messages` refuses a transcript that smuggled one. `migrate_transcript_v1` verifies format v1 `system` entries against the expected trusted system prompt and harness memory message: matches are adopted into the bundle, anything else is recorded in `TranscriptMigration::tampered` and never adopted. Backup writing (`transcript.json.v1.bak`) is the caller's job.
- **Untrusted labeling**: `compile_request_messages` emits trusted workspace instructions as a labeled system section and untrusted workspace guidance in a block marked untrusted data, never as system authority.

### Handle-relative workspace filesystem (`openagent-runtime::workspace_fs`)

`WorkspaceFs` opens the validated `WorkspaceRoot` once as a `cap_std::fs::Dir` handle and performs every operation relative to that handle or a derived parent handle; no path is canonicalized and reopened by name.

- `validate_relative` rejects empty paths, NUL bytes, rooted/absolute/UNC and extended-length paths, drive prefixes, `.`/`..`/empty components, Windows-invalid characters, ADS colons, trailing dots or spaces, and reserved device names on every platform.
- `read`/`read_text`/`hash` are bounded by `MAX_READ_BYTES`; `write` refuses directory targets and symlink leaves, hash-checks an optional expected `sha256` before replacing, refuses targets with more than one hard link where the platform exposes the link count (Unix), and always writes a unique temp file inside the same parent handle before renaming it over the target, which breaks a hard link instead of rewriting shared bytes. Windows has no stable link-count accessor, so it relies on the rename-over behavior.
- `WorkspaceFs` is not yet called by tools, the inspector, or the Freehand harness.

### Follow-ups

- **WorkspaceFs integration.** Path-targeted tools should declare `PolicyAction::paths` so protected roots and `EffectivePolicy` roots are enforced beyond the lexical check. The inspector editor read/write callbacks now route through `WorkspaceFs` via `shell_exec::read_text_file_in` and `write_text_file_in`, but Freehand tool paths and the file listing still use their existing paths.
- **Per-run generation pinning and cancellation.** Runs do not pin a `PolicyGeneration` yet; pinning, cancellation of stale runs, write leases, and recovery transaction identifiers belong to the phases that consume them.
- **Consume `instructions` in Freehand.** Wire bundle assembly from structured app inputs (separating global memory, workspace instructions with trust, pinned skills, and policy summary), persist bundles per session, migrate format v1 transcripts with the `transcript.json.v1.bak` backup, write format v2, and compile requests from the bundle instead of sending transcript system entries. `InstructionBundle` persistence and request compilation exist and are tested, but the harness does not call them yet.

## Deferred gaps

- **Enforcement wiring (partial).** `run_freehand_turn` calls `resolve_tool_permission` for bash, subagent bash, and MCP decisions (see [Runtime enforcement wiring](#runtime-enforcement-wiring)). The trust ceiling is live from the persisted record; the sandbox demand stays staged at `CapabilitySet::host_process()` until Phase 2. Still unwired: `resolve_policy` results are not consumed for process spawning or filesystem mounts. `evaluate_permission` and `evaluate_mcp_permission` in `tools.rs` remain exported as legacy matchers; the Auto safe-command heuristic stays live through `is_safe_auto_bash_command`.
- **Trust management surface.** Trust can be granted from the chat banner; there is no revoke flow or trust-management settings page yet, and trust is not per-run pinned (see below). Trust records persist in `store.json` under `workspaceTrust`, and pre-existing workspaces are not migrated to trusted — a workspace without a record is untrusted and blocks host execution until the user trusts it.
- **Generation pinning and cancellation.** Runs do not pin a `PolicyGeneration` yet, and policy changes do not cancel runs or revoke pending approvals. A trust grant therefore affects the next run, not a run already in flight.
- **Sandbox backend and process service.** No capability probe or `SandboxBackend` exists yet. `EffectivePolicy` is not consumed for process spawning, filesystem mounts, network enforcement, or environment construction; the network policy and environment allowlist are carried values only.
- **TOCTOU-safe containment.** `WorkspaceFs` provides handle-relative containment with adversarial tests and now backs the inspector editor read/write callbacks (`shell_exec::read_text_file_in` / `write_text_file_in`), but protected-root checks in the resolver are still lexical over validated absolute paths, and Freehand tool paths and file listing do not route through `WorkspaceFs` yet.
- **Write leases and recovery transactions.** Lease and transaction identifiers are deferred to the phases that first consume them.
- **Instruction bundle wiring.** `instructions` implements assembly, persistence, transcript v2 migration, validation, and request compilation with tests, but Freehand still writes format v1 transcripts (system entries inside the messages array) and never calls the module. Trusted-instruction injection is therefore designed and unit-tested, not yet live in requests.
- **Permission prompt metadata and model-proposed rules.** Prompt UI fields such as origin, cwd, policy generation, effective sandbox, and subagent chain are not yet surfaced, and rules proposed from untrusted content are not yet gated.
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

The protocol tests cover workspace root validation and normalization, trust serialization, capability sets, network and environment policies, effective policy round trips and content comparison, bundle hash determinism and tamper rejection, and origin trust classification. The resolver tests are table-driven truth tables for precedence conflicts, trust ceilings against allow rules, grants, and bypass, grant expiry and scope boundaries, sandbox availability, protected path containment, mode defaults, rule grammar, and generation stability. The Freehand wiring tests in `crates/openagent-runtime/src/freehand.rs` cover the request input mapping (including persisted deny rules), the trust ceiling from the config (an untrusted workspace hard-denying bash even in Bypass with a grant), config deny rules winning over grants, allow rules, and Bypass, explicit deny over grants, allows, and bypass, mode defaults through the loop (Plan denial, Auto safe/unsafe gating, AcceptEdits deferral), protected-root hard deny, generation stability, and MCP plugin deny/allow policies including deny-over-Bypass. The trust-store tests cover key normalization, fail-closed missing records, and Windows case-insensitive matching. The instructions tests cover bundle assembly determinism, versioning on memory change without a transcript rewrite, v1 migration and tamper recording, request compilation after tampering, untrusted guidance labeling, conversation-role validation, and store round-trip with fail-closed tamper detection. The `workspace_fs` tests cover path-hazard rejection, symlink and junction escapes, hard-link writes, case variants and path injections, atomic version-checked writes, and a swap-after-check race.

## Related reading

- [`../refactor-plan.md`](../refactor-plan.md) for the Phase 0 foundational types and the Phase 1 policy layering and precedence requirements.
- [`../runtime/tools-and-permissions.md`](../runtime/tools-and-permissions.md) for the legacy `evaluate_permission` and `evaluate_mcp_permission` matchers that the resolver mirrors; the resolver is now the harness decision authority.
- [`../known-gaps.md`](../known-gaps.md) for verified unwired features and limitations.
