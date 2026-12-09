# Feature 007 verification

Fresh verification on December 9, 2026 used the Windows Bun sidecar and local Kiri engine. [Gate logs](../../artifacts/verification-output/feature-007-resume/) include the outputs from this run.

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

- **T001:** The original pre-remediation baseline could not be reconstructed from the available Git history. The parent `ff045d5` has no sandbox backend, and `dc7f1e6` already contains remediation. The earlier-commit rename fixture is evidence for this specific handle change.
- **T019:** The repository gates above passed. The original adversarial harness was not run.
- **T021 and T022:** The original exploit reproduction scripts were not run. Their before-and-after evidence is absent, so the verification summary does not close either task. Historical artifacts were not used as fresh evidence.
