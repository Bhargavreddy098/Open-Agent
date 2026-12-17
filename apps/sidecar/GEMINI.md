@./AGENTS.md

## OpenAgent Sidecar Backend Normative Guides

- Follow [../../AGENTS.md](../../AGENTS.md) and [./AGENTS.md](./AGENTS.md).
- Activate only the task-relevant skills from `../../.agents/skills/` listed in the Sidecar activation matrix (`openagent-ts-architecture`, `openagent-bun-runtime`, `openagent-bifrost-gateway`, `openagent-sqlite-durability`, `openagent-backend-security`, `openagent-freehand-acp`, `openagent-backend-verification`, plus applicable upstream TypeScript and engineering skills).
- Verify changes with `bun run lint`, `bun run typecheck`, and `bun test`.
