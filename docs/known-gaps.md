# Verified gaps, partial wiring, and risks

This page records remaining discrepancies verified against the current workspace source files. Resolved items from earlier audits (Freehand wiring, HTTP MCP transport, MCP timeouts, global MCP mutex, `SecretStore` `Debug` leak, `redact_secrets` early break, `HookExecuted` no-op, hook trigger selector, Freehand active skill badge, and `.take(60)` skills cap) have been fixed and removed.

## Unwired or partial features

| Area | Location | Actual behavior |
| --- | --- | --- |
| `System` theme | `crates/openagent-theme/src/lib.rs` | `ThemeAppearance::System` falls through to `ThemeMode::Light` in `apply_appearance()`. |
| `ExecutionEnv` pills | `features/chat/src/chat_view.rs` | `Local`, `Worktree`, `Ssh`, and `Cloud` pills mutate local UI state only. |
| Browser `Preview` | `features/inspector/src/inspector_view.rs` | Opens URLs in the external OS browser via `cx.open_url()`; there is no embedded webview. |
| `SideQuestion` | `features/inspector/src/inspector_view.rs`, `apps/desktop/src/app.rs` | Forwards `[Side question] <text>` to the main chat transcript. |
| `AutomationKind::Command` | `apps/desktop/src/app.rs` | Dispatches a prompt asking the LLM to run the command instead of executing directly. |
| Provider selection | `apps/desktop/src/app.rs` | `send_prompt()` uses `providers.first()`; `fetch_models_for_provider()` overwrites the global `models` list; `delete_provider()` leaves `models` populated. |
| Palette navigation | `apps/desktop/src/dialogs/palette.rs` | No Up/Down arrow navigation or highlighted index (`Enter` always runs index `0`). |
| Non-Windows secret persistence | `crates/openagent-runtime/src/secrets.rs` | DPAPI is Windows-only; non-Windows keeps secrets in memory only. |
| OAuth browser flow for remote OpenAI plugins | `crates/openagent-runtime/src/openai_plugins.rs` | Does not run interactive OAuth flows or embed third-party OAuth `client_secret` values; exposes an optional encrypted Bearer token slot instead. |

## Security and robustness findings

| Area | Location | Detail |
| --- | --- | --- |
| Feature shell spawn | `features/inspector/src/inspector_view.rs` | Runs `Command::new("powershell.exe")` / `Command::new("sh")` directly. `scripts/guardrails/arch-check.mjs` scans only for `Command::new("git")`. |
| Feature direct file I/O | `features/inspector/src/inspector_view.rs` | `Editor` uses `std::fs::read_to_string` and `std::fs::write` directly instead of routing through `resolve_contained_path`. |
| Plain secret input fields | `features/settings/src/settings_view.rs`, `extensions_view.rs` | API key and plugin secret inputs do not yet mask typed characters inline (values are still cleared after submit and never echoed back). |
| Git subprocess timeouts | `crates/openagent-runtime/src/git.rs` | `git.rs` commands do not apply wall-clock timeouts (unlike `plugins.rs` and `openai_plugins.rs`). |
| Double `git status` | `crates/openagent-runtime/src/git.rs` | `read_git_inspector_snapshot()` calls `git status --short --branch` and then `read_git_status_full()`, running it twice. |
| `default_data_dir` vs `user_home_dir` | `store.rs`, `skills.rs` | `store.rs` checks `APPDATA` then `HOME`; `skills.rs` checks `USERPROFILE` then `HOME`. |
| `ContextMetrics::default()` | `crates/openagent-protocol/src/models.rs` | Returns `limit_tokens: 0` while serde default is `128_000`. |
| Windows paging file in parallel test builds | Workspace | Running `cargo test --workspace` with default parallelism can fail with `os error 1455` while linking multiple `gpui-kit` test binaries; pass `-j 1` or `-j 2`. |
| Monolithic files | `scripts/guardrails/file-size.mjs` | 13 `.rs` files exceed the 800-line monitor threshold (`freehand.rs`, `app.rs`, `inspector_view.rs`, `settings_view.rs`, `extensions_view.rs`, `chat_view.rs`, `models.rs`, `mcp.rs`, `context.rs`, `tools.rs`, `sidebar.rs`, `store.rs`, `plugins.rs`). |

## Unverified surfaces

- Visual rendering of **Plugins & MCP**, **OpenAI Plugins**, **Skills**, **Hooks**, and Freehand composer badges in both light and dark themes needs an interactive `cargo run -p openagent-desktop` check.
- Cloud-hosted MCP integrations requiring external accounts or tokens (`GitHub`, `GitLab`, `Brave`, `Tavily`, `Figma`, `Linear`, `Notion`, remote `PostgreSQL`) are verified against local stdio/HTTP test servers and prerequisite checks rather than live cloud credentials.
