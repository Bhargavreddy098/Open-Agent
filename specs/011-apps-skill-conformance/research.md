# Research: Apps Skill Conformance

## R1. Record the complete baseline and review first-party code

- **Decision**: Capture the paths under `apps/`, including hidden files, plus the revision and worktree status. If no commit metadata exists, use a deterministic manifest and checksum of first-party review inputs. Record paths covered by each generated or transient-output rule. Give every in-scope code/configuration/support file one review outcome.
- **Rationale**: A stable denominator makes SC-001 verifiable. Existing architecture and lint outputs provide reproducible leads, while reading the applicable skill and source verifies findings those checks lack.
- **Alternatives considered**: A Git-tracked-only list can omit files in this workspace snapshot. A scan-only review has no evidence for conventions the checker does not enforce. A format-only sweep creates work without a verified finding.
- **Sources**: [Spec](spec.md#functional-requirements), [architecture rules](../010-architecture-boundaries/contracts/architecture-rules.md), [local skill rule](../../.specify/memory/constitution.md#workspace-skills-for-implementation).

## R2. Correct behavior at the current owner and validate both sides of boundaries

- **Decision**: Reuse `App.tsx` and its chat/session and transport modules, sidecar route and runtime owners, and native command, supervisor, and vault owners. Trace each finding from producer to contract to consumer and choose the smallest owning slice. Compare current code and canonical contracts before treating past spec status as current. Use root lint, direct source and manifest review, and targeted automated dependency assertions for rules without working coverage.
- **Rationale**: This preserves runtime ownership and catches regressions missed by a check confined to one module. The sidecar already separates public SDK use, lifecycle persistence and authorization from presentation. SDK checks guard its public boundary even though independent SDK changes are outside the feature.
- **Alternatives considered**: Moving folders or making a shared runtime package before the audit would alter dependency edges without a demonstrated need. The dedicated checker is a stub. In Phase 0, `bun run scripts/architecture/check.ts --json` returned exit 0 with zero analyzed files and edges. Completing the full Foundation 010 checker or rewriting contracts would broaden this feature.
- **Sources**: [Architecture checker](../../scripts/architecture/check.ts), [root scripts](../../package.json), [ownership registry](../../docs/architecture/ownership.json), [durable-state contracts](../006-durable-state-persistence/contracts).

## R3. Reuse the existing Astryx and interaction contracts

- **Decision**: Use the current theme and icons, Astryx component props, and local composite contracts. Inspect the Astryx CLI before Desktop component changes. Use the supported geometry and interaction tests plus native inspection for accessibility.
- **Rationale**: Tests cover deterministic states, and native WebView2 is needed to establish real focus, windowing, and process behavior. Any verified deviation must be tied to its reference and approval.
- **Alternatives considered**: A new component kit, a parallel token source, or broad markup replacement would add maintenance and change visual behavior without a finding. Browser-only review cannot supply native evidence.
- **Sources**: [Desktop guidance](../../apps/desktop/AGENTS.md), [frontend design foundation](../009-frontend-design-foundation/spec.md), [Desktop tests](../../apps/desktop/test).

## R4. Baseline with deterministic fixtures and qualify the native path

- **Decision**: Reuse owning workspace suites, the isolated sidecar smoke harness, and the native mock-upstream workflow. Run Desktop tests from its workspace for its Bun preload. When the affected path includes input-to-frame latency, use the existing native capture workload and ceiling. Keep the ten-cycle cancellation and leak check for the affected chat path. The inspected Desktop source exposes no approval controls, so use the authenticated sidecar approval fixtures for this path. Verify native approval interaction only if the audit finds an existing supported UI. Validate the configured startup window and the documented compact and standard sizes. The shell declares no minimum size.
- **Rationale**: The equivalent baseline and candidate workload exposes regressions without live provider variability. Mock-only evidence does not cover Tauri, the real shell, or the authenticated sidecar connection. Kiri or other backend-specific sandbox checks remain separate from the ordinary fixture suite if the affected boundary requires them.
- **Alternatives considered**: Live provider calls add variability and credentials. Rewriting the harness duplicates existing checks. Native build or startup alone establishes neither behavior nor accessibility.
- **Sources**: [Verification skill](../../.agents/skills/verify-openagent/SKILL.md), [native performance runbook](../../apps/desktop/test/perf/README.md), [sandbox verification](../007-sandbox-remediation/verification-report.md).

## R5. Keep evidence open until each gate has an observed result

- **Decision**: Use a file inventory, finding records, and revision-scoped verification records; link them from the existing architecture matrix. Record blocked or failed checks using the owner and closure condition. If a finding changes scope, data or interface contracts, reopen the affected Spec Kit gates.
- **Rationale**: The feature targets observed gaps, so the exact list of edits and runtime checks depends on the audit. This plan defines how to decide and where to record results.
- **Alternatives considered**: Treating a checklist or historical check result as a pass would break evidence traceability. Treating a blocked desktop run as an exception would waive a mandatory gate.
- **Sources**: [Constitution](../../.specify/memory/constitution.md#feature-compliance-gates), [shared matrix](../../docs/architecture-coverage.md#feature-011-apps-skill-conformance).
