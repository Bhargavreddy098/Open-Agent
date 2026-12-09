# Feature 007 verification

## Verification of `2121e02`

The December 9, 2026 rerun used the Windows Bun sidecar and local Kiri engine. All 11 Kiri tests passed. The container listing succeeded and found zero `agent-run-` containers. The default snapshot directory had zero entries. [Fresh Kiri and cleanup output](../../artifacts/verification-output/feature-007-current/kiri.txt)

Typecheck, lint, declaration generation, the sidecar and desktop builds, Rust formatting, and Clippy passed. The test totals were 62 sidecar, 59 AI, 32 desktop, and 14 Rust tests. The sidecar total includes 14 cases in the F-01 through F-13 fixture suite. [Gate exit codes](../../artifacts/verification-output/feature-007-current/gates.txt), [offline sidecar output](../../artifacts/verification-output/feature-007-current/sidecar-tests.txt)

All four supplied ZIP archives were present. Their sizes and SHA-256 hashes identify the inputs received. The archives were not extracted, and the original reproduction scripts and adversarial harness were not executed or added to the repository. [Archive inventory](../../artifacts/verification-output/feature-007-current/archives.txt)

### Permanent defensive coverage

| Finding | Existing regression coverage |
|---|---|
| 1. Provisioning races | Duplicate provision is rejected. Cancel and dispose wait for an in-flight provision to unwind. |
| 2 and 4. Failed cleanup and ambiguous inspection | Failed cleanup retains ownership and snapshots for retry. An ambiguous inspection never marks cleanup complete. |
| 3. Workspace root identity | Replacement with a directory or junction is rejected. Windows blocks renaming the workspace during staging. |
| 5. Temporary storage bounds | Fixtures reject excess capacity and missing `noexec`. Kiri verifies both mounts. |
| 6. Sandbox lifetime | The deadline rejects new commands, interrupts active ones, and triggers disposal. |

The [offline sidecar suite](../../apps/sidecar/test/sandbox.remediation.test.ts) and [F-01 through F-13 fixture suite](../../apps/sidecar/test/sandbox.hardening.test.ts) use controlled fixtures. Their results apply to those suites.

## Earlier handle implementation verification

The earlier run used the same Windows and Kiri setup. [Earlier gate logs](../../artifacts/verification-output/feature-007-resume/) include the preceding-commit fixture and the two initial timeouts.

## Workspace authorization

The backend retains the verified workspace root handle so its filesystem identity cannot be reused. Snapshot staging opens a matching root handle and enumerates directories, opens children, and reads file bytes through the verified handles. The pathname checks detect replacement. Authorization rests on the handles.

Windows disables reparse traversal and delete sharing on children opened during staging. The offline tests rejected both a junction and a physical directory replacing the original root. A directory change during staging discarded the copy. The Windows rename fixture failed against `dc7f1e6` because the preceding implementation let the workspace directory move during staging. With the new implementation, Windows denies the rename while the snapshot holds the directory, and permits it after the snapshot releases the handle. The live Kiri suite also verified directory identity, rename protection, and that the kernel mounts the completed snapshot. [Prior commit fixture](../../artifacts/verification-output/feature-007-resume/prior-commit-rename-fixture.txt)

The Linux implementation uses directory descriptors through `/proc/self/fd`; this run verified Windows. Source filesystems and platforms without the required handle operations fail closed.

## Gate results

| Check | Result |
|---|---|
| TypeScript typecheck, lint, and declaration build | Passed. Lint checked 118 TypeScript files. |
| Sidecar and desktop production builds | Passed. |
| Offline suites | Passed, 62 sidecar, 59 AI, and 32 desktop tests. |
| Rust formatting, Clippy, and tests | Passed, 14 tests. |
| Full unfiltered Kiri suite | Passed, 11 of 11 tests. |
| Kiri cleanup | Zero sandbox containers and zero snapshot entries. |

The Kiri suite verified provisioning exclusivity, cancellation, root identity, kernel tmpfs bounds and flags, overall sandbox expiry, and container isolation. The first parallel gate run encountered a Kiri availability timeout and an AI declaration test timeout. Both suites passed on isolated reruns. [Kiri output](../../artifacts/verification-output/feature-007-resume/kiri.txt)

## Open tasks

- **T001:** The original pre-remediation baseline could not be reconstructed from the available Git history. The parent `ff045d5` has no sandbox backend, and `dc7f1e6` already contains remediation. The earlier-commit rename fixture is evidence for this specific handle change. No baseline result is claimed. [Git history evidence](../../artifacts/verification-output/feature-007-current/baseline-history.txt)
- **T019:** The original adversarial harness was not run. The F-01 through F-13 fixture suite is separate evidence and does not satisfy the harness gate.
- **T021 and T022:** The original exploit reproduction scripts were not run. Their before-and-after evidence is absent, so the verification summary does not close either task. Historical artifacts were not used as fresh evidence.
