# Architecture coverage matrix

The [catalog](frontend-architecture.md) supplies the domain, concept name and applicability conditions keyed by stable concept ID. Together with the feature records below it forms one matrix. Keep IDs stable when refining entries. Add a catalog entry for a concern outside the current inventory.

## Recording a feature

At specification, append a subsection named for the full feature directory. Copy the row set below and replace the feature placeholder in its heading. The heading supplies the feature ID for every row. Classify every concept individually, including for backend-only changes. Link to feature-relative decisions and criteria by repository path and anchor. A single decision or test may cover several rows. Historical features have no classifications in this initial ledger.

- **Applicable** requires a scoped, measurable criterion and a planned automated check at specification. During planning link the decision and test strategy. Before closure link delivered source, the actual test and a passing result.
- **Already Satisfied** requires the existing source and guarantee, the criterion it meets and a passing automated check covering this feature. Reconfirm evidence at verification.
- **Not Applicable** requires a concrete scope or boundary fact. Mark unused evidence fields with a dash.
- **Deferred** requires future scope, a reason, an accountable owner and a review trigger. A current guarantee cannot be deferred.

Track delivery separately (planned, implemented, reused, or a dash) and verification separately (pending, passed, failed, or a dash). Pending references are permitted during drafting. At closure, evidence for each applicable or reused guarantee MUST identify the tested revision, command or CI job, result and scope. A checked task or test filename alone cannot establish a pass.

## Row set for a new feature

### Feature: <full feature directory>

| Concept ID | Classification | Rationale | Decision | Delivery status and implementation reference | Measurable criterion | Automated test | Verification status and evidence | Deferred owner and review trigger |
|---|---|---|---|---|---|---|---|---|
| FE01 | | | | | | | | |
| FE02 | | | | | | | | |
| FE03 | | | | | | | | |
| FE04 | | | | | | | | |
| FE05 | | | | | | | | |
| FE06 | | | | | | | | |
| FE07 | | | | | | | | |
| FE08 | | | | | | | | |
| FE09 | | | | | | | | |
| FE10 | | | | | | | | |
| FE11 | | | | | | | | |
| FE12 | | | | | | | | |
| FE13 | | | | | | | | |
| FE14 | | | | | | | | |
| FE15 | | | | | | | | |
| FE16 | | | | | | | | |
| FE17 | | | | | | | | |
| AI01 | | | | | | | | |
| AI02 | | | | | | | | |
| AI03 | | | | | | | | |
| AI04 | | | | | | | | |
| AI05 | | | | | | | | |
| AI06 | | | | | | | | |
| AI07 | | | | | | | | |
| AI08 | | | | | | | | |
| AI09 | | | | | | | | |
| AI10 | | | | | | | | |
| AI11 | | | | | | | | |
| AI12 | | | | | | | | |
| AI13 | | | | | | | | |
| AI14 | | | | | | | | |
| AI15 | | | | | | | | |
| AI16 | | | | | | | | |

## Feature records

Append feature subsections here during specification.

### 008-desktop-brand-foundation

[Feature specification](../specs/008-desktop-brand-foundation/spec.md) and [implementation plan](../specs/008-desktop-brand-foundation/plan.md). Planning artifacts are complete and ready for task generation, subject to the mandatory blocking pre-implementation native performance baseline and visual preview approval gates. Checks below remain planned and unverified.

| Concept ID | Classification | Rationale | Decision | Delivery and implementation | Criterion | Automated check | Verification evidence | Deferred owner and trigger |
|---|---|---|---|---|---|---|---|---|
| FE01 | Applicable | Theme dependency direction changes. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-001 | Check token authority and forbidden imports | Pending | — |
| FE02 | Applicable | Shared controls change appearance. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-002 | Mount and dismiss menu and assert restored focus | Pending | — |
| FE03 | Applicable | Theme and session have distinct owners. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Navigate and assert stable draft | Pending | — |
| FE04 | Applicable | Changing presentation cannot dispatch run actions. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Spy on execution commands during theme change | Pending | — |
| FE05 | Applicable | Frequent transcript updates affect paint cost. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Replay measured delta fixture | Pending | — |
| FE06 | Applicable | Existing consumers must retain typed event behavior. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Replay existing transport fixtures | Pending | — |
| FE07 | Not Applicable | No mutable cached reads are introduced or changed. | — | — | — | — | — | — |
| FE08 | Applicable | Stop remains reachable during active work. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Cancel during resize and check terminal state | Pending | — |
| FE09 | Not Applicable | No new cold routes or long-list delivery requirements. | — | — | — | — | — | — |
| FE10 | Not Applicable | No stored format or hydration behavior changes. | — | — | — | — | — | — |
| FE11 | Not Applicable | No optimistic mutation changes. | — | — | — | — | — | — |
| FE12 | Not Applicable | No background computation added. | — | — | — | — | — | — |
| FE13 | Applicable | Surface lifecycle can leak listeners. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Count subscriptions after ten cycles | Pending | — |
| FE14 | Applicable | All interactive surfaces are affected. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-002 | Keyboard, contrast and reduced-motion fixtures | Pending | — |
| FE15 | Applicable | Restyled diagnostics remain redacted. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Scan fixture outputs for secrets and dependency violations | Pending | — |
| FE16 | Applicable | Stream update latency must be measured. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Compare same-device percentile and redacted failure diagnostics | Pending | — |
| FE17 | Applicable | Presentation spans process and UI boundaries. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-005 | Run offline fixtures and mandatory gates | Pending | — |
| AI01 | Applicable | Streaming text and interrupted states are restyled. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Assert exact ordered text and terminal reason | Pending | — |
| AI02 | Applicable | Fast deltas stress presentation throughput. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Replay 1000 deltas and compare latency | Pending | — |
| AI03 | Applicable | Presentation must retain event order. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Compare ordered transcript to fixture | Pending | — |
| AI04 | Applicable | Running and terminal indicators change. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Exercise success, abort and interruption | Pending | — |
| AI05 | Applicable | Message and technical content styling changes. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Compare message identities, order and usage | Pending | — |
| AI06 | Applicable | Navigation must preserve active context. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Leave and return during generation | Pending | — |
| AI07 | Not Applicable | No multi-agent concurrency or scheduling changes. | — | — | — | — | — | — |
| AI08 | Applicable | Permission and tool states must retain meaning. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Compare allowed and denied fixture outcomes on existing surfaces | Pending | — |
| AI09 | Not Applicable | File synchronization and editor writes outside scope. | — | — | — | — | — | — |
| AI10 | Not Applicable | No terminal transport, execution or buffer changes. | — | — | — | — | — | — |
| AI11 | Not Applicable | Only existing diff appearance in scope; no large-document handling changes. | — | — | — | — | — | — |
| AI12 | Not Applicable | No checkpoint or recovery semantics change. | — | — | — | — | — | — |
| AI13 | Not Applicable | No capability discovery changes. | — | — | — | — | — | — |
| AI14 | Not Applicable | No sandbox lifecycle contract or synchronization changes. | — | — | — | — | — | — |
| AI15 | Applicable | Generated content must remain inert through restyling. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Render inert markup and assert zero execution commands | Pending | — |
| AI16 | Not Applicable | No runtime quota, accounting or telemetry changes. | — | — | — | — | — | — |
