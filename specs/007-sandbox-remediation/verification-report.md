# Feature 007 verification

Verification on December 9, 2026 used deterministic sidecar fixtures and the local Kiri engine.

## Verified behavior

- A run ID is reserved before provisioning. Cancellation and disposal wait for an in-flight provision to settle and remove its container. After cancellation, commands are rejected.
- Failed removal and ambiguous Docker inspection keep ownership visible and allow cleanup to be retried. A failed provisioning attempt retains its snapshot until removal is verified.
- The backend pins a physical workspace root, rejects a replaced directory, and verifies directory identity and modification times during snapshot traversal. The snapshot is discarded when the directory changes during enumeration. A general guarantee against coordinated path changes between filesystem checks remains unverified.
- Provisioning and the capability probe verify both live tmpfs mounts for capacity and mount options. Kiri reported writable, non-executable mounts within 64 MiB for `/tmp` and 32 MiB for `/var/tmp`.
- The overall lifetime starts when provisioning completes. Fixtures verified rejection exactly at the deadline, idle and active expiry, shared disposal, and retry after expiry cleanup fails. Kiri verified idle expiry within the four-second budget for a one-second lifetime.

## Gate results

| Check | Result |
|---|---|
| TypeScript typecheck, lint, and declaration build | Passed. Lint checked 117 files. |
| Production builds | Sidecar and desktop passed. Vite reported a chunk size warning. |
| Offline suites | Passed, 60 sidecar tests, 59 AI tests, and 32 desktop tests. |
| Rust formatting, Clippy, and tests | Passed, 14 tests. |
| Selected live Kiri checks | Passed, 5 tests for runtime capabilities, unique provisioning, temporary mounts, workspace identity, expiry, and cancellation. |
| Cleanup after the selected live checks | No containers matched `agent-run-` and no snapshot directories were listed. |

## Open verification

The baseline and final adversarial harness runs and the original reproduction scripts were outside this verification run. The existing files in `artifacts/verification-output/` are historical evidence. The live run was filtered to five defensive checks. The exact swap-and-restore scenarios and the full live suite remain open.
