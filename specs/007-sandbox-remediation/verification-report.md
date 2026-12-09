# Feature 007 verification

## Acceptance decision & scope closure

- **Status**: **CLOSED — Verified Windows + Kiri Development Scope** (2026-12-09).
- **Verified target**: Windows 11 host Bun sidecar (`1.4.5`) + Kiri `0.3.2` / Docker Engine `27.5.1` (`linux/amd64`, WSL2), evaluated on production code at `a272224` (with verification limited to test, evidence, and acceptance documentation updates).
- **Approved verification exceptions & limitations**:
  1. **`T001` historical baseline exception (approved 2026-12-09)**: The pre-remediation four-gate baseline (`typecheck`, `lint`, `apps/sidecar` tests, `sandbox.adversarial.ts`) was not executed because Git history contains no attributable pre-remediation checkout (`ff045d5` has no tracked sandbox backend; `dc7f1e6` already contains remediation). Archived reviewer observations are accepted as historical context alongside fresh `T019`, `T021`, and live Kiri evidence; no claim is made that the pre-edit four-gate baseline passed.
  2. **`T021` archive-derived regression alternative (approved 2026-12-09)**: The 30 original scripts across the four supplied ZIP archives were reviewed at source level and translated into 22 permanent defensive regression tests in `apps/sidecar/test/sandbox.remediation.test.ts` (all 22 passed offline using synthetic workspaces and an in-memory Docker runner). The original archive reproduction scripts were **not** executed directly.
- **Outstanding requirement (separate from Windows + Kiri closure)**:
  - **Linux runtime verification**: Native Linux container execution and `/proc/self/fd` descriptor-pinned snapshot staging were not executed in this Windows verification run and remain an open prerequisite before Linux host deployment.

## December 9, 2026 acceptance run

The acceptance run exercised current production code at `a272224` with changes limited to tests, evidence, and acceptance documentation. `T002`–`T020` and `T022` are complete; `T001` and `T021` are closed under the approved acceptance exception and documented alternative recorded above.

### T019 quality and build gates

| Check | Fresh result |
|---|---|
| TypeScript and lint | Typecheck and lint exited 0. [Quality gates](../../artifacts/verification-output/feature-007-acceptance/quality-gates.txt) |
| Declarations and production builds | Declaration generation, the Bun sidecar bundle, and the Vite desktop build exited 0. [Bun gates](../../artifacts/verification-output/feature-007-acceptance/bun-gates.txt) |
| Offline tests | 63 sidecar, 59 AI, and 32 desktop tests passed. [Sidecar](../../artifacts/verification-output/feature-007-acceptance/sidecar-tests.txt), [AI](../../artifacts/verification-output/feature-007-acceptance/ai-tests.txt), [desktop](../../artifacts/verification-output/feature-007-acceptance/desktop-tests.txt) |
| Rust | Formatting and Clippy exited 0. All 14 Rust tests passed. [Rust gates](../../artifacts/verification-output/feature-007-acceptance/rust-gates.txt), [Rust tests](../../artifacts/verification-output/feature-007-acceptance/cargo-test.txt) |
| Checked-in 13-probe harness | 0 vulnerable, 13 blocked, 0 inconclusive. The process exited 0 and left zero harness fixture directories. [Harness transcript](../../artifacts/verification-output/feature-007-acceptance/adversarial-harness.txt), [per-probe results](../../artifacts/verification-output/feature-007-acceptance/adversarial-harness.json) |

### T021 archive-derived regression evidence

Reviewed the reproduction source and finding reports in all four supplied ZIPs. The source review covered 30 scripts, including controls, across `adv-1/repro` (11), `adv-2/interrogation` (8), `adv-3/adv-repro` (8), and `adv-4/interrogation` (3). The historical observations below come from the reviewers' reports and transcripts. For the current run, the requested translation into permanent tests used synthetic workspaces and an in-memory Docker runner. The original archive scripts were reviewed without execution.

| Remediation finding | Historical observation | Fresh defensive assertion |
|---|---|---|
| 1. Provisioning and cancellation | All four reviewers reported duplicate provisioning or cancellation races. The live duplicate transcripts from `adv-2`, `adv-3`, and `adv-4` show a survivor after disposal. The `adv-3` and `adv-4` cancellation transcripts show a run reporting `running` after cancel. | A duplicate request leaves one registered container and one snapshot. Cleanup stays pending until the in-flight provision settles. Both paths finish with zero containers, snapshots, and registered leaks. |
| 2. Cleanup failure and retry | `adv-1` documented a failed removal followed by a retry that returned success. `adv-2/interrogation/out-dispose-leak.txt` records the container still live after the second disposal. `adv-4` reported a false `disposed` status. | Repeated removal failure rejects and retains the container, snapshot, and retryable ownership. A successful retry clears them. |
| 3. Authorized workspace identity | The `adv-1` report records that the original backend accepted a replaced workspace root in both offline and live runs. | A benign physical replacement is refused before any engine call or snapshot creation. The existing snapshot traversal and Windows handle tests also passed. |
| 4. Ambiguous absence after failed provisioning | The `adv-1` hidden-leak observation records one surviving container and an error that omitted the leak. | An indeterminate inspection during failure cleanup preserves both error reasons and exposes the container for reaping. The snapshot survives until retry confirms cleanup. |
| 5. Temporary storage enforcement | `adv-2/interrogation/out-tmpfs.txt` reports 1.9 GiB for both temporary mounts while the capability checks passed. | Each mount is independently checked for capacity and `noexec` at provisioning and capability verification. Unverified configurations leave zero fake containers and snapshots. |
| 6. Overall lifetime | `adv-2/interrogation/out-timeout.txt` records a 1,000 ms policy with the container still running and accepting a command 5,413 ms after provision. `adv-1` also recorded execution after expiry. | The idle run reaches confirmed disposal within the 1,500 ms test budget, purges its snapshot, and rejects subsequent commands. The active interruption and deadline tests also passed. |

The isolated run passed all 22 remediation tests with zero remaining fixture directories. [Permanent tests](../../apps/sidecar/test/sandbox.remediation.test.ts), [fresh regression transcript](../../artifacts/verification-output/feature-007-acceptance/archive-derived-regressions.txt)

### Live Kiri and cleanup

The fresh live run passed 11 tests, including lifecycle, workspace identity, kernel tmpfs verification, and expiry. The Kiri listing exited 0 with zero sandbox containers, and the isolated staging root held zero snapshots. The first restricted attempt could not access the Kiri named pipe, and two offline tests could not create Windows junctions. Both suites passed with approved host access and dedicated scratch directories. [Live transcript and cleanup counts](../../artifacts/verification-output/feature-007-acceptance/kiri-authorized.txt), [restricted Kiri attempt](../../artifacts/verification-output/feature-007-acceptance/kiri.txt)

### T001 historical baseline

T001 requires evidence that all four offline gates passed before remediation edits. The available Git history has no checkout of that exact state. `ff045d5` has no tracked sandbox backend, and `dc7f1e6` first commits it with remediation already included. The ZIPs preserve reviewer copies layered onto the earlier commit, historical observations, and gate output. The available material does not establish a single reproducible pre-edit checkout with all four gate results attributable to that checkout. [Git history evidence](../../artifacts/verification-output/feature-007-current/baseline-history.txt)

**Approved acceptance exception (2026-12-09).** Waived `T001`'s requirement for a complete, attributable pre-edit four-gate run. Accepted the archived reviewer observations as historical context alongside the fresh `T019`, `T021`, and live Kiri results for the current implementation. `T001` is closed under this exception, with no claim that the original four-gate baseline was executed or passed.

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
