# OpenAgent — premium frontend refresh

Prepared from the supplied `src.zip`, not an older GitHub snapshot. The archive includes a complete replacement `src/` and one additive test file under `test/`. It does not include or modify the Sidecar, AI SDK, Rust/Tauri files, dependency manifests, credentials, or user data.

## Install on Windows

Stop the desktop development process. From the OpenAgent repository root, with this archive saved in Downloads, run in PowerShell:

```powershell
$archive = Join-Path $env:USERPROFILE 'Downloads\openagent-premium-frontend.zip'
$stage = Join-Path $env:TEMP ('openagent-ui-' + [guid]::NewGuid().ToString('N'))
$backup = Join-Path $env:USERPROFILE ('openagent-src-backup-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
Expand-Archive -LiteralPath $archive -DestinationPath $stage
Copy-Item -LiteralPath '.\apps\desktop\src' -Destination $backup -Recurse
Copy-Item -Path "$stage\src\*" -Destination '.\apps\desktop\src' -Recurse -Force
Copy-Item -LiteralPath "$stage\test\premium-ui.test.tsx" -Destination '.\apps\desktop\test\premium-ui.test.tsx' -Force
Write-Host "Backup: $backup"
```

If you saved the ZIP elsewhere, update `$archive` first. No existing test files are replaced; the original assets are preserved because their consumers outside the uploaded source cannot be ruled out. Review `git diff` before committing.

## Design changes

- Chat: refined rail, branded welcome state, clearer hierarchy and message styling, composer surface, current-model branding and bounded model picker labels. Existing send, stop, streaming, agent tool events and selection handlers remain intact.
- Settings: provider-first navigation, responsive master/detail panel, searchable provider and model catalogs, grouped connected/available/additional-setup entries, independent scroll areas on wide windows, credential form and lifecycle actions.
- Provider marks: 23 bundled SVG assets mapped to 24 catalog provider IDs (OpenCode Go and Zen share a brand). Custom and uncovered providers get an initials tile rather than an invented logo. Brand lookup uses the real provider ID, never the editable alias or the connection ID. No remote logo requests. Asset notices are in `src/assets/providers/LICENSE.txt`.
- Appearance: actual light/dark/system preference applied to the root Astryx Theme; only the non-secret enum is persisted. Storage errors are surfaced.
- Runtime diagnostics: structured status and information cards.
- Cleanup: removed template-only Profile, Login & security, Billing, Notifications, Language & region, Privacy, Connected apps and Developer panels, fabricated account defaults, fake shortcut remapping, unimplemented preference state, unused settings glyphs, duplicate provider controls and unused props forwarded to the Models tab. Shortcuts now describe implemented bindings. Retained public alias compatibility and existing application/transport interfaces.

## Verification

Run from the repository root:

```powershell
bun run --cwd apps/desktop typecheck
bun test apps/desktop/test/premium-ui.test.tsx
bun test apps/desktop/test/provider-ui.test.tsx apps/desktop/test/workbench-layout.test.tsx
bun test apps/desktop/test
bun run lint
bun run --cwd apps/desktop build
bun run typecheck
bun test
```

The added test covers known-logo rendering, fallback safety, theme storage parsing and the real settings registry. Existing tests have not been modified. Full `bun test` still includes the existing credential-dependent live inference tests; use your valid test configuration as before.

Then launch the existing desktop development workflow (with the existing authenticated gateway configuration in the same terminal) and check Models & Providers. Test a connected and a custom provider, model search, Chat/Agent switching, streaming cancellation, keyboard navigation, key rotation/disconnect/recovery, and dark/light/system appearance. Check wide and narrow windows and verify the theme survives a restart. Do not paste credentials into logs.

## Verification status and limitations

The uploaded archive contains frontend source only. In the preparation environment, 55 TypeScript/TSX files were parsed and transpiled with the installed TypeScript compiler; relative imports, selected architecture/lint rules, and 23 SVG XML files were checked; 7 direct appearance-parser assertions passed. This is not a substitute for full typechecking or runtime tests. Bun, Astryx dependencies, the complete local repository, and Tauri/WebView2 were not available. The new Bun test, full build, full repository lint/architecture gates, existing regression suite, and real visual/runtime checks remain to be executed locally. The repository-specific component CLI was unavailable. No screenshot or visual conformance claim is made. Existing API key support limits and gateway bootstrap configuration remain unchanged. No claim is made that every provider has an official mark or that every advertised provider can connect using a simple API key.

## GPUI Kit Migration Path Separation

- **Legacy Default (`apps/desktop/src/`, `apps/desktop/src-tauri/`)**: Remains the active default desktop application through Phase 8 of [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../../docs/OpenAgent-GPUI-Kit-Migration-Plan.md). All Astryx, Tauri v2, and TypeScript protections remain enforced until Phase 9 cutover.
- **Native Target (`apps/desktop/native/`, Phase 2+)**: Separate native Rust binary built exclusively on `gpui-kit` (no React, Vite, Tailwind, Astryx, Tauri, WebView2, or standalone `gpui-component`). See [apps/desktop/AGENTS.md](AGENTS.md) for mandatory normative guide reading and verification requirements.
