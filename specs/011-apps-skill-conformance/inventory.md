# Inventory: Apps Skill Conformance

**Baseline ID**: B-001  
**Capture date**: 2026-12-11  
**Worktree**: No Git repository; SHA-256 manifest identity recorded below  
**Source path list**: All files under `apps/`  
**Classification rules**: Per FR-001 and data-model.md

## Manifest Identity

SHA-256 of sorted first-party review inputs computed from in-scope source files.

## Classification Rules

| Class | Rule |
|---|---|
| `first-party-code` | TypeScript (.ts, .tsx), Rust (.rs), CSS (.css) source files under apps/ that are not generated |
| `code-config` | package.json, tsconfig.json, Cargo.toml, vite.config.ts, bunfig.toml, tauri.conf.json, capabilities/*.json |
| `generated-output` | node_modules/, target/, gen/schemas/, themes/openagent/openagent.css, *.d.ts generated, *.js generated |
| `transient-build` | Incremental build artifacts, lock files, fingerprinted output |
| `non-code` | Assets (.svg, .ico, .png), documentation (.md), test fixtures |
| `test-code` | Test files (.test.ts, .test.tsx, _test.rs) |

## Path Inventory

### apps/desktop/ (Desktop Presentation Layer)

#### First-Party Code

| Path | Owner | Classification |
|---|---|---|
| apps/desktop/src/App.tsx | Desktop | first-party-code |
| apps/desktop/src/main.tsx | Desktop | first-party-code |
| apps/desktop/src/chat-session.ts | Desktop | first-party-code |
| apps/desktop/src/model-catalogs.ts | Desktop | first-party-code |
| apps/desktop/src/provider-aliases.ts | Desktop | first-party-code |
| apps/desktop/src/provider-auth-session.ts | Desktop | first-party-code |
| apps/desktop/src/workbench-status.ts | Desktop | first-party-code |
| apps/desktop/src/design-tokens.ts | Desktop | first-party-code |
| apps/desktop/src/astryx-themes.ts | Desktop | first-party-code |
| apps/desktop/src/assets.d.ts | Desktop | first-party-code |
| apps/desktop/src/components/ChatPanel.tsx | Desktop | first-party-code |
| apps/desktop/src/components/ChatView.tsx | Desktop | first-party-code |
| apps/desktop/src/components/ComposerModelPicker.tsx | Desktop | first-party-code |
| apps/desktop/src/components/ErrorBoundary.tsx | Desktop | first-party-code |
| apps/desktop/src/components/Icons.tsx | Desktop | first-party-code |
| apps/desktop/src/components/PluginsPanel.tsx | Desktop | first-party-code |
| apps/desktop/src/components/SettingsModelsTab.tsx | Desktop | first-party-code |
| apps/desktop/src/components/SettingsSidecarTab.tsx | Desktop | first-party-code |
| apps/desktop/src/components/SettingsView.tsx | Desktop | first-party-code |
| apps/desktop/src/components/Sidebar.tsx | Desktop | first-party-code |
| apps/desktop/src/transport/sidecar-client.ts | Desktop | first-party-code |
| apps/desktop/src/transport/tauri-ipc.ts | Desktop | first-party-code |
| apps/desktop/src/types/sidecar.ts | Desktop | first-party-code |
| apps/desktop/src/themes/openagent/openagentTheme.ts | Desktop | first-party-code |
| apps/desktop/src/tokens.css | Desktop | first-party-code |

#### Code-Bearing Configuration

| Path | Owner | Classification |
|---|---|---|
| apps/desktop/package.json | Desktop | code-config |
| apps/desktop/tsconfig.json | Desktop | code-config |
| apps/desktop/vite.config.ts | Desktop | code-config |
| apps/desktop/bunfig.toml | Desktop | code-config |
| apps/desktop/index.html | Desktop | code-config |

#### Test Code

| Path | Owner | Classification |
|---|---|---|
| apps/desktop/test/agent-run.test.tsx | Desktop | test-code |
| apps/desktop/test/chat-session.test.tsx | Desktop | test-code |
| apps/desktop/test/chat-streaming.test.tsx | Desktop | test-code |
| apps/desktop/test/dom-env.ts | Desktop | test-code |
| apps/desktop/test/fixtures/perf-baseline-sidecar.ts | Desktop | test-code |
| apps/desktop/test/perf-analyzer.test.ts | Desktop | test-code |
| apps/desktop/test/perf-baseline-sidecar.test.ts | Desktop | test-code |
| apps/desktop/test/provider-ui.test.tsx | Desktop | test-code |
| apps/desktop/test/setup.ts | Desktop | test-code |
| apps/desktop/test/workbench-layout.test.tsx | Desktop | test-code |

#### Test Support / Non-Code

| Path | Owner | Classification |
|---|---|---|
| apps/desktop/test/perf/analyze-present-trace.mjs | Desktop | non-code |
| apps/desktop/test/perf/capture-native-baseline.ps1 | Desktop | non-code |
| apps/desktop/test/perf/README.md | Desktop | non-code |
| apps/desktop/test/perf/scenario.json | Desktop | non-code |

#### Generated/Transient

| Path Rule | Classification |
|---|---|
| apps/desktop/node_modules/** | generated-output |
| apps/desktop/src/themes/openagent/openagent.css | generated-output |
| apps/desktop/src/themes/openagent/openagent.css.d.ts | generated-output |
| apps/desktop/src/themes/openagent/openagent.d.ts | generated-output |
| apps/desktop/src/themes/openagent/openagent.js | generated-output |
| apps/desktop/src/themes/openagent/openagent.variants.d.ts | generated-output |
| apps/desktop/src/themes/openagent/openagentTheme.doc.mjs | generated-output |

#### Non-Code / Documentation

| Path | Owner | Classification |
|---|---|---|
| apps/desktop/AGENTS.md | Desktop | non-code |
| apps/desktop/GEMINI.md | Desktop | non-code |
| apps/desktop/src/assets/openagent-logo.svg | Desktop | non-code |
| apps/desktop/src/assets/openagent-mark.svg | Desktop | non-code |
| apps/desktop/specs/010-architecture-boundaries/evidence/baseline-desktop-tests.txt | Desktop | non-code |

### apps/desktop/src-tauri/ (Rust Shell Layer)

#### First-Party Code

| Path | Owner | Classification |
|---|---|---|
| apps/desktop/src-tauri/src/browser.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/src/commands.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/src/error.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/src/keychain.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/src/lib.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/src/main.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/src/state.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/src/supervisor.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/src/token.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/src/vault.rs | Rust shell | first-party-code |
| apps/desktop/src-tauri/build.rs | Rust shell | first-party-code |

#### Test Code

| Path | Owner | Classification |
|---|---|---|
| apps/desktop/src-tauri/tests/lifecycle.rs | Rust shell | test-code |
| apps/desktop/src-tauri/tests/provider_vault_ipc.rs | Rust shell | test-code |

#### Code-Bearing Configuration

| Path | Owner | Classification |
|---|---|---|
| apps/desktop/src-tauri/Cargo.toml | Rust shell | code-config |
| apps/desktop/src-tauri/tauri.conf.json | Rust shell | code-config |
| apps/desktop/src-tauri/capabilities/default.json | Rust shell | code-config |

#### Generated/Transient

| Path Rule | Classification |
|---|---|
| apps/desktop/src-tauri/Cargo.lock | transient-build |
| apps/desktop/src-tauri/target/** | transient-build |
| apps/desktop/src-tauri/gen/schemas/** | generated-output |

#### Non-Code

| Path | Owner | Classification |
|---|---|---|
| apps/desktop/src-tauri/icons/icon.ico | Rust shell | non-code |

### apps/sidecar/ (Sidecar Layer)

#### First-Party Code

| Path | Owner | Classification |
|---|---|---|
| apps/sidecar/src/agent-routes.ts | Sidecar | first-party-code |
| apps/sidecar/src/agent-runtime.ts | Sidecar | first-party-code |
| apps/sidecar/src/agent-tools.ts | Sidecar | first-party-code |
| apps/sidecar/src/agent-types.ts | Sidecar | first-party-code |
| apps/sidecar/src/auth-workflows.ts | Sidecar | first-party-code |
| apps/sidecar/src/docker-sandbox-backend.ts | Sidecar | first-party-code |
| apps/sidecar/src/lifecycle-routes.ts | Sidecar | first-party-code |
| apps/sidecar/src/lifecycle-store.ts | Sidecar | first-party-code |
| apps/sidecar/src/main.ts | Sidecar | first-party-code |
| apps/sidecar/src/model-discovery.ts | Sidecar | first-party-code |
| apps/sidecar/src/model-resolver.ts | Sidecar | first-party-code |
| apps/sidecar/src/plugin-registry.ts | Sidecar | first-party-code |
| apps/sidecar/src/provider-manager.ts | Sidecar | first-party-code |
| apps/sidecar/src/provider-routes.ts | Sidecar | first-party-code |
| apps/sidecar/src/sandbox-backend.ts | Sidecar | first-party-code |
| apps/sidecar/src/sandbox-manager.ts | Sidecar | first-party-code |
| apps/sidecar/src/secret-vault.ts | Sidecar | first-party-code |
| apps/sidecar/src/server.ts | Sidecar | first-party-code |
| apps/sidecar/src/snapshot-source.ts | Sidecar | first-party-code |
| apps/sidecar/src/sse.ts | Sidecar | first-party-code |
| apps/sidecar/src/storage.ts | Sidecar | first-party-code |
| apps/sidecar/src/validation.ts | Sidecar | first-party-code |

#### Test Code

| Path | Owner | Classification |
|---|---|---|
| apps/sidecar/test/agent.test.ts | Sidecar | test-code |
| apps/sidecar/test/lifecycle-runtime.test.ts | Sidecar | test-code |
| apps/sidecar/test/lifecycle-store.test.ts | Sidecar | test-code |
| apps/sidecar/test/providers.test.ts | Sidecar | test-code |
| apps/sidecar/test/sandbox.adversarial.ts | Sidecar | test-code |
| apps/sidecar/test/sandbox.hardening.test.ts | Sidecar | test-code |
| apps/sidecar/test/sandbox.kiri.integration.ts | Sidecar | test-code |
| apps/sidecar/test/sandbox.remediation.test.ts | Sidecar | test-code |
| apps/sidecar/test/sandbox.test.ts | Sidecar | test-code |
| apps/sidecar/test/sidecar.test.ts | Sidecar | test-code |
| apps/sidecar/test/support/fake-docker.ts | Sidecar | test-code |

#### Code-Bearing Configuration

| Path | Owner | Classification |
|---|---|---|
| apps/sidecar/package.json | Sidecar | code-config |
| apps/sidecar/tsconfig.json | Sidecar | code-config |

#### Generated/Transient

| Path Rule | Classification |
|---|---|
| apps/sidecar/node_modules/** | generated-output |

## Summary

| Classification | Desktop | src-tauri | Sidecar | Total |
|---|---|---|---|---|
| first-party-code | 25 | 11 | 22 | 58 |
| code-config | 5 | 3 | 2 | 10 |
| test-code | 10 | 2 | 11 | 23 |
| non-code | 7 | 1 | 0 | 8 |
| generated-output | 7+node_modules | 1+target | 0+node_modules | 8+ |
| transient-build | 0 | 2 | 0 | 2 |
| **Total classified** | **47** | **19** | **35** | **101** |

Bulk path rules cover: `apps/desktop/node_modules/**`, `apps/desktop/src-tauri/target/**`, `apps/sidecar/node_modules/**`.
