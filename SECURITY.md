# Security Policy

This document describes `openagent`'s security boundaries, secret-handling invariants, and how to report vulnerabilities.

## Supported Versions

Security fixes target the current `2.x` workspace branch (`main`).

## Reporting a Vulnerability

Do **not** open a public GitHub issue with exploit details, credentials, or logs containing secrets.

Please report suspected vulnerabilities privately to the repository maintainers (or via GitHub Private Vulnerability Reporting if enabled on the repository). Include:

- Affected crate/module and reproduction steps.
- Whether workspace trust, path containment, secret redaction, or sandbox isolation is bypassed.
- Redacted diagnostic output only (never include API keys, bearer tokens, or raw `store.json` / keychain dumps).

## Core Security Invariants

1. **No `unsafe` outside the audited Windows leaf crate.** `[workspace.lints.rust]` enforces `unsafe_code = "forbid"` workspace-wide; only `crates/openagent-sandbox-windows` is exempted for audited Win32 AppContainer, Job Object, DACL, and DPAPI FFI (`#![deny(unsafe_op_in_unsafe_fn)]`).
2. **Secret hygiene.** Raw API keys and plugin/MCP tokens are never persisted in `store.json` or emitted in logs/errors. Credentials are wrapped in `BearerToken`, stored via `SecretStore` (OS keychain via `keyring`, degrading to session-only memory with a warning when unavailable), masked with `mask_secret`, and scrubbed with `redact_secrets` / `redact_with_values`.
3. **Managed gateway isolation.** In managed mode, the desktop app stores only a device session token in the OS keychain; the Bifrost endpoint and virtual key remain server-side behind `backend/`.
4. **Workspace path containment.** Filesystem operations in `openagent-runtime` route through `resolve_contained_path` and handle-based `WorkspaceFs` (`crates/openagent-runtime/src/project/workspace_fs/`), rejecting symlink/canonical prefix escapes.
5. **Policy and workspace trust.** Tool execution in the Freehand harness consults `resolve_policy` per decision with workspace trust ceilings, protected roots, and policy-generation checks on approvals.
6. **Zero direct I/O in feature crates.** `features/*` have no direct filesystem, process, or network access (enforced by `scripts/guardrails/feature-io-check.mjs`).

## Deeper Security Documentation

- [`docs/runtime/persistence-and-security.md`](docs/runtime/persistence-and-security.md) — `store.json`, OS keychain storage, legacy migration, and redaction.
- [`docs/development/policy.md`](docs/development/policy.md) — trust levels, capabilities, and policy precedence.
- [`docs/development/observability.md`](docs/development/observability.md) — log redaction registry and crash reports.
- [`docs/known-gaps.md`](docs/known-gaps.md) — open security caveats and unverified surfaces.
