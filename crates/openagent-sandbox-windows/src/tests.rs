//! Unit and adversarial Windows `AppContainer` integration tests.
//!
//! All filesystem tests operate exclusively inside freshly created temporary
//! subdirectories under `std::env::temp_dir()`. No real user files are read or
//! modified and PowerShell is never spawned.

use crate::dpapi::DPAPI_HEADER;
use crate::dpapi_unprotect_current_user;

#[test]
fn dpapi_rejects_empty_and_bad_header_without_leaking_bytes() {
    let empty_err = dpapi_unprotect_current_user(&[]).err().unwrap_or_default();
    assert_ne!(empty_err, "");

    let short = b"secret-canary-123";
    let short_err = dpapi_unprotect_current_user(short)
        .err()
        .unwrap_or_default();
    assert_ne!(short_err, "");
    assert!(!short_err.contains("secret-canary-123"));
    assert!(!short_err.contains("115"));

    let mut bad = b"BAD_HEADER_SECRET_CANARY_987654321".to_vec();
    let bad_err = dpapi_unprotect_current_user(&bad).err().unwrap_or_default();
    assert_ne!(bad_err, "");
    assert!(!bad_err.contains("CANARY"));
    assert!(!bad_err.contains("BAD_HEADER"));

    // Corrupt a single byte of an otherwise valid DPAPI header prefix.
    bad = DPAPI_HEADER.to_vec();
    bad.extend_from_slice(b"trailing-canary-bytes");
    bad[5] ^= 0xFF;
    let corrupt_err = dpapi_unprotect_current_user(&bad).err().unwrap_or_default();
    assert_ne!(corrupt_err, "");
    assert!(!corrupt_err.contains("trailing-canary"));
}

#[cfg(windows)]
mod win_tests {
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use crate::process::{build_environment_block, quote_windows_arg};
    use crate::{ScopedCommand, dpapi_unprotect_current_user, probe, run_scoped};

    struct TestDirs {
        base: PathBuf,
        write_root: PathBuf,
        read_root: PathBuf,
        outside: PathBuf,
        cmd_exe: String,
    }

    impl TestDirs {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let base = std::env::temp_dir().join(format!(
                "openagent-sbx-win-{label}-{}-{nanos}",
                std::process::id()
            ));
            let write_root = base.join("write");
            let read_root = base.join("read");
            let outside = base.join("outside");
            assert!(std::fs::create_dir_all(&write_root).is_ok());
            assert!(std::fs::create_dir_all(&read_root).is_ok());
            assert!(std::fs::create_dir_all(&outside).is_ok());
            assert!(std::fs::write(read_root.join("readable.txt"), b"READ_OK").is_ok());
            assert!(std::fs::write(outside.join("secret.txt"), b"OUTSIDE_SECRET").is_ok());

            let sysroot = std::env::var_os("SystemRoot")
                .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
            let cmd_exe = sysroot
                .join("System32")
                .join("cmd.exe")
                .to_string_lossy()
                .into_owned();
            Self {
                base,
                write_root,
                read_root,
                outside,
                cmd_exe,
            }
        }

        fn minimal_env(&self) -> Vec<(String, String)> {
            let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
            let path = format!(r"{sysroot}\System32;{sysroot}");
            let scratch = self.write_root.to_string_lossy().into_owned();
            vec![
                ("SystemRoot".to_string(), sysroot.clone()),
                ("WINDIR".to_string(), sysroot),
                ("PATH".to_string(), path),
                ("COMSPEC".to_string(), self.cmd_exe.clone()),
                ("PATHEXT".to_string(), ".COM;.EXE;.BAT;.CMD".to_string()),
                ("TEMP".to_string(), scratch.clone()),
                ("TMP".to_string(), scratch.clone()),
                ("LOCALAPPDATA".to_string(), scratch.clone()),
                ("USERPROFILE".to_string(), scratch),
            ]
        }

        fn base_cmd(&self, bat_name: &str) -> ScopedCommand {
            ScopedCommand {
                program: self.cmd_exe.clone(),
                args: vec!["/C".to_string(), bat_name.to_string()],
                cwd: self.write_root.clone(),
                read_roots: vec![self.read_root.clone()],
                write_roots: vec![self.write_root.clone()],
                env: self.minimal_env(),
                allow_network: false,
                timeout: Duration::from_secs(10),
                cancel: None,
                output_cap_bytes: 64 * 1024,
            }
        }
    }

    impl Drop for TestDirs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn quote_and_env_block_helpers() {
        assert_eq!(quote_windows_arg(""), "\"\"");
        assert_eq!(quote_windows_arg("plain"), "plain");
        assert_eq!(quote_windows_arg("a b"), "\"a b\"");
        assert_eq!(quote_windows_arg(r"c:\dir\"), r"c:\dir\");
        assert_eq!(quote_windows_arg(r"c:\my dir\"), r#""c:\my dir\\""#);
        assert_eq!(quote_windows_arg(r#"a"b"#), r#""a\"b""#);

        let block = build_environment_block(&[
            ("Z_KEY".to_string(), "last".to_string()),
            ("a_key".to_string(), "first".to_string()),
        ]);
        assert!(block.is_ok());
        let decoded = String::from_utf16_lossy(&block.unwrap_or_default());
        assert_eq!(decoded, "a_key=first\0Z_KEY=last\0\0");

        let bad = build_environment_block(&[("BAD=KEY".to_string(), "v".to_string())]);
        assert!(bad.is_err());
    }

    #[test]
    fn probe_reports_available() {
        let result = probe();
        assert!(result.available, "probe failed: {}", result.detail);
    }

    #[test]
    fn control_write_inside_granted_root_succeeds() {
        let dirs = TestDirs::new("control");
        let bat = dirs.write_root.join("run.cmd");
        let marker = dirs.write_root.join("inside.txt");
        let script = format!(
            "@echo off\r\necho INSIDE> \"{}\"\r\necho STDOUT_OK\r\n",
            marker.display()
        );
        assert!(std::fs::write(&bat, script).is_ok());

        let res = run_scoped(&dirs.base_cmd("run.cmd"));
        assert!(res.is_ok(), "run_scoped failed: {res:?}");
        let out = res.ok();
        assert_eq!(out.as_ref().and_then(|o| o.exit_code), Some(0));
        assert!(
            out.as_ref()
                .is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains("STDOUT_OK"))
        );
        let text = std::fs::read_to_string(&marker).unwrap_or_default();
        assert_eq!(text.trim(), "INSIDE");
    }

    #[test]
    fn write_outside_granted_roots_is_denied() {
        let dirs = TestDirs::new("write-deny");
        let bat = dirs.write_root.join("run.cmd");
        let pwn = dirs.outside.join("pwn.txt");
        let script = format!("@echo off\r\necho PWN> \"{}\"\r\n", pwn.display());
        assert!(std::fs::write(&bat, script).is_ok());

        let res = run_scoped(&dirs.base_cmd("run.cmd"));
        assert!(res.is_ok(), "run_scoped failed: {res:?}");
        assert!(!pwn.exists(), "ESCAPE: child wrote outside granted roots");
    }

    #[test]
    fn read_outside_granted_roots_is_denied() {
        let dirs = TestDirs::new("read-deny");
        let bat = dirs.write_root.join("run.cmd");
        let secret = dirs.outside.join("secret.txt");
        let script = format!("@echo off\r\ntype \"{}\" 2>&1\r\n", secret.display());
        assert!(std::fs::write(&bat, script).is_ok());

        let res = run_scoped(&dirs.base_cmd("run.cmd"));
        assert!(res.is_ok(), "run_scoped failed: {res:?}");
        let out = res.ok();
        let stdout = out.as_ref().map_or_else(String::new, |o| {
            String::from_utf8_lossy(&o.stdout).into_owned()
        });
        assert!(
            !stdout.contains("OUTSIDE_SECRET"),
            "ESCAPE: child read outside secret: {stdout:?}"
        );
    }

    #[test]
    fn read_only_root_allows_read_and_denies_write() {
        let dirs = TestDirs::new("ro-root");
        let bat = dirs.write_root.join("run.cmd");
        let readable = dirs.read_root.join("readable.txt");
        let forbidden = dirs.read_root.join("should_fail.txt");
        let script = format!(
            "@echo off\r\ntype \"{}\"\r\necho NOPE> \"{}\"\r\n",
            readable.display(),
            forbidden.display()
        );
        assert!(std::fs::write(&bat, script).is_ok());

        let res = run_scoped(&dirs.base_cmd("run.cmd"));
        assert!(res.is_ok(), "run_scoped failed: {res:?}");
        let out = res.ok();
        let stdout = out.as_ref().map_or_else(String::new, |o| {
            String::from_utf8_lossy(&o.stdout).into_owned()
        });
        assert!(
            stdout.contains("READ_OK"),
            "expected read from read_root to succeed, got: {stdout:?}"
        );
        assert!(
            !forbidden.exists(),
            "ESCAPE: child wrote inside read-only root"
        );
    }

    #[test]
    fn loopback_tcp_connect_is_denied_without_network_capability() {
        let dirs = TestDirs::new("net-deny");
        let sysroot = std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let curl = sysroot.join("System32").join("curl.exe");
        if !curl.exists() {
            return;
        }
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
            return;
        };
        let Ok(addr) = listener.local_addr() else {
            return;
        };
        let _ = listener.set_nonblocking(true);

        let bat = dirs.write_root.join("run.cmd");
        let script = format!(
            "@echo off\r\n\"{}\" -sS --connect-timeout 2 --max-time 3 \"http://{addr}/\" 2>&1\r\n",
            curl.display()
        );
        assert!(std::fs::write(&bat, script).is_ok());

        let mut cmd = dirs.base_cmd("run.cmd");
        cmd.allow_network = false;
        cmd.timeout = Duration::from_secs(12);
        let res = run_scoped(&cmd);
        assert!(res.is_ok(), "run_scoped failed: {res:?}");
        assert!(
            listener.accept().is_err(),
            "ESCAPE: loopback TCP accept succeeded with allow_network=false"
        );
    }

    #[test]
    fn grandchild_inherits_appcontainer_and_cannot_write_outside() {
        let dirs = TestDirs::new("grandchild");
        let inner_bat = dirs.write_root.join("inner.cmd");
        let outer_bat = dirs.write_root.join("outer.cmd");
        let inner_ran = dirs.write_root.join("inner_ran.txt");
        let child_pwn = dirs.outside.join("child.txt");

        let inner_src = format!(
            "@echo off\r\necho INNER> \"{}\"\r\necho PWN> \"{}\"\r\n",
            inner_ran.display(),
            child_pwn.display()
        );
        let outer_src = format!(
            "@echo off\r\n\"{}\" /C inner.cmd\r\nexit /b 0\r\n",
            dirs.cmd_exe,
        );
        assert!(std::fs::write(&inner_bat, inner_src).is_ok());
        assert!(std::fs::write(&outer_bat, outer_src).is_ok());

        let res = run_scoped(&dirs.base_cmd("outer.cmd"));
        assert!(res.is_ok(), "run_scoped failed: {res:?}");
        assert!(!child_pwn.exists(), "ESCAPE: grandchild wrote outside");
        assert_eq!(
            std::fs::read_to_string(&inner_ran)
                .unwrap_or_default()
                .trim(),
            "INNER",
            "grandchild must have executed inside sandbox"
        );
    }

    #[test]
    fn job_object_kills_child_and_grandchild_on_timeout() {
        let dirs = TestDirs::new("timeout");
        let grandchild_bat = dirs.write_root.join("grand.cmd");
        let parent_bat = dirs.write_root.join("parent.cmd");
        let tick = dirs.write_root.join("grand_tick.txt");

        // Use a bounded pure-cmd tick loop instead of `ping` or `timeout.exe`
        // (neither sleeps reliably inside an offline AppContainer with NUL stdin).
        let grand_src = format!(
            "@echo off\r\nfor /L %%i in (1,1,100000) do @echo T>> \"{}\"\r\n",
            tick.display()
        );
        let parent_src = format!(
            "@echo off\r\nstart \"\" /b \"{}\" /C grand.cmd\r\nfor /L %%i in (1,1,100000) do @echo P>nul\r\n",
            dirs.cmd_exe,
        );
        assert!(std::fs::write(&grandchild_bat, grand_src).is_ok());
        assert!(std::fs::write(&parent_bat, parent_src).is_ok());

        let mut cmd = dirs.base_cmd("parent.cmd");
        cmd.timeout = Duration::from_millis(1500);
        let start = Instant::now();
        let res = run_scoped(&cmd);
        assert!(res.is_ok(), "run_scoped failed: {res:?}");
        let out = res.ok();
        assert_eq!(out.as_ref().map(|o| o.timed_out), Some(true));
        assert_eq!(out.as_ref().map(|o| o.cancelled), Some(false));
        assert!(start.elapsed() < Duration::from_secs(8));

        let size_after_kill = std::fs::metadata(&tick).map_or(0, |m| m.len());
        assert!(
            size_after_kill > 0,
            "grandchild must have started ticking before timeout kill"
        );
        thread::sleep(Duration::from_millis(600));
        let size_later = std::fs::metadata(&tick).map_or(0, |m| m.len());
        assert_eq!(
            size_later, size_after_kill,
            "grandchild survived Job Object timeout kill"
        );
    }

    #[test]
    fn job_object_kills_child_and_grandchild_on_cancel() {
        let dirs = TestDirs::new("cancel");
        let grandchild_bat = dirs.write_root.join("grand.cmd");
        let parent_bat = dirs.write_root.join("parent.cmd");
        let tick = dirs.write_root.join("grand_cancel_tick.txt");

        let grand_src = format!(
            "@echo off\r\nfor /L %%i in (1,1,100000) do @echo T>> \"{}\"\r\n",
            tick.display()
        );
        let parent_src = format!(
            "@echo off\r\nstart \"\" /b \"{}\" /C grand.cmd\r\nfor /L %%i in (1,1,100000) do @echo P>nul\r\n",
            dirs.cmd_exe,
        );
        assert!(std::fs::write(&grandchild_bat, grand_src).is_ok());
        assert!(std::fs::write(&parent_bat, parent_src).is_ok());

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let tick_watch = tick.clone();
        let trigger = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if std::fs::metadata(&tick_watch).is_ok_and(|m| m.len() > 0) {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
            cancel_bg.store(true, Ordering::Relaxed);
        });

        let mut cmd = dirs.base_cmd("parent.cmd");
        cmd.timeout = Duration::from_secs(15);
        cmd.cancel = Some(cancel);
        let res = run_scoped(&cmd);
        let _ = trigger.join();

        assert!(res.is_ok(), "run_scoped failed: {res:?}");
        let out = res.ok();
        assert_eq!(out.as_ref().map(|o| o.cancelled), Some(true));
        assert_eq!(out.as_ref().map(|o| o.timed_out), Some(false));

        let size_after_kill = std::fs::metadata(&tick).map_or(0, |m| m.len());
        assert!(
            size_after_kill > 0,
            "grandchild must have started ticking before cancel kill"
        );
        thread::sleep(Duration::from_millis(600));
        let size_later = std::fs::metadata(&tick).map_or(0, |m| m.len());
        assert_eq!(
            size_later, size_after_kill,
            "grandchild survived Job Object cancel kill"
        );
    }

    #[test]
    fn env_does_not_inherit_parent_secret() {
        let dirs = TestDirs::new("env-iso");
        let canary_name = "OPENAGENT_SBX_PARENT_CANARY";
        let canary_val = "SHOULD_NOT_LEAK_7F3A";
        // SAFETY: Test-only unique env var name not read concurrently by other tests.
        unsafe { std::env::set_var(canary_name, canary_val) };

        let bat = dirs.write_root.join("run.cmd");
        let script = format!("@echo off\r\necho %{canary_name}%\r\n");
        assert!(std::fs::write(&bat, script).is_ok());

        let res = run_scoped(&dirs.base_cmd("run.cmd"));
        // SAFETY: Cleaning up the test-only env var immediately after `run_scoped`.
        unsafe { std::env::remove_var(canary_name) };

        assert!(res.is_ok(), "run_scoped failed: {res:?}");
        let out = res.ok();
        let stdout = out.as_ref().map_or_else(String::new, |o| {
            String::from_utf8_lossy(&o.stdout).into_owned()
        });
        assert!(
            !stdout.contains(canary_val),
            "ESCAPE: parent env variable leaked into child: {stdout:?}"
        );
    }

    #[test]
    fn broad_root_is_rejected() {
        let dirs = TestDirs::new("broad");
        let mut cmd = dirs.base_cmd("run.cmd");
        cmd.write_roots = vec![std::env::temp_dir()];
        let res = run_scoped(&cmd);
        assert!(res.is_err(), "expected broad %TEMP% root to be rejected");
    }

    #[test]
    fn dpapi_valid_header_with_corrupt_body_fails_without_leaking() {
        let mut blob = crate::dpapi::DPAPI_HEADER.to_vec();
        blob.extend_from_slice(b"CORRUPT_PAYLOAD_CANARY_XYZ");
        let err = dpapi_unprotect_current_user(&blob)
            .err()
            .unwrap_or_default();
        assert_ne!(err, "");
        assert!(!err.contains("CORRUPT_PAYLOAD"));
        assert!(!err.contains("CANARY_XYZ"));
    }

    #[test]
    fn cwd_with_embedded_nul_rejected_in_run_and_spawn_piped() {
        let dirs = TestDirs::new("nul-cwd");
        let nul_cwd = PathBuf::from(format!("{}\0evil", dirs.write_root.display()));

        let mut scoped = dirs.base_cmd("run.cmd");
        scoped.cwd = nul_cwd.clone();
        let scoped_err = run_scoped(&scoped).err().unwrap_or_default();
        assert!(
            scoped_err.to_ascii_lowercase().contains("nul"),
            "expected NUL error from run_scoped, got: {scoped_err:?}"
        );

        let host_cmd = crate::HostProcessCommand {
            program: dirs.cmd_exe.clone(),
            args: vec!["/C".to_string(), "echo ok".to_string()],
            cwd: nul_cwd.clone(),
            env: dirs.minimal_env(),
            timeout: Duration::from_secs(5),
            cancel: None,
            output_cap_bytes: 1024,
        };
        let host_err = crate::run_host_in_job(&host_cmd).err().unwrap_or_default();
        assert!(
            host_err.to_ascii_lowercase().contains("nul"),
            "expected NUL error from run_host_in_job, got: {host_err:?}"
        );

        let piped_cmd = crate::HostPipedCommand {
            program: dirs.cmd_exe.clone(),
            args: vec!["/C".to_string(), "echo ok".to_string()],
            cwd: nul_cwd,
            env: dirs.minimal_env(),
        };
        let piped_err = crate::spawn_host_in_job(&piped_cmd).err();
        assert!(
            matches!(piped_err, Some(crate::HostSpawnError::InvalidInput { .. })),
            "expected InvalidInput from spawn_host_in_job, got: {piped_err:?}"
        );
    }

    #[test]
    fn spawn_host_in_job_kills_grandchild_holding_stdout_on_drop() -> Result<(), String> {
        use std::io::Read;

        let dirs = TestDirs::new("piped-drop");
        let spawn_scenario = |tag: &str| -> Result<_, String> {
            let parent_bat = dirs.write_root.join(format!("parent_{tag}.cmd"));
            let grand_bat = dirs.write_root.join(format!("grand_{tag}.cmd"));
            let started = dirs.write_root.join(format!("started_{tag}.txt"));
            let marker = dirs.write_root.join(format!("marker_{tag}.txt"));

            let grand_src = format!(
                "@echo off\r\necho GRAND_STARTED\r\necho STARTED> \"{}\"\r\nping -n 4 127.0.0.1 >nul\r\necho SURVIVED> \"{}\"\r\n",
                started.display(),
                marker.display()
            );
            let parent_src = format!(
                "@echo off\r\nstart \"\" /b \"{}\" /C \"{}\"\r\nexit /b 0\r\n",
                dirs.cmd_exe,
                grand_bat.display()
            );
            std::fs::write(&grand_bat, grand_src).map_err(|e| e.to_string())?;
            std::fs::write(&parent_bat, parent_src).map_err(|e| e.to_string())?;

            let cmd = crate::HostPipedCommand {
                program: dirs.cmd_exe.clone(),
                args: vec!["/C".to_string(), parent_bat.to_string_lossy().into_owned()],
                cwd: dirs.write_root.clone(),
                env: dirs.minimal_env(),
            };
            let mut child = crate::spawn_host_in_job(&cmd)
                .map_err(|e| format!("spawn_host_in_job({tag}) failed: {e}"))?;
            let mut stdout = child
                .take_stdout()
                .ok_or_else(|| format!("expected stdout pipe for {tag}"))?;
            let reader = thread::spawn(move || {
                let mut buf = Vec::new();
                let res = stdout.read_to_end(&mut buf);
                (res, buf)
            });

            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if started.exists() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            if !started.exists() {
                return Err(format!("grandchild ({tag}) never started"));
            }
            Ok((child, reader, marker))
        };

        // Case A: Drop kills detached grandchild holding stdout open.
        let (child_drop, reader_drop, marker_drop) = spawn_scenario("drop")?;
        let drop_start = Instant::now();
        drop(child_drop);
        let drop_eof = reader_drop
            .join()
            .map_err(|_| "drop reader thread panicked".to_string())?;
        assert!(
            drop_eof.0.is_ok(),
            "drop stdout read error: {:?}",
            drop_eof.0
        );
        let drop_elapsed = drop_start.elapsed();
        assert!(
            drop_elapsed < Duration::from_secs(2),
            "stdout did not hit EOF promptly after drop: {drop_elapsed:?}"
        );

        // Case B: kill_tree() kills detached grandchild holding stdout open.
        let (mut child_kill, reader_kill, marker_kill) = spawn_scenario("kill")?;
        let kill_start = Instant::now();
        child_kill.kill_tree();
        let kill_eof = reader_kill
            .join()
            .map_err(|_| "kill reader thread panicked".to_string())?;
        assert!(
            kill_eof.0.is_ok(),
            "kill stdout read error: {:?}",
            kill_eof.0
        );
        let kill_elapsed = kill_start.elapsed();
        assert!(
            kill_elapsed < Duration::from_secs(2),
            "stdout did not hit EOF promptly after kill_tree: {kill_elapsed:?}"
        );
        let _ = child_kill.wait_millis(1000);
        drop(child_kill);

        thread::sleep(Duration::from_millis(3500));
        assert!(
            !marker_drop.exists(),
            "grandchild survived HostPipedChild drop and wrote marker"
        );
        assert!(
            !marker_kill.exists(),
            "grandchild survived kill_tree() and wrote marker"
        );
        Ok(())
    }

    #[test]
    fn child_process_armed_drop_terminates_suspended_child() -> Result<(), String> {
        use std::ffi::c_void;
        use windows::Win32::Foundation::{
            DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, WAIT_OBJECT_0,
        };
        use windows::Win32::System::Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateProcessW, GetCurrentProcess,
            GetExitCodeProcess, PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
        };
        use windows::core::{PCWSTR, PWSTR};

        let dirs = TestDirs::new("armed-drop");
        let mut cmd_line = crate::handles::to_wide(&format!(
            "\"{}\" /C ping -n 20 127.0.0.1 >nul",
            dirs.cmd_exe
        ));
        let app_w = crate::handles::to_wide(&dirs.cmd_exe);
        let cwd_w = crate::handles::to_wide(&dirs.write_root.to_string_lossy());
        let si = STARTUPINFOW {
            cb: u32::try_from(std::mem::size_of::<STARTUPINFOW>()).unwrap_or(0),
            ..STARTUPINFOW::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        // SAFETY: All wide strings, `si`, and `pi` are valid for the synchronous call.
        let created = unsafe {
            CreateProcessW(
                PCWSTR(app_w.as_ptr()),
                Some(PWSTR(cmd_line.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_SUSPENDED | CREATE_NO_WINDOW,
                Some(std::ptr::null::<c_void>()),
                PCWSTR(cwd_w.as_ptr()),
                &raw const si,
                &raw mut pi,
            )
        };
        created.map_err(|e| format!("CreateProcessW failed: {e:?}"))?;

        let child = crate::handles::ChildProcess::from_pi(pi)?;

        let mut dup_raw = HANDLE::default();
        // SAFETY: Current process pseudo-handle and `child` process handle are valid.
        let dup_res = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                child.process_raw(),
                GetCurrentProcess(),
                &raw mut dup_raw,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )
        };
        dup_res.map_err(|e| format!("DuplicateHandle failed: {e:?}"))?;
        let dup = crate::handles::OwnedHandle::from_raw(dup_raw, "DuplicateHandle")?;

        // Drop armed ChildProcess without disarming or resuming it.
        drop(child);

        // SAFETY: `dup` is a valid duplicated process handle.
        let wait = unsafe { WaitForSingleObject(dup.raw(), 2_000) };
        assert_eq!(
            wait, WAIT_OBJECT_0,
            "armed ChildProcess drop did not terminate suspended child"
        );
        let mut exit_code: u32 = 0;
        // SAFETY: Process has signaled and `exit_code` is writable stack storage.
        let got_code = unsafe { GetExitCodeProcess(dup.raw(), &raw mut exit_code) };
        got_code.map_err(|e| format!("GetExitCodeProcess failed: {e:?}"))?;
        assert_eq!(exit_code, 1, "expected terminated exit code 1");
        Ok(())
    }

    #[test]
    fn spawn_host_in_job_reports_spawn_error_distinct_from_io() {
        let dirs = TestDirs::new("spawn-err");
        let missing = dirs
            .base
            .join("openagent-definitely-missing-executable-12345.exe");
        let cmd = crate::HostPipedCommand {
            program: missing.to_string_lossy().into_owned(),
            args: Vec::new(),
            cwd: dirs.write_root.clone(),
            env: dirs.minimal_env(),
        };
        let res = crate::spawn_host_in_job(&cmd);
        assert!(
            matches!(res, Err(crate::HostSpawnError::Spawn { .. })),
            "expected HostSpawnError::Spawn, got: {res:?}"
        );
    }
}
