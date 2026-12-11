# Data Model: Apps Skill Conformance

These entities describe review and evidence artifacts for the feature. Existing application schemas and ownership are documented in the [ownership registry](../../docs/architecture/ownership.json) and linked [runtime contracts](contracts/conformance.md#dependency-and-runtime-contracts).

| Entity | Required fields | Relationships and validation |
| --- | --- | --- |
| Baseline | Baseline ID, capture date, commit/worktree or SHA-256 manifest identity, source path list, classification rules, observed check results | One baseline has one review entry per unique repository-relative path under `apps/`. Each bulk output rule retains its covered paths. Candidate verification records refer to the baseline they compare. |
| Review entry | Baseline ID, path, owner layer, file classification, applied rule/skill or repo fallback, outcome, evidence reference | First-party code/config/support has an outcome of `conforming`, `verified gap`, or `blocked`. A verified gap links at least one finding. A blocked entry must name an owner, reason, and closure condition. Generated outputs identify the owning source where applicable. |
| Finding | Finding ID, file and line/range, owner, applicable rule, reproducible observation, affected contract and criteria, status | A finding links one or more review entries and one or more checks. A correction links the changed source and regression evidence to the finding. Redact secrets and private diagnostics. |
| Verification record | Record ID, subject, baseline and tested revision IDs, check kind, exact command or inspection, environment, scope, outcome, evidence reference; owner and closure condition when blocked | Use `pending`, `passed`, `failed`, or `blocked`. A pass requires an observed result for the stated scope. Baseline, mocked, and native checks have distinct evidence scopes. |

## State Transitions

- A review entry starts pending review and then takes one of its required outcomes. A blocked entry returns to review when its closure condition is met.
- A finding starts open when reproducible, advances to corrected once an edit is linked, and closes when its reproduction and required regression checks pass on the delivered revision. Failed or unavailable checks keep it open.
- A verification record starts pending. It moves to passed or failed after execution, or blocked when prerequisites prevent execution. Reruns produce new records so the baseline and previous result remain traceable.

## Runtime Data Invariants

Desktop draft and view projection stay with the session UI. Sidecar lifecycle owns authoritative conversation/run state, ordered events, approvals, and checkpoints. The shell holds native credentials and the sidecar session token. Keep compatible identities, persisted records, cancellation/terminal transitions, and the existing redaction behavior. No new runtime entities or schema migration are designed.
