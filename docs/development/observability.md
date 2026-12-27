# Observability: logging, redaction, crash reports, and diagnostics

Reference for the Phase 0.1 telemetry slice described in [`../refactor-plan.md`](../plans/refactor-plan.md). The implementation lives in [`crates/openagent-runtime/src/config/telemetry/`](../../crates/openagent-runtime/src/config/telemetry/), with secret registration in [`crates/openagent-runtime/src/config/secrets/`](../../crates/openagent-runtime/src/config/secrets/) and desktop startup wiring in [`apps/desktop/src/lib.rs`](../../apps/desktop/src/lib.rs).

## Log location and naming

`init_telemetry(data_dir, &config)` installs the process-wide `tracing` subscriber. It writes daily rolling files with `tracing_appender::rolling::daily`:

| Item | Value |
| --- | --- |
| Default directory | `<data_dir>/logs` (`data_dir` comes from `openagent_runtime::default_data_dir()`: `%APPDATA%\openagent` on Windows, `$HOME/.openagent` elsewhere) |
| Directory override | `TelemetryConfig::log_dir` |
| File name | `openagent.log.YYYY-MM-DD` (UTC date, `LOG_FILE_PREFIX`) |
| Output format | Plain text (`with_ansi(false)`), one line per event, span context included |
| Writer | Non-blocking background thread (`tracing_appender::non_blocking`); the worker guard is held by the telemetry module for the process lifetime |
| Return value | `TelemetryGuard`; dropping it never stops logging. `flush_telemetry()` flushes buffered lines and stops the writer (shutdown and tests) |

`init_telemetry` is idempotent: the first enabled call installs the subscriber; later calls report the same `log_dir` without panicking. Calling it with `enabled: false` installs nothing and creates no directory.

`TelemetryGuard::log_dir()` returns the active log directory, `TelemetryGuard::is_enabled()` reports whether a subscriber is active, and `TelemetryGuard::init_error()` explains an installation failure (for example when the log directory cannot be created).

## Environment switches

`TelemetryConfig::default()` delegates to `TelemetryConfig::from_env()`, so the desktop app honors these variables without extra wiring:

| Variable | Values | Effect |
| --- | --- | --- |
| `OPENAGENT_TELEMETRY` | `on`, `1`, `true`, `yes`, `enabled` / `off`, `0`, `false`, `no`, `disabled` | Enables or disables file logging. Unrecognized or absent values keep logging enabled. |
| `OPENAGENT_LOG_LEVEL` | Any `tracing_subscriber::EnvFilter` directive such as `info`, `debug`, or `openagent_runtime=debug` | Replaces the default `info` filter. Empty values keep the default; invalid directives fall back to `info`. |

`TelemetryConfig::built_in()` returns the defaults without reading the environment, and `TelemetryConfig::from_env_values(telemetry, level)` is the pure form used by tests.

Setting `OPENAGENT_TELEMETRY=off` is the rollback switch for logging; the panic hook remains installed because it writes crash reports directly rather than through `tracing`.

## Redaction layer

Every formatted log event passes through `RedactingWriter`, which buffers the complete event, calls `redact_for_log`, and forwards the scrubbed bytes to the non-blocking writer. Buffering the whole event prevents a secret from slipping through because a field was split across two `write` calls.

`redact_for_log(text)` combines two scrubbing passes:

1. **Token patterns** via `secrets::redact_secrets`: known provider and plugin prefixes (`sk-`, `sk-or-v1-`, `sk-ant-`, `ghp_`, `github_pat_`, `glpat-`, `figd_`, `xoxb-`, `ntn_`, `lin_api_`, `tvly-`, `AIza`, and others) plus `Bearer <token>` headers.
2. **Registered exact values** via `secrets::redact_with_values`: every value registered with `register_redaction_value` or `register_redaction_values`, scrubbed longest-first. Values shorter than `MIN_EXACT_SCRUB_LEN` (6 characters) are ignored by exact scrubbing so ordinary prose is not mangled.

The registry is a process-wide `RwLock<BTreeSet<String>>` inside a `OnceLock`. `SecretStore` registers known secret values automatically:

- `SecretStore::reload` (and therefore `SecretStore::open`) registers every credential decrypted from `provider-secrets.json`.
- `SecretStore::set_key` and `SecretStore::set_scoped_secret` register the value written.
- `SecretStore::get_scoped_secret_or_env` and the provider env fallback in `get_key` register the environment value when read.

Crash reports and diagnostics exports call `redact_for_log` on every free-text field and on every copied log line, so redaction is applied twice to logs that reach a diagnostics bundle.

## Spans

Spans are emitted at the key call sites below. With the default `info` filter, `debug_span!` spans are created but not recorded unless `OPENAGENT_LOG_LEVEL` raises the filter; events inside them still appear.

| Span | Location | Fields |
| --- | --- | --- |
| `app_startup` | `startup_span` called from `run_native` in `apps/desktop/src/lib.rs` | `version` |
| `run_freehand_turn` | `freehand::run_freehand_turn` | `session_id`, `model` |
| `provider_request` | `freehand::run_freehand_turn` stream send loop and `agent::fetch_provider_models` | `model`, `attempt` (stream) or `provider`, `endpoint` (models) |
| `tool_call` | `tools::execute_tool` | `tool` |
| `store_load` | `store::LocalStore::open` | `path` |
| `store_save` | `store::LocalStore::save` | `path` |
| `recovery_reconcile` | `store::LocalStore::reconcile_on_startup` | none; the closing event records `mutated` and `warnings` |

Events are emitted alongside the spans for provider request failures, store load/save outcomes, tool completion, and startup reconciliation results. The `recovery_reconcile` span covers the current startup reconciliation path (`reconcile_on_startup`); recovery transaction replay arrives with Phase 4 and should extend this span.

## Panic reports

`install_panic_hook(data_dir, app_version, schema_version)` takes the previous hook, installs a new hook once per process, and chains the previous hook after writing a report. The desktop app calls it with `env!("CARGO_PKG_VERSION")` and `CURRENT_SCHEMA_VERSION`.

- **Location:** `<data_dir>/crashes/crash-<unix_ms>-<pid>-<sequence>.json`, written atomically through `atomic_write_file`.
- **Testable helper:** `write_crash_report(data_dir, app_version, schema_version, &CrashDetails)` performs the redaction and file write without installing a hook.

`CrashReport` fields (camelCase in JSON):

| Field | Meaning |
| --- | --- |
| `generatedAtMs` | Unix epoch milliseconds when the report was written |
| `appVersion` | Application version supplied by the caller |
| `schemaVersion` | Persisted store format version (`CURRENT_SCHEMA_VERSION`, currently `1`; `store.json` has no version field yet) |
| `processId` | Process ID that panicked |
| `panicMessage` | Redacted panic payload |
| `panicLocation` | Redacted `file:line:column`, when available |
| `backtrace` | Redacted `std::backtrace::Backtrace::force_capture()` text captured inside the hook |
| `logPath` | Newest file in `<data_dir>/logs`, or the log directory when no file exists yet |
| `activeRecoveryTransactions` | Active recovery transaction IDs; always `[]` until Phase 4 lands database-backed recovery |

## Diagnostics export

`export_diagnostics(data_dir, &input)` creates `<data_dir>/diagnostics/diagnostics-<unix_ms>-<pid>-<sequence>/` containing:

- `report.json`: `DiagnosticsReport` with `generatedAtMs`, `appVersion`, `schemaVersion`, `processId`, `logDir`, `logPath`, `databaseIntegrity`, `capabilityProbes`, `activeRecoveryTransactions`, `copiedLogs`, and `skippedLogs`.
- `logs/<name>`: redacted copies of the files found in the log directory.

Callers build `DiagnosticsInput` with `DiagnosticsInput::new(app_version, schema_version)` and fill `capability_probes` (`CapabilityProbe::new(name, status, detail)`), `database_integrity` (caller-provided text; the JSON store has no SQLite integrity check until Phase 4), `active_recovery_transactions` (empty until Phase 4), and optionally `log_dir` to override `<data_dir>/logs`.

Log copy limits:

- At most `MAX_DIAGNOSTICS_LOG_FILE_BYTES` (8 MiB) per file and `MAX_DIAGNOSTICS_LOG_TOTAL_BYTES` (16 MiB) per bundle.
- A file larger than its remaining budget contributes its newest bytes (tail), is decoded lossily, is passed through `redact_for_log`, and is marked `truncated: true` in `copiedLogs`.
- Files that receive no budget are listed in `skippedLogs` with a reason instead of being copied.
- Files are visited in sorted name order so bundles are reproducible.
- Every reported string (versions, probe names/status/detail, integrity text, recovery IDs, paths, log lines) is passed through `redact_for_log` before writing.

## Running the tests

From the workspace root:

```powershell
cargo test -j 1 -p openagent-runtime telemetry
cargo test -j 1 -p openagent-runtime secrets
cargo clippy -j 1 -p openagent-runtime --all-targets
```

The `telemetry` filter selects the `telemetry::tests` module, including the redaction canary: `telemetry_log_files_redact_registered_and_pattern_secrets` writes real rolling log files from a registered canary value and token-pattern secrets, then asserts none of them appear in the generated files. `telemetry_crash_report_redacts_secrets_and_records_fields` and `telemetry_diagnostics_export_copies_redacted_logs_and_report` assert the same for crash reports and diagnostics bundles.

The `secrets` filter runs the `SecretStore` tests, including `redact_known_secrets_scrubs_exact_values_in_large_log`, which checks correctness on a 64 KiB log without a wall-clock threshold.

## Related reading

- [`../runtime/persistence-and-security.md`](../runtime/persistence-and-security.md) for `SecretStore`, the OS keychain backend, and atomic writes.
- [`../known-gaps.md`](../known-gaps.md) for current limitations such as the empty recovery transaction list.
