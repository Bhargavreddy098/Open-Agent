# OpenAgent Security Boundaries & Sandbox Reference

Derived from `apps/sidecar/src/server.ts`, `lifecycle-store.ts`, `model-resolver.ts`, `docker-sandbox-backend.ts`, and `sandbox-manager.ts`.

## 1. Constant-Time Bearer Verification & Origin Guard

- Always compare fixed-length UTF-8 buffers via `timingSafeEqual(providedBuf, expectedBuf)` only after checking `providedBuf.length === expectedBuf.length && expectedBuf.length > 0`.
- Restrict `Origin` headers to `isAllowedOrigin` (`http://localhost:<port>`, `http://127.0.0.1:<port>`, explicit loopback origins); return `403 FORBIDDEN_ORIGIN` otherwise.

## 2. Trusted URL & SSRF Guard (`validateTrustedInferenceUrl`)

```typescript
const parsedUrl = rawBaseUrl && URL.canParse(rawBaseUrl) ? new URL(rawBaseUrl) : undefined
const isLoopbackHttp =
  parsedUrl?.protocol === "http:" &&
  ["localhost", "127.0.0.1", "[::1]"].includes(parsedUrl.hostname)

const isTrusted =
  parsedUrl !== undefined &&
  !parsedUrl.username &&
  !parsedUrl.password &&
  !parsedUrl.search &&
  !parsedUrl.hash &&
  (parsedUrl.protocol === "https:" || isLoopbackHttp)
```

For external webhooks or non-gateway URLs, additionally resolve DNS records and block private/loopback/link-local (`169.254.0.0/16`) ranges and disable redirects (`redirect: "error"`).

## 3. Path & Symlink Containment (Windows + POSIX)

1. Reject `lstatSync(path)` entries that are symbolic links (`isSymbolicLink()`), junctions, or have `nlink !== 1` on sensitive state files.
2. Pin workspace roots with canonical `realpathSync` plus `(dev, ino)` verification (`PinnedAuthorizedRoot`) and read through an open `SnapshotSource` handle to eliminate TOCTOU directory-swap races.
3. Enforce bounded entry counts (`DEFAULT_MAX_SNAPSHOT_ENTRIES = 4096`), total bytes (`64 MiB`), and recursion depth (`MAX_SNAPSHOT_DEPTH = 32`).

## 4. Docker Sandbox Security Invariants

- **Clean child environment:** Pass only `DOCKER_CHILD_ENV_ALLOWLIST` to `spawn("docker", ...)`; never forward `DOCKER_HOST`, `DOCKER_TLS_VERIFY`, `DOCKER_CERT_PATH`, or `DOCKER_CONTEXT`.
- **Container hardening:** Digest-pinned image (`DIGEST_PINNED_IMAGE_PATTERN`), `--network none`, `--read-only`, `--cap-drop ALL`, `--security-opt no-new-privileges`, bounded PIDs/memory/CPU, and verified `/tmp` & `/var/tmp` `tmpfs` mounts with `rw,noexec,nosuid,nodev`.
- **Snapshot nonce verification:** Write `.openagent-snapshot-nonce` to the staged snapshot and verify the container echoes it back before trusting execution.
