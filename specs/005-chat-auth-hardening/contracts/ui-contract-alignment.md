# Contract: Feature 05 UI Surface & Spec Alignment

**Feature**: `005-chat-auth-hardening` | **Date**: 2026-12-08

## Scope of Documentation Alignment (`specs/005-swiss-workbench-ui/`)

The desktop UI intentionally uses a **two-column Settings Models workbench** (`220px` left settings rail + fluid detail pane capped at `640px` containing a `Selector` Provider Dropdown) rather than a three-column layout with a `220px` provider roster. The following documents in `specs/005-swiss-workbench-ui/` MUST be updated without reverting the UI:

1. `specs/005-swiss-workbench-ui/contracts/ui-surface-contract.md`:
   - **§3 Settings Workbench Geometry**: Replace the 3-column ASCII diagram with the 2-column diagram (`220px` rail + fluid detail pane with Provider Dropdown, form grid capped at `640px`).
   - **`SET-L02`**: Replace "On `Models`, the provider roster width is exactly `220px`" with the intentional Provider Dropdown selector rule inside the `Models` detail pane (`Selector` width aligned with the `640px` form grid; two-column workbench across all Settings tabs).
   - **`SET-L06`**: Update to describe Provider Dropdown options showing status dot + text status + display name + fetched model count, and initial auto-selection of the first connected provider (or first entry) preserved across navigation once manually selected.
   - **§5.2 Component Mapping**: Replace `Provider roster | List + ListItem` with `Provider selector | Selector`.
   - **§7 Test Obligations**: Keep test expectations aligned with two-column Settings Models + Provider Dropdown.
2. `specs/005-swiss-workbench-ui/contracts/provider-settings-contract.md`:
   - Update `PS-01`–`PS-05` to reference Provider Dropdown selection and App-owned manual selection persistence, plus `POST /v1/providers/:providerId/oauth/cancel` in OAuth cancel behavior (`§5`, `PS-18`), and App-level auth session tracking (`PSA-04`, `PSA-07`).
3. `specs/005-swiss-workbench-ui/contracts/chat-session-contract.md`:
   - Align with `STREAM_INTERRUPTED` error taxonomy, `AssistantMessageMetadata` provenance caption, and disabled model picker while streaming.
4. `specs/005-swiss-workbench-ui/spec.md`, `data-model.md`, `quickstart.md`, `plan.md`, and `tasks.md`:
   - Update references from "three-column grid / `220px` provider roster" to "two-column Settings workbench with Provider Dropdown" so acceptance criteria and layout descriptions have zero contradiction.
