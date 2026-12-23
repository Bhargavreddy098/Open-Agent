# Spike: Windows sandbox primitives (`windows` 0.101.0) (Phase 0.3)

**Decision: GO for an audited `unsafe` leaf crate built on AppContainer + `CreateProcessW` (`STARTUPINFOEX`/`PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES`) + a Job Object (`KILL_ON_JOB_CLOSE`), not a container runtime.** On this non-elevated Windows 11 user session the AppContainer path launched a child with `TokenIsAppContainer=1`, blocked writes and reads outside a granted directory, blocked loopback TCP, kept the boundary in a grandchild process, and the job object terminated a child+grandchild tree. Do not use a restricted token alone as a filesystem sandbox: it is a privilege reducer, not a file boundary.

Measured runs: `cargo test -j 1 -- --nocapture` -> **15 GO, 1 NO-GO, 1 INCONCLUSIVE, 0 SKIP, 0 escapes, 17 probes, elapsed_ms=6766**; `cargo run -j 1` -> same verdict set, `elapsed_ms=7065`, exit 0.

## Environment and privileges

- Non-elevated user token: `integrity_high_or_system=false` (medium integrity, no Administrator elevation).
- Rust 1.100.1, `windows = "0.101.0"`, Windows 11.
- No `unsafe` outside this spike. `src/lib.rs` and `src/main.rs` are standalone (`[workspace]` in `Cargo.toml`); root workspace lints are not inherited.

## Requirement x probe matrix (measured)

| # | Probe | Verdict | Evidence |
| --- | --- | --- | --- |
| 1 | `process_token_open` | GO | `OpenProcessToken(current, TOKEN_DUPLICATE|TOKEN_ASSIGN_PRIMARY|TOKEN_QUERY)` ok; `integrity_high_or_system=false` |
| 2 | `restricted_token_disable_max_privilege` | GO | `CreateRestrictedToken(DISABLE_MAX_PRIVILEGE)` ok; `TokenHasRestrictions=1` |
| 3 | `restricted_token_lua` | GO | `CreateRestrictedToken(LUA_TOKEN)` ok; `TokenHasRestrictions=1` |
| 4 | `appcontainer_profile_create` | GO | `CreateAppContainerProfile` ok; SID `S-1-15-2-...` derived and printed |
| 5 | `baseline_createprocessw` | GO | plain `CreateProcessW(cmd.exe /C exit 0)` exited 0 |
| 6 | `restricted_token_createprocessasuser` | GO | `CreateProcessAsUserW` with the DISABLE_MAX_PRIVILEGE token launched `cmd.exe /C exit 0` (exited 0) |
| 7 | `restricted_token_createprocesswithtoken` | INCONCLUSIVE | `CreateProcessWithTokenW` failed: `win32=1314 (ERROR_PRIVILEGE_NOT_HELD) hr=0x80070522 "A required privilege is not held by the client."`; needs `SeImpersonatePrivilege`/elevation. Not needed for the chosen path. |
| 8 | `appcontainer_launch_createprocessw_attr` | GO | `CreateProcessW` + `STARTUPINFOEXW` + `InitializeProcThreadAttributeList(1)` + `UpdateProcThreadAttribute(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES)` + `EXTENDED_STARTUPINFO_PRESENT` launched `cmd.exe /C exit 0`; child `TokenIsAppContainer=1` |
| 9 | `appcontainer_launch_kernelbase_token` | GO | dynamic `kernelbase!CreateAppContainerToken` -> `TokenIsAppContainer=1`; `CreateProcessAsUserW` with `SECURITY_CAPABILITIES` launched `cmd.exe` exit 0 (works but uses an undocumented export; not needed because #8 works) |
| 10 | `appcontainer_acl_grant_granted_dir` | GO | `icacls <granted> /grant *<AppContainerSid>:(OI)(CI)F /Q` succeeded |
| 11 | `appcontainer_control_write_inside_granted` | GO | sandboxed `cmd.exe` wrote `granted/inside.txt` with `INSIDE` (exit 0) |
| 12 | `appcontainer_block_write_outside` | GO | `echo PWN> outside/pwn.txt` produced no `pwn.txt` (child exit 1) |
| 13 | `appcontainer_block_read_outside` | GO | `type outside/secret.txt > granted/leak.txt` did not contain `OUTSIDE_SECRET` (output was the 17-byte access-denied error; exit 1) |
| 14 | `appcontainer_network_deny` | GO | parent loopback listener; sandboxed `curl.exe` got `curl: (28) Failed to connect ... Could not connect to server` (exit 28), parent observed no TCP accept, no network capability |
| 15 | `appcontainer_child_process_inherits` | GO | top-level AppContainer `cmd.exe` spawned a grandchild `cmd.exe`; grandchild wrote `inner_ran.txt=INNER` inside granted dir, but its `outside/child.txt` write was denied |
| 16 | `restricted_token_blocks_write_outside` | NO-GO | restricted token alone **did** write `outside/restricted_pwn.txt` (exit 0): restricted tokens are not a filesystem sandbox; use AppContainer + ACLs |
| 17 | `job_object_process_tree_cleanup` | GO | `CreateJobObjectW` + `SetInformationJobObject(JobObjectExtendedLimitInformation, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)`; suspended child assigned with `AssignProcessToJobObject`, resumed, spawned grandchild via `start /b`; `TerminateJobObject(7)` killed the tree and the delayed grandchild marker was never written |

## What is actually enforced (and what is not)

- **Filesystem boundary:** AppContainer token + per-SID ACL grants. Only directories explicitly granted to the AppContainer SID (e.g. the workspace/tool scope) are accessible with `F`; everything else uses the AppContainer's default deny. `outside` was not granted and both direct writes and reads failed. The parent should create the profile once per install, grant only the scoped directories, and revoke the ACEs on cleanup.
- **Network boundary:** with `Capabilities` empty (`CapabilityCount=0`), there is no `internetClient`/`privateNetworkClientServer`; loopback also failed. Granting network later means adding a capability SID to `SECURITY_CAPABILITIES` deliberately, not removing isolation.
- **Process tree:** the security token is inherited by grandchildren, so a spawned child does not escape the AppContainer. For lifetime cleanup, assign the top process to a job object configured at creation time; `TerminateJobObject` kills the tree even through intermediate `cmd.exe` launchers. Keep the job handle open for the sandbox lifetime and rely on `KILL_ON_JOB_CLOSE` for crash cleanup.
- **Not enforced by this spike:** registry/COM/RPC/named-pipe/device access, UI/GUI restrictions, filesystem virtualization/redirection, memory/CPU/disk quotas, and antivirus/EDR behavior. AppContainer is a least-privilege token + filesystem/network isolation boundary, not a VM.

## Failure modes and gotchas

- `IsTokenRestricted` returned a stale Win32 error (`109`) through the `windows 0.101` `Result<()>` wrapper when used; querying `GetTokenInformation(TokenHasRestrictions, ...)` (class 21) gave the reliable flag used here. `TokenIsAppContainer` is class 29.
- `CreateProcessWithTokenW` needs `SeImpersonatePrivilege` (or elevation) and returned `ERROR_PRIVILEGE_NOT_HELD` (1314) non-elevated. Do not build on it. `CreateProcessAsUserW` worked for a restricted derivative of the current token, but the AppContainer path via `CreateProcessW` with `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` is the primary, documented route.
- `CreateAppContainerProfile` returns `ERROR_ALREADY_EXISTS` (183) if a prior run crashed; the spike derives the existing SID with `DeriveAppContainerSidFromAppContainerName`. Production must use a stable profile name and clean up with `DeleteAppContainerProfile`.
- AppContainer child working directory must be inside a granted directory (`lpCurrentDirectory` points at the granted dir); otherwise `cmd.exe` reports `The current directory is invalid.` and scripts fail misleadingly.
- `CreateRestrictedToken(DISABLE_MAX_PRIVILEGE)` / `LUA_TOKEN` alone leaves file access at the user's normal rights. It is useful for dropping privileges, not for filesystem containment.
- If any expected-blocked action succeeds, the probe sets `unsafe_escape=true`, the test fails, and the binary exits 2. None occurred.
- `windows` 0.101 `GetTokenInformation`/`CreateProcess*` calls are `unsafe`; every call is wrapped in a small helper here. All handles and attribute lists are closed via `Drop` (`CloseHandle`, `DeleteProcThreadAttributeList`), and temp fixtures/profiles are removed at the end.

## Packaging and integration recommendation

- Add a dedicated audited leaf crate (e.g. `openagent-sandbox-windows`) whose only job is Win32 FFI; keep `unsafe` confined there with a small safe API (`probe()`, `launch_scoped(exe, args, dirs, network)`, `kill_tree()`), and exempt only that crate from the workspace `unsafe_code = "forbid"` lint after review. Feature crates never call Win32.
- Dependencies: `windows 0.101.0` with only `Win32_Foundation`, `Win32_Security`, `Win32_Security_Isolation`, `Win32_Security_Authorization`, `Win32_System_JobObjects`, `Win32_System_Threading`, `Win32_System_Console`, `Win32_System_LibraryLoader`, `Win32_Storage_FileSystem`. All DLLs are OS components; no installer or admin rights required for the primary path.
- Use `CreateProcessW` + `STARTUPINFOEXW` + `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES`; there is no need to depend on the undocumented `CreateAppContainerToken` export (kept in the probe only as a cross-check).
- Create one stable AppContainer profile per user/install; grant/revoke directory ACEs with the AppContainer SID; never grant broad directories like the user profile or `%TEMP%` root. `icacls.exe` is used in the spike; production should use the Win32 ACL APIs or `icacls` with fully controlled arguments.
- If requirements later grow to kernel/device isolation, untrusted multi-tenant code, or cross-platform parity, move to a container/VM runtime. For a local coding agent shell with a workspace directory + network toggle, AppContainer + job object is sufficient and needs no container infrastructure.
- Timeboxing: every child wait uses a finite timeout (5–15 s) and the whole probe matrix finishes in ~6–8 s.

## Reproduce

```powershell
cd spikes/sandbox-windows
cargo test -j 1 -- --nocapture
cargo run -j 1
```

The run creates `%TEMP%\openagent-sbx-spike-<pid>-<nanos>` (granted/outside fixtures), temporarily creates AppContainer profile `openagent.spike.sandbox`, and removes both at the end. Exit code is 0 unless an escape is observed (then 2); NO-GO/INCONCLUSIVE probes are reported with exact Win32 codes.
