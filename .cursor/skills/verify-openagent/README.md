# verify-openagent

Verification skill for the OpenAgent application.

## Quick Start

```bash
# Run all verification checks
bun run .cursor/skills/verify-openagent/run-verification.ts

# Run specific checks
bun run .cursor/skills/verify-openagent/run-verification.ts --sdk --sidecar
bun run .cursor/skills/verify-openagent/run-verification.ts --rust
bun run .cursor/skills/verify-openagent/run-verification.ts --typecheck --lint
```

## Feature Map

See [features/README.md](features/README.md) for the list of verified features.

## Maintenance

```bash
# Audit current feature coverage
bun run .cursor/skills/verify-openagent/maintain-verification.ts audit

# Validate all verification scripts
bun run .cursor/skills/verify-openagent/maintain-verification.ts validate

# Add new feature
bun run .cursor/skills/verify-openagent/maintain-verification.ts add-feature <name>
```

## Evidence Output

All verification artifacts are written to `artifacts/verification-output/`:

```
artifacts/verification-output/
├── typecheck.txt
├── lint.txt
├── sdk-tests.json
├── sidecar-tests.json
├── desktop-tests.json
├── rust-fmt.txt
├── rust-clippy.txt
├── rust-tests.txt
├── all-tests.json
└── all-tests.txt
```

## Prerequisites

- Bun v1.1+
- Rust toolchain with `tauri-cli`
- Visual Studio Build Tools (Windows)
- `bun install` completed in repo root