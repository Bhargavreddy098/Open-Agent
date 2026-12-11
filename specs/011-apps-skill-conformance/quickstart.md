# Quickstart: Validate Apps Skill Conformance

Run from the repository root in PowerShell. Use the supported Windows desktop environment with Bun, Rust/Cargo, installed workspace dependencies, and Tauri v2/WebView2. Use a disposable data directory and a temporary fixture connection for native verification. Record the baseline and candidate identities in the feature evidence.

## 1. Inventory and Baseline

1. Enumerate every file under `apps/` including hidden files. Preserve the path list, classify generated/output directories by their covered paths, and record owner, rule, and outcome for each first-party input. Verify SC-001 by comparing the captured path set with the inventory for zero missing, duplicate, or extra entries and checking required fields by classification. If Git metadata is unavailable, use an ordered manifest and SHA-256 of first-party inputs. Follow [review record requirements](data-model.md).
2. Review the [dependency rules](contracts/conformance.md#dependency-and-runtime-contracts), root and local agent instructions, and applicable local skills. Record tool failures with their cause and preserve the source baseline before a correction.
3. Run the project checks below. Use actual scope and rule assertions for dependency evidence. `bun run scripts/architecture/check.ts --json` may confirm checker availability, but the current source returns an empty report. Use scoped manifest/import review, lint, and automated assertions for applicable edges that lack working coverage. The existing resolver and cycle helpers are candidates for reuse with explicit coverage checks.

```powershell
bun run typecheck
bun run build:types
bun run lint
bun run --cwd packages/ai test
bun run --cwd apps/sidecar test
bun run --cwd apps/desktop test
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
```

Expect deterministic fixture results without live provider keys. Run the Desktop suite from its workspace so Bun loads its setup file. If an existing failure or environment blocks a command, record the specific failure and keep the required gate open.

## 2. Check Affected Boundaries

1. Reproduce every verified finding, then rerun its check on the candidate. Select owning test suites and public workflow checks from the [matrix evidence map](contracts/conformance.md#matrix-evidence-map). Confirm success, invalid input, and cancellation or cleanup as applicable.
2. For sidecar process and HTTP/SSE changes, run the existing isolated harness:

```powershell
bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-proof"
```

Expect a real loopback readiness handshake, authenticated health, provider and streaming success, and the harness's cancellation and rejection checks. Check the harness proof for the claimed scenarios. For an affected real sandbox backend, follow the existing [sandbox quickstart](../007-sandbox-remediation/quickstart.md) and record platform/backend separately from offline sandbox fixtures.
3. For Desktop UI changes, inspect the installed Astryx component entries before editing. After the changes, require a passing Desktop bundle and design-system doctor result:

```powershell
bunx @astryxdesign/cli component --list
bun run --cwd apps/desktop build
bunx @astryxdesign/cli doctor --built apps/desktop/dist
```

Use the same CLI to inspect each affected component's props, state contract, and accessibility guidance.

## 3. Verify Real Desktop Behavior

1. Use separate terminals for the deterministic upstream, Desktop dev server, and Tauri app. Check ports 4010 and 1420 are free for these services or already owned by this verification run. The Tauri config points to the Vite URL but does not start Vite itself.

```powershell
# Terminal 1: mock provider, wait for mock-upstream-ready.
bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --mode=mock-upstream --port=4010

# Terminal 2: Vite for the Tauri devUrl.
bun run --cwd apps/desktop dev

# Terminal 3: native Desktop and its authenticated sidecar.
$env:OPENAGENT_ENABLE_FIXTURE_TOOL = '1'
$env:OPENAGENT_DATA_DIR = Join-Path ([IO.Path]::GetTempPath()) ('openagent-conformance-' + [guid]::NewGuid())
bun run --cwd apps/desktop tauri dev
```

2. Follow [verify-openagent §7.4](../../.agents/skills/verify-openagent/SKILL.md#74-native-tauri-desktop-ui-verification-persistent-mock-upstream--manual-or-uia-check). In the native window, confirm Sidecar Ready, use a unique temporary fixture plugin/connection, and exercise affected Settings, Chat, Agent, and native restart/disconnect flows. Expect fixture model discovery, UTF-8 streamed text, correct terminal state, and a settled tool row after Stop or Escape where applicable. Verify fixture-only tooling is rejected with its flag unset. Clean up only this run's temporary fixture connection and processes.
3. For affected UI, record keyboard completion, focus restoration, contrast, 200% text scaling, reduced motion, and console/page errors. Measure the actual CSS viewport for the configured 1024×720 startup and compact/standard references 1280×720 and 1440×900 as applicable.
4. Repeat the fixed-stream cancellation scenario ten times for an affected chat path. Use native observations for visible updates and scroll/control geometry and instrumented fixtures for zero retained subscriptions. For covered input-to-frame latency, follow the [existing WPR capture runbook](../../apps/desktop/test/perf/README.md) and compare matching workloads. If required capture or the native window is inaccessible, keep the affected gate open with ownership and a rerun condition.
5. Link the tested revision, exact method, result, and artifacts for each affected concept in the [shared matrix](../../docs/architecture-coverage.md#feature-011-apps-skill-conformance). Record sidecar approval results at the API boundary. A Desktop workflow requires evidence from its actual WebView2 runtime.
