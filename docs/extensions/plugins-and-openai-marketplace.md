# Plugins, catalog, and OpenAI marketplace

Reference for unified plugin management in `crates/openagent-runtime/src/plugins.rs` (929 lines), `plugin_catalog.rs` (204 lines), `openai_plugins.rs` (351 lines), and `plugins/catalog.json`.

For MCP transports and tool dispatch, see [`mcp.md`](mcp.md). For `SKILL.md` discovery and `load_skill`, see [`skills-hooks-memory.md`](skills-hooks-memory.md).

## Single runtime model

Plugins and MCP servers share one persistence store, one connection pool, and one tool dispatcher.

- Every plugin owns zero or more `McpServerConfig` entries (tagged with `plugin_id`), optional `skills/`, and optional `hooks`.
- Standalone MCP servers added directly in **Settings -> Plugins & MCP** have `plugin_id: None`.
- **Settings -> Plugins & MCP** renders both installed plugins (excluding `OpenAiMarketplace` entries) and standalone servers under one **Installed & Servers** tab, plus the 11-category **Catalog** tab.
- **Settings -> OpenAI Plugins** renders only entries synced from `https://github.com/openai/plugins.git` and installs them into the same `LocalStore`, `McpConnectionPool`, and `FreehandExtensions` runtime.

## Supported plugin manifest formats

`load_plugin_manifest(plugin_dir)` checks these paths in order:

1. `.openagent-plugin/plugin.json`
2. `.codex-plugin/plugin.json`
3. `.claude-plugin/plugin.json`
4. `plugin.json`

It also reads companion files when present:

- `.mcp.json` (array or map format under `mcpServers`) when the manifest does not already declare servers.
- `hooks.json` (nested `{ "hooks": { "PostToolUse": [{ "matcher", "hooks": [{ "type": "command", "command" }] }] } }`) when the manifest does not already declare hooks. Bundled plugin hooks start disabled until `PluginPermissionPolicy::allow_shell_hooks` is enabled.

For Codex manifests (`.codex-plugin/plugin.json`), `parse_manifest_json()` reads `interface.displayName`, `interface.shortDescription`, `interface.category`, `author.name`, and string path `mcpServers: "./.mcp.json"`.

## Curated offline catalog (`plugins/catalog.json`)

`load_bundled_catalog()` embeds `plugins/catalog.json` via `include_str!` so the catalog works offline with zero startup network calls.

The catalog covers 11 categories with real MCP server definitions:

| Category | Entries | Transport | Prerequisites / Credentials |
| --- | --- | --- | --- |
| GitHub | `github` | Stdio (`npx`) | `GITHUB_PERSONAL_ACCESS_TOKEN` |
| GitLab | `gitlab` | Stdio (`npx`) | `GITLAB_PERSONAL_ACCESS_TOKEN`, optional `GITLAB_API_URL` |
| Web Search | `brave-search`, `tavily-search` | Stdio (`npx`) | `BRAVE_API_KEY` or `TAVILY_API_KEY` |
| Web Fetch | `web-fetch` | Stdio (`uvx`) | `uvx` |
| Browser Automation | `playwright` | Stdio (`npx`) | `npx` |
| Filesystem | `filesystem` | Stdio (`npx`) | `npx` |
| Databases | `sqlite`, `postgres` | Stdio (`uvx` / `npx`) | `DATABASE_URL` for PostgreSQL |
| APIs | `http-api` | Streamable HTTP | URL after install, optional `API_BEARER_TOKEN` |
| Docker | `docker` | Stdio (`uvx`) | `uvx`, `docker` |
| Figma | `figma` | Stdio (`npx`) | `FIGMA_API_KEY` |
| Project Management | `linear`, `notion` | HTTP / Stdio (`npx`) | `LINEAR_API_KEY` or `NOTION_TOKEN` |

`check_plugin_prerequisites_cached()` checks host executables on `PATH` (including Windows `PATHEXT`) and checks required secrets in `SecretStore` or process environment variables. It never reports missing binaries or missing required credentials as ready.

## OpenAI Plugins marketplace (`openai_plugins.rs`)

`OPENAI_PLUGINS_REPO_URL` points to `https://github.com/openai/plugins.git`.

- Full checkout fails on Windows with `Filename too long` due to deep nested paths.
- `sync_openai_marketplace_repo(data_dir)` runs a sparse clone with `-c core.longpaths=true`, `--depth 1`, `--filter=blob:none`, and `--sparse`, checking out only `.agents/plugins`. Subsequent refreshes run `fetch --depth 1` and `reset --hard FETCH_HEAD`.
- `load_openai_marketplace_entries(data_dir)` reads `.agents/plugins/marketplace.json` offline after sync and overlays `.codex-plugin/plugin.json` metadata for checked-out plugins.
- `install_openai_plugin(store, plugin_name)` runs `git -c core.longpaths=true sparse-checkout add plugins/<name>`, parses the manifest via `load_plugin_manifest()`, and installs via the shared `install_staged_from_dir()` atomic helper with `PluginSource::OpenAiMarketplace`.
- Third-party OAuth `client_secret` values from upstream `.mcp.json` files are not copied into the repository. HTTP servers without inline `secret_env_refs` receive an optional `<NAME>_API_TOKEN` slot mapped to `Authorization: Bearer ${...}` in `SecretStore`.

## Lifecycle and safety invariants

- `validate_plugin_id()` rejects empty values, leading or trailing dots or whitespace, `..`, and non-ASCII-safe characters.
- `install_staged_from_dir()` copies into a staging folder (skipping symlinks and `.git`), swaps atomically with backup rollback on failure, and preserves user-edited server URLs, env maps, headers, timeouts, and policies across updates.
- `set_plugin_enabled()` cascades enable/disable state to owned MCP servers and hooks, shutting down pooled MCP children when disabling.
- `remove_plugin()` shuts down pooled MCP sessions, deletes owned `store.json` records and permissions, removes scoped credentials from `SecretStore` (called by `apps/desktop/src/extensions.rs`), and removes the canonicalized directory under `<data_dir>/plugins/`.

## Automated tests

- `plugin_catalog::tests::bundled_catalog_covers_all_eleven_categories_with_no_duplicates`
- `plugin_catalog::tests::prerequisite_check_detects_missing_binary_and_secret_quickly`
- `plugins::tests::validate_plugin_id_blocks_unsafe_names`
- `plugins::tests::local_plugin_install_toggle_update_and_remove_roundtrip`
- `plugins::tests::claude_style_plugin_manifest_with_dot_mcp_json_parses`
- `openai_plugins::tests::parses_openai_marketplace_and_codex_manifest_overlay`
