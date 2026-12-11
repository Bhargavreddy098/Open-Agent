# Quickstart Validation Guide: Feature 05 Hardening (`005-chat-auth-hardening`)

**Feature**: `005-chat-auth-hardening` | **Date**: 2026-12-08

## Prerequisites

- Bun (`bun --version`)
- Dependencies installed (`bun install`)
- No live API keys required (all verification runs offline against deterministic mocks and local servers)

## Validation Gates

Run all mandatory quality gates from the repository root:

```powershell
bun run typecheck
bun run lint
bun test
bun run --cwd apps/desktop build
```

## Offline Verification Scenarios

1. **Chat Media-Type Normalization (`packages/ai` & `apps/desktop`)**:
   - Execute `packages/ai` and `apps/desktop` unit tests verifying that compiled requests and outbound JSON POSTs send a single normalized `Content-Type: application/json` header and valid UTF-8 JSON (including multibyte characters), and succeed against a strict mock server that rejects non-`application/json` requests with `HTTP 415`.
2. **Credential Origin Security (`apps/sidecar`)**:
   - Execute sidecar chat route tests verifying `POST /v1/chat/stream` with a stored provider connection rejects any per-request `baseURL` (whether matching or differing) with `400 INVALID_REQUEST` before touching stored secrets or issuing outbound requests.
3. **OAuth Cancellation & App-Level Auth Tracking (`apps/sidecar` & `apps/desktop`)**:
   - Execute sidecar auth workflow/route tests verifying `POST /v1/providers/:providerId/oauth/cancel` enforces Bearer auth and Origin checks, invalidates pending flows, closes the loopback listener, rejects late callbacks, preserves existing vault secrets, and restores `priorStatus`.
   - Execute desktop provider UI tests verifying OAuth cancel calls `/oauth/cancel`, and closing Settings (`Back to Chat`) or switching providers preserves active OAuth/Device Code polling and resumes seamlessly on reopen.
4. **Interrupted Stream Detection & Provenance (`apps/desktop`)**:
   - Execute chat session and chat streaming tests verifying `STREAM_INTERRUPTED` is surfaced on missing `finish`, abrupt EOF, and network disconnects (preserving partial text), while intentional `Stop` / `Esc` / `New Chat` aborts cleanly; verify immutable `AssistantMessageMetadata` caption rendering and disabled model picker during active streaming.
5. **Provider Load Status, Single-Flight Catalogs, Pure Aliases & Manual Selection (`apps/desktop`)**:
   - Execute desktop tests verifying `ProviderLoadStatus === "error"` renders distinct Astryx error + Retry UI in Chat and Settings, single-flight catalog sharing, forced-refresh supersession, stale-request `undefined` returns on disconnect/plugin removal/sidecar restart, pure alias persistence with failure warning, and preserved manual provider selection across Settings navigation.
6. **UI Contract Alignment (`specs/005-swiss-workbench-ui/`)**:
   - Verify [ui-surface-contract.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/005-swiss-workbench-ui/contracts/ui-surface-contract.md) and companion Feature 05 docs match the two-column Settings Models workbench with Provider Dropdown (`SET-L02` updated, zero `220px` roster contradictions).
