---
name: openagent-backend-security
description: Use when implementing or reviewing auth, loopback tokens, OS keychain vault boundaries, SSRF, secret redaction, approval HMAC binding, replay protection, path/symlink/TOCTOU checks, Docker sandbox isolation, or prompt-injection defenses in apps/sidecar or packages/ai.
license: OpenAgent-Internal
---

# OpenAgent Backend Security & Trust Boundaries

## Scope and Non-Scope

- **In scope:** Loopback authentication, origin allowlisting, credential ownership (`HttpSecretVault` ↔ Rust `dev.openagent.desktop` keychain), secret redaction, SSRF prevention, HMAC approval integrity, replay prevention, filesystem/symlink/TOCTOU safety, Docker sandbox containment, prompt-injection boundaries, and fail-closed defaults.
- **Out of scope:** Rust keychain FFI internals (`apps/desktop/native/src/platform/keychain.rs`) and UI rendering (`gpui-kit-design-guides`).

## Core Engineering Concepts

1. **Loopback Auth & Origin Enforcement (`server.ts`):**
   - Bind sidecar HTTP/SSE strictly to `127.0.0.1:0`.
   - Require `Authorization: Bearer <token>` on every route including `/health`, verified with constant-time `timingSafeEqual` over UTF-8 buffers of equal non-zero length.
   - Enforce `isAllowedOrigin` (explicit localhost/127.0.0.1 origin allowlist; `403 FORBIDDEN_ORIGIN` on mismatch).
2. **Credential Ownership & Redaction:**
   - Native Rust OS keychain (`dev.openagent.desktop`) is the sole secret store; sidecar reads/writes via authenticated loopback `HttpSecretVault` (`127.0.0.1:<port>`, `redirect: "error"`, `AbortSignal.timeout(10000)`).
   - Wrap keys in `Secret` (`packages/ai/src/core/secret.ts`), reject client payloads containing `apiKey`, `authToken`, `secret`, or `headers.authorization` (`hasForbiddenCredentialFields`), and scrub logs/persistence with `redactText`.
3. **SSRF & URL Validation (`model-resolver.ts`, `bifrost/client.ts`):**
   - Allow only `https:` or explicit loopback `http:` (`localhost`, `127.0.0.1`, `[::1]`) with empty `username`, `password`, `search`, `hash`, and clean origin paths where required. Disable HTTP redirects (`redirect: "error"`) on internal/management hops.
4. **Approval Integrity & Replay Prevention (`lifecycle-store.ts`):**
   - Bind each approval to an HMAC-SHA256 fingerprint over canonical JSON of `[workspaceId, sessionId, runId, toolCallId, toolName, args]` using the 32-byte `approval.key`.
   - Enforce expiration (`expiresAt`), single decision transition (`pending -> approved | denied | expired | cancelled`), and reject replay or mismatched tool arguments.
5. **Filesystem & Docker Sandbox Isolation (`docker-sandbox-backend.ts`, `snapshot-source.ts`, `sandbox-manager.ts`):**
   - `SandboxManager` is the sole sandboxed-command authority (`ARCH-SANDBOX-AUTHORITY`).
   - Verify authorized roots using `lstatSync` + `realpathSync` + `dev`/`ino` identity (`PinnedAuthorizedRoot`) and `SnapshotSource` descriptors to defeat symlink/junction swaps and TOCTOU races.
   - Strip `DOCKER_*` env vars via `DOCKER_CHILD_ENV_ALLOWLIST` so inherited environments cannot redirect the Docker daemon.
   - Require digest-pinned images, `--network none`, read-only rootfs, dropped capabilities, non-root user, resource limits, verified `noexec,nosuid,nodev` `/tmp` & `/var/tmp` tmpfs mounts, and snapshot nonce verification.

## Mandatory Architectural Rules

- **Fail closed by default:** Missing vault bridge, missing `OPENAGENT_SIDECAR_TOKEN`, invalid origin, unavailable Docker engine, expired approval, or unverified Freehand bridge (`OPENAGENT_BRIDGE_MODE=1`) MUST deny execution — never fall back to host shell or global credentials.
- **Untrusted AI content & tool output:** Model responses, tool arguments, fetched URLs, and workspace files are untrusted data. Validate against strict schemas before execution (`validateAndExecuteToolCall`) and keep secrets out of LLM context windows and `FREEHAND_HOME`.
- **Single-link & restrictive permissions on local state:** Verify `stats.isFile() && stats.nlink === 1` and apply `0o600` (POSIX) / `icacls /reset` (Windows) on `approval.key` and `lifecycle.sqlite*`.

See [references/security-boundaries-and-sandbox.md](references/security-boundaries-and-sandbox.md) for concrete OpenAgent security checks, path containment, HMAC approval binding, and Docker policy invariants.

## Implementation Workflow

1. **Map the trust boundary:** Identify caller, secret owner, filesystem scope, and network reachability before writing code.
2. **Validate at ingress:** Reject malformed types, forbidden credential fields, and untrusted URLs before side effects.
3. **Verify atomic authorization & containment:** Check approval HMAC + expiry; resolve realpaths and handle-pinned roots before filesystem/snapshot work.
4. **Write adversarial tests:** Add negative tests (401/403, symlink escape, TOCTOU, approval replay, `DOCKER_HOST` injection, secret leak scan).

## Production Acceptance Checklist

- [ ] Constant-time bearer check (`timingSafeEqual`) + origin check enforced on every sidecar endpoint.
- [ ] Zero raw secrets in SQLite, SSE events, error responses, logs, or LLM context (`Secret` + `redactText`).
- [ ] Approval records bind exact `[workspaceId, sessionId, runId, toolCallId, toolName, args]` via HMAC-SHA256 and cannot replay after expiry or decision.
- [ ] `sandbox.adversarial.ts`, `sandbox.hardening.test.ts`, and `sandbox.remediation.test.ts` pass.

## Authoritative References

- [references/security-boundaries-and-sandbox.md](references/security-boundaries-and-sandbox.md)
- Security codebase: `apps/sidecar/src/server.ts`, `secret-vault.ts`, `validation.ts`, `lifecycle-store.ts`, `docker-sandbox-backend.ts`, `sandbox-manager.ts`, `snapshot-source.ts`
- OWASP Top 10 & LLM Top 10: https://owasp.org/Top10/ , https://genai.owasp.org/llm-top-10/
