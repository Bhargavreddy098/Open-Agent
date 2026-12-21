# Guardrails, configuration, and testing

Reference for workspace lint configuration, automated structural checks under `scripts/guardrails/`, and all 37 unit and integration tests.

## Running verification

Run these commands from `d:\craft\claude-code-desktop`:

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets
powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
cargo build --release -p openagent-desktop
```

On POSIX shells, run `sh scripts/guardrails.sh`. Both wrappers prefer `bun` and fall back to `node` (Node.js 18+).

## Workspace toolchain and lint configuration

| File | Key settings |
| --- | --- |
| `Cargo.toml` | Workspace resolver `3`, version `2.0.0`, edition `2024`, MSRV `1.85`, MIT license. Single UI dependency `gpui-kit = "1.0.0"`. Workspace deps: `serde`, `serde_json`, `reqwest` (`0.12`, `default-features = false`, `["json", "rustls-tls", "blocking"]`). |
| `[workspace.lints.rust]` | `unsafe_code = "forbid"`, `missing_docs = "warn"`. |
| `[workspace.lints.clippy]` | `all = "warn"`, `pedantic = "warn"`, `unwrap_used = "warn"`, `expect_used = "warn"`, `panic = "warn"`. Allowed: `module_name_repetitions`, `missing_errors_doc`, `missing_panics_doc`, `must_use_candidate`. |
| `clippy.toml` | `msrv = "1.85"`, `cognitive-complexity-threshold = 25`, `too-many-arguments-threshold = 7`, `max-fn-params-bools = 1`, `max-struct-bools = 1`. |
| `.rustfmt.toml` | `max_width = 100`, `tab_spaces = 4`, `edition = "2024"`, `merge_derives = true`, `use_field_init_shorthand = true`, `use_try_shorthand = true`. |
| `rust-toolchain.toml` | `channel = "stable"`, components `clippy` and `rustfmt`. |
| `.cargo/config.toml` | `[net] git-fetch-with-cli = true`. |
| `.env.example` | Optional env var fallbacks: `OPENROUTER_API_KEY`, `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`, `BIFROST_VIRTUAL_KEY`. |

## Automated guardrails (`scripts/guardrails/`)

`run.mjs` (40 lines) runs three scripts in order and exits non-zero if any script fails:

1. **`arch-check.mjs` (111 lines).** Verifies `unsafe_code = "forbid"` in root `Cargo.toml`, queries `cargo metadata --no-deps`, enforces the four-tier downward DAG (`openagent-protocol` leaf, `openagent-feature-*` naming, zero cross-feature deps, zero feature-to-runtime deps, zero upward deps), blocks `Command::new("git")` in `features/`, caps `apps/desktop/src/` at 10 root `.rs` files, and forbids `use crate::*;` in `apps/desktop/src/`.
   - Gap: only scans `Command::new("git")` in `features/`, so direct `powershell.exe` / `sh` spawns in `features/inspector/src/inspector_view.rs` pass unflagged.
2. **`file-size.mjs` (34 lines).** Monitor-only script warning on `.rs` files over **800 lines** (never fails the run). It counts lines with `split(/\r?\n/).length`, which prints 1 more than newline-terminated editor line counts.
   - Currently warns on 8 files: `inspector_view.rs`, `app.rs`, `settings_view.rs`, `freehand.rs`, `agent.rs`, `chat_view.rs`, `models.rs`, and `tools.rs`.
3. **`folder-shape.mjs` (49 lines).** Warns when a folder exceeds 40 `.rs` files (errors above 60) and errors when sibling `prefix_*.rs` files should move into a `prefix/` directory (2+ with an owner file/dir, or 3+ siblings).

## Test inventory (37 `#[test]` functions)

| File | Count | Tests |
| --- | ---: | --- |
| `crates/openagent-protocol/src/stream.rs` | 2 | `parses_sse_token_event`, `ignores_sse_comments_and_blank_lines` |
| `crates/openagent-runtime/src/lib.rs` | 8 | `masks_and_redacts_api_keys`, `normalizes_openrouter_and_openai_urls`, `parses_openai_sse_chunks_and_done`, `blocks_path_traversal_outside_workspace`, `enforces_permission_modes`, `builtin_tools_matches_advertised_definitions`, `classifies_tool_categories_and_verification_commands`, `parses_skill_frontmatter` |
| `crates/openagent-runtime/src/agent.rs` | 10 | `aborts_on_repeated_identical_tool_call`, `aborts_on_consecutive_tool_failures`, `aborts_when_cumulative_token_ceiling_is_reached`, `aborts_when_turn_timeout_is_exceeded`, `inline_subagent_runs_bounded_multi_step_tool_loop`, `inline_subagent_respects_stall_guard`, `inline_subagent_respects_max_turns`, `inline_subagent_cannot_recursively_spawn`, `inline_subagent_respects_token_ceiling`, `session_start_hooks_run_enabled_and_skip_disabled` |
| `crates/openagent-runtime/src/freehand.rs` | 13 | `system_prompt_and_only_bash_tool_schema`, `bash_timeout_defaults_and_clamps`, `bash_receives_default_and_clamped_timeouts`, `cancel_flag_aborts_bash_promptly`, `editable_transcript_edit_is_used_by_next_request`, `malformed_transcript_edit_reverts_and_reports_feedback`, `http_400_transcript_rejection_reverts_and_redacts_error`, `vision_base64_block_passes_through_unchanged`, `status_footer_matches_exact_format_and_cost`, `repeated_identical_bash_calls_are_not_stall_aborted`, `host_token_and_cost_budgets_stop_the_loop`, `assistant_reply_without_tool_call_ends_cleanly`, `container_executor_builds_scoped_container_command` |
| `crates/openagent-runtime/src/context.rs` | 1 | `compacts_older_messages_and_keeps_recent` |
| `crates/openagent-runtime/src/mcp.rs` | 1 | `pool_reuses_session_and_recovers_after_child_exit` (requires `node` on `PATH`) |
| `features/inspector/src/inspector_view.rs` | 2 | `detects_local_and_https_urls`, `splits_cwd_sentinel_from_stdout` |

Crates and modules with zero inline tests: `openagent-theme`, `openagent-feature-workspace`, `openagent-feature-chat`, `openagent-feature-settings`, `openagent-desktop`, plus `store.rs`, `secrets.rs`, `git.rs`, `skills.rs`, `tools.rs` (covered indirectly from `lib.rs`), `ids.rs`, `models.rs`, and `settings.rs`.

## Reproducing file and test counts

```powershell
node -e "const fs=require('fs'),p=require('path');let lines=0,tests=0;(function w(d){for(const e of fs.readdirSync(d,{withFileTypes:true})){if(['target','node_modules','.git','.agents'].includes(e.name))continue;const f=p.join(d,e.name);if(e.isDirectory())w(f);else if(f.endsWith('.rs')){const t=fs.readFileSync(f,'utf8');lines+=t.replace(/\r?\n$/,'').split(/\r?\n/).length;tests+=(t.match(/#\[test\]/g)||[]).length;}}})('.');console.log({lines,tests});"
```
