"""Phase 8 Windows release rehearsal for the native GPUI Kit shell.

Exercises the *release* executable, copied out of the repository checkout, in
three rehearsals:

  1. Fresh profile - window opens, sidecar reaches Running, Settings renders,
     appearance and text zoom are changed and written to preferences.json,
     clean exit with no orphan Bun child.
  2. Existing test profile - preferences and an existing provider connection
     (created with the debug driver build and stored in the Windows Credential
     Manager / data dir) are restored; the model picker offers the connected
     model; a real chat reply streams to a terminal status against the loopback
     mock gateway; clean exit.
  3. Rollback - the candidate is broken on purpose (bundled sidecar removed),
     the failure is visible in the runtime panel, the preserved copy is put
     back and the app works again without touching user data.

Also records the release executable's PE imports, version/icon resource and the
absence of any WebView2 dependency.

The GPUI Kit stdin driver only runs in debug builds, so the shipped binary is
driven through Windows UI Automation (`uia-driver.ps1`).

Usage (repo root, after staging with `bun run scripts/package-native-windows.ts`):

  python docs/gpui-migration/evidence/run-phase-8-rehearsal.py
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor, TimeoutError as FutureTimeout
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
STAGE = REPO_ROOT / "dist" / "native-windows"
EVIDENCE = REPO_ROOT / "docs" / "gpui-migration" / "evidence"
UIA_DRIVER = EVIDENCE / "uia-driver.ps1"
MOCK = EVIDENCE / "mock-bifrost.ts"
DEBUG_DRIVER_EXE = REPO_ROOT / "apps/desktop/native/target/debug/openagent-native.exe"
REPORT = EVIDENCE / "phase-8-rehearsal.json"


# ------------------------------------------------------------------ helpers


def powershell(script: str) -> str:
    result = subprocess.run(
        ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script],
        capture_output=True,
        text=True,
        check=False,
    )
    return result.stdout.strip()


def uia(pid: int, *args: str) -> str:
    result = subprocess.run(
        ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(UIA_DRIVER), str(pid), *args],
        capture_output=True,
        text=True,
        check=False,
    )
    return result.stdout.strip()


def uia_statuses(pid: int) -> list[str]:
    return [
        line.removeprefix("STATUS=")
        for line in uia(pid, "statuses").splitlines()
        if line.startswith("STATUS=")
    ]


def wait_for_status(pid: int, needle: str, timeout_s: float = 90.0) -> tuple[bool, list[str]]:
    deadline = time.perf_counter() + timeout_s
    last: list[str] = []
    while time.perf_counter() < deadline:
        last = uia_statuses(pid)
        if any(needle in status for status in last):
            return True, last
        time.sleep(0.5)
    return False, last


def wait_for_name(pid: int, name: str, timeout_s: float = 30.0) -> bool:
    deadline = time.perf_counter() + timeout_s
    while time.perf_counter() < deadline:
        reply = uia(pid, "count", name)
        if reply.startswith("COUNT=") and reply != "COUNT=0":
            return True
        time.sleep(0.4)
    return False


def wait_for_connection_row(pid: int, timeout_s: float = 25.0) -> bool:
    """Polls Settings until the restored connection row is on screen."""
    deadline = time.perf_counter() + timeout_s
    while time.perf_counter() < deadline:
        if "Anthropic: connected" in uia(pid, "dump"):
            return True
        time.sleep(0.6)
    return False


def wait_for_no_sidecar(marker: str, timeout_s: float = 20.0) -> tuple[list[int], float]:
    """Polls until the Bun sidecar child is gone; returns (leftover pids, seconds)."""
    started = time.perf_counter()
    deadline = started + timeout_s
    while time.perf_counter() < deadline:
        leftover = bun_sidecar_pids(marker)
        if not leftover:
            return [], round(time.perf_counter() - started, 1)
        time.sleep(0.5)
    return bun_sidecar_pids(marker), round(time.perf_counter() - started, 1)


def wait_for_ui(pid: int, timeout_s: float = 60.0) -> bool:
    """Waits until the window has published its accessible tree.

    A fixed sleep is not enough: window creation waits for the sidecar
    handshake, so the first frame can land several seconds after launch.
    """
    return wait_for_name(pid, "Settings", timeout_s=timeout_s)


def type_into(pid: int, element_name: str, text: str) -> str:
    """Focuses a control and types into it with the real keyboard path.

    GPUI text inputs expose `ValuePattern` for reading but ignore `SetValue`,
    so typing goes through SetFocus + SendKeys with the window in the
    foreground. `text` must stay free of SendKeys metacharacters.
    """
    result = subprocess.run(
        [
            "powershell",
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            (
                "Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms; "
                "Add-Type 'using System; using System.Runtime.InteropServices; "
                'public static class Native { [DllImport("user32.dll")] '
                "public static extern bool SetForegroundWindow(IntPtr handle); }'; "
                f"$proc = Get-Process -Id {pid}; "
                "$root = [System.Windows.Automation.AutomationElement]::RootElement; "
                "$cond = New-Object System.Windows.Automation.PropertyCondition("
                "[System.Windows.Automation.AutomationElement]::ProcessIdProperty, "
                f"{pid}); "
                "$win = $root.FindFirst([System.Windows.Automation.TreeScope]::Children, $cond); "
                "$nameCond = New-Object System.Windows.Automation.PropertyCondition("
                "[System.Windows.Automation.AutomationElement]::NameProperty, "
                f"'{element_name}'); "
                "$el = $win.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $nameCond); "
                "if ($null -eq $el) { Write-Output 'NOELEMENT'; exit 1 }; "
                "$null = [Native]::SetForegroundWindow($proc.MainWindowHandle); "
                "$el.SetFocus(); Start-Sleep -Milliseconds 250; "
                f"[System.Windows.Forms.SendKeys]::SendWait('{text}'); Write-Output 'TYPED'"
            ),
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    return (result.stdout + result.stderr).strip()


def wait_for_enabled(pid: int, name: str, timeout_s: float = 45.0) -> bool:
    deadline = time.perf_counter() + timeout_s
    while time.perf_counter() < deadline:
        if uia(pid, "enabled", name) == "ENABLED=true":
            return True
        time.sleep(0.5)
    return False


def launch(exe: Path, cwd: Path, env_extra: dict[str, str]) -> subprocess.Popen:
    environment = os.environ.copy()
    environment.update(env_extra)
    return subprocess.Popen(
        [str(exe)],
        cwd=str(cwd),
        env=environment,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )


def close_window(pid: int, process: subprocess.Popen) -> int | None:
    """Closes the main window through WM_CLOSE so the app's quit hook runs."""
    powershell(
        f"$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; "
        f"if ($p) {{ $null = $p.CloseMainWindow(); $null = $p.WaitForExit(20000) }}"
    )
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
    return process.poll()


def bun_sidecar_pids(match: str) -> list[int]:
    marker = match.replace("'", "''")
    output = powershell(
        "(Get-CimInstance Win32_Process -Filter \"Name = 'bun.exe'\" | "
        f"Where-Object {{ $_.CommandLine -and $_.CommandLine.Replace('\\', '/').Contains('{marker}') }} | "
        "ForEach-Object { $_.ProcessId })"
    )
    return [int(line) for line in output.split() if line.strip().isdigit()]


def webview_process_count() -> int:
    output = powershell(
        "@(Get-Process msedgewebview2 -ErrorAction SilentlyContinue).Count"
    )
    return int(output) if output.isdigit() else 0


def pe_imports(path: Path) -> list[str]:
    """Reads the DLL import names straight out of the PE import table."""
    data = path.read_bytes()
    pe_offset = int.from_bytes(data[0x3C:0x40], "little")
    coff = pe_offset + 4
    section_count = int.from_bytes(data[coff + 2 : coff + 4], "little")
    optional_size = int.from_bytes(data[coff + 16 : coff + 18], "little")
    optional = coff + 20
    magic = int.from_bytes(data[optional : optional + 2], "little")
    data_dirs = optional + (112 if magic == 0x20B else 96)
    import_rva = int.from_bytes(data[data_dirs + 8 : data_dirs + 12], "little")

    sections: list[tuple[int, int, int, int]] = []
    table = optional + optional_size
    for index in range(section_count):
        entry = table + index * 40
        virtual_size = int.from_bytes(data[entry + 8 : entry + 12], "little")
        virtual_address = int.from_bytes(data[entry + 12 : entry + 16], "little")
        raw_size = int.from_bytes(data[entry + 16 : entry + 20], "little")
        raw_pointer = int.from_bytes(data[entry + 20 : entry + 24], "little")
        sections.append((virtual_address, virtual_size, raw_pointer, raw_size))

    def rva_to_offset(rva: int) -> int | None:
        for virtual_address, virtual_size, raw_pointer, raw_size in sections:
            extent = max(virtual_size, raw_size)
            if virtual_address <= rva < virtual_address + extent:
                return raw_pointer + (rva - virtual_address)
        return None

    names: list[str] = []
    descriptor = rva_to_offset(import_rva)
    while descriptor is not None:
        name_rva = int.from_bytes(data[descriptor + 12 : descriptor + 16], "little")
        if name_rva == 0:
            break
        name_offset = rva_to_offset(name_rva)
        if name_offset is None:
            break
        end = data.index(b"\0", name_offset)
        names.append(data[name_offset:end].decode("utf-8", errors="replace"))
        descriptor += 20
    return names


def read_preferences(profile: Path) -> dict:
    path = profile / "openagent" / "preferences.json"
    if not path.is_file():
        return {}
    return json.loads(path.read_text(encoding="utf-8"))


# ------------------------------------------------------------------- steps


def start_mock(workdir: Path) -> tuple[subprocess.Popen, str, Path]:
    port_file = workdir / "mock-port.txt"
    log_file = workdir / "mock-log.jsonl"
    environment = os.environ.copy()
    environment["MOCK_BIFROST_PORT_FILE"] = str(port_file)
    environment["MOCK_BIFROST_LOG_FILE"] = str(log_file)
    mock = subprocess.Popen(
        ["bun", "run", str(MOCK)],
        cwd=str(REPO_ROOT),
        env=environment,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    deadline = time.perf_counter() + 30
    while time.perf_counter() < deadline:
        if port_file.exists() and port_file.read_text(encoding="utf-8").strip():
            return mock, port_file.read_text(encoding="utf-8").strip(), log_file
        time.sleep(0.1)
    raise RuntimeError("mock Bifrost did not start")


def gateway_env(port: str) -> dict[str, str]:
    return {
        "BIFROST_BASE_URL": f"http://127.0.0.1:{port}/v1",
        "BIFROST_MANAGEMENT_URL": f"http://127.0.0.1:{port}",
        "BIFROST_MANAGEMENT_USERNAME": "phase0-admin",
        "BIFROST_MANAGEMENT_PASSWORD": "phase0-pass",
        "OPENAGENT_ENABLE_FIXTURE_TOOL": "1",
    }


def seed_connection_with_debug_driver(profile: Path, env: dict[str, str]) -> dict:
    """Creates the provider connection using the debug driver build.

    The driver is debug-only, so the existing-profile rehearsal seeds the
    connection through it against the same data dir and OS keychain the release
    build will read.
    """
    environment = os.environ.copy()
    environment.update(env)
    environment["GPUI_KIT_DRIVER"] = "stdin"
    environment["GPUI_KIT_DRIVER_SIZE"] = "1000x700"
    process = subprocess.Popen(
        [str(DEBUG_DRIVER_EXE)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        cwd=str(REPO_ROOT),
        env=environment,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )
    transcript: list[dict] = []

    def send(command: str) -> dict:
        assert process.stdin is not None and process.stdout is not None
        process.stdin.write(command + "\n")
        process.stdin.flush()
        reply = json.loads(process.stdout.readline())
        transcript.append({"command": command, "ok": bool(reply.get("ok"))})
        return reply

    try:
        send("windows")
        time.sleep(2)
        send("click label:Settings")
        deadline = time.perf_counter() + 60
        while time.perf_counter() < deadline:
            status = send("find id:runtime-status")
            label = ((status.get("elements") or [{}])[0]).get("label") or ""
            if "Running" in label:
                break
            time.sleep(0.4)

        def scroll_until(command: str) -> bool:
            for _ in range(16):
                found = send(command)
                elements = found.get("elements") or []
                if elements and elements[0].get("visible"):
                    return True
                send("scroll 500 400 0 -400")
                time.sleep(0.2)
            return False

        send("click id:settings-providers")
        if not scroll_until("find id:connect:anthropic"):
            return {"ok": False, "reason": "connect:anthropic never became visible"}
        send("click id:connect:anthropic")
        if not scroll_until("find id:connection-api-key"):
            return {"ok": False, "reason": "the API key field never became visible"}
        send("click id:connection-api-key")
        send("type sk-release-rehearsal")
        send("click id:connection-submit")
        connected = False
        deadline = time.perf_counter() + 30
        while time.perf_counter() < deadline:
            rows = send("find id:connections-list")
            if rows.get("count"):
                connected = True
                break
            time.sleep(0.4)
        send("quit")
        process.wait(timeout=20)
        return {"ok": connected, "commands": len(transcript)}
    except FutureTimeout:
        return {"ok": False, "reason": "the debug driver ignored stdin (build it with --features driver)"}
    except Exception as error:  # noqa: BLE001 - the report records the failure
        return {"ok": False, "reason": str(error)}
    finally:
        if process.poll() is None:
            process.kill()


def note(message: str) -> None:
    print(f"[phase-8] {message}", file=sys.stderr, flush=True)


def main() -> int:
    if not STAGE.is_dir():
        print(
            f"Missing staged release at {STAGE}. Run: bun run scripts/package-native-windows.ts",
            file=sys.stderr,
        )
        return 2
    if not DEBUG_DRIVER_EXE.exists():
        print(
            f"Missing debug driver build at {DEBUG_DRIVER_EXE}. Run: cargo build "
            "--manifest-path apps/desktop/native/Cargo.toml --locked --features driver",
            file=sys.stderr,
        )
        return 2

    workdir = Path(tempfile.mkdtemp(prefix="openagent-phase-8-"))
    candidate = workdir / "candidate"
    rollback = workdir / "rollback"
    fresh_profile = workdir / "profile-fresh"
    existing_profile = workdir / "profile-existing"
    shutil.copytree(STAGE, candidate)

    manifest = json.loads((STAGE / "manifest.json").read_text(encoding="utf-8"))
    exe = candidate / "openagent-native.exe"

    report: dict = {
        "capturedAtUtc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "candidateManifest": manifest,
        "launchDirectory": str(candidate),
        "launchDirectoryIsOutsideRepo": not str(candidate.resolve()).lower().startswith(
            str(REPO_ROOT.resolve()).lower()
        ),
        "steps": {},
        "failures": [],
    }

    # ---- 0. Release artifact properties ---------------------------------
    imports = pe_imports(exe)
    report["steps"]["releaseBinary"] = {
        "bytes": exe.stat().st_size,
        "imports": imports,
        "webviewImports": [name for name in imports if "webview" in name.lower()],
        "stageFiles": sorted(
            str(path.relative_to(candidate))
            for path in candidate.rglob("*")
            if path.is_file()
        ),
    }
    if report["steps"]["releaseBinary"]["webviewImports"]:
        report["failures"].append("the release executable imports a WebView2 DLL")

    version_info = powershell(
        f"$v = (Get-Item '{exe}').VersionInfo; "
        "Write-Output ($v.ProductName + '|' + $v.FileDescription + '|' + $v.OriginalFilename)"
    )
    icon_info = powershell(
        "Add-Type -AssemblyName System.Drawing; "
        f"$i = [System.Drawing.Icon]::ExtractAssociatedIcon('{exe}'); "
        "Write-Output ($i.Width.ToString() + 'x' + $i.Height.ToString())"
    )
    report["steps"]["releaseBinary"]["versionInfo"] = version_info
    report["steps"]["releaseBinary"]["icon"] = icon_info

    webview_before = webview_process_count()
    # Another desktop may be running. Only count children from this rehearsal.
    sidecar_marker_unix = (candidate / "sidecar" / "main.js").as_posix()
    mock, port, log_file = start_mock(workdir)
    report["steps"]["mockGatewayPort"] = port

    try:
        # ---- 1. Fresh profile -------------------------------------------
        note("fresh profile: launching release candidate")
        fresh = launch(
            exe,
            candidate,
            {"OPENAGENT_DATA_DIR": str(fresh_profile), **gateway_env(port)},
        )
        steps: dict = {}
        steps["windowOpened"] = wait_for_ui(fresh.pid)
        note(f"fresh profile: window opened={steps['windowOpened']}")
        steps["settingsInvoked"] = uia(fresh.pid, "invoke", "Settings")
        ready, statuses = wait_for_status(fresh.pid, "Sidecar Running")
        steps["sidecarRunning"] = ready
        steps["runtimeStatus"] = next((s for s in statuses if "Vault bridge" in s), None)
        if not ready:
            report["failures"].append("fresh profile: sidecar never reached Running")

        steps["appearanceInvoked"] = uia(fresh.pid, "invoke", "Dark")
        steps["zoomInvoked"] = uia(fresh.pid, "invoke", "150%")
        time.sleep(1.5)
        preferences = read_preferences(fresh_profile)
        steps["preferencesAfterChange"] = preferences
        if preferences.get("appearance") != "dark" or preferences.get("textScalePercent") != 150:
            report["failures"].append(
                f"fresh profile: preferences did not persist appearance/zoom: {preferences}"
            )

        close_window(fresh.pid, fresh)
        steps["orphanSidecars"], steps["sidecarExitSeconds"] = wait_for_no_sidecar(
            sidecar_marker_unix
        )
        if steps["orphanSidecars"]:
            report["failures"].append("fresh profile: a Bun sidecar survived exit")
        report["steps"]["freshProfile"] = steps

        # ---- 2. Existing test profile -----------------------------------
        note("existing profile: seeding a connection with the debug driver")
        seeded = seed_connection_with_debug_driver(
            existing_profile, {"OPENAGENT_DATA_DIR": str(existing_profile), **gateway_env(port)}
        )
        report["steps"]["seedExistingProfile"] = seeded
        if not seeded.get("ok"):
            report["failures"].append(f"existing profile: seeding failed: {seeded}")

        note("existing profile: launching release candidate")
        existing = launch(
            exe,
            candidate,
            {"OPENAGENT_DATA_DIR": str(existing_profile), **gateway_env(port)},
        )
        steps = {}
        steps["windowOpened"] = wait_for_ui(existing.pid)
        steps["settingsInvoked"] = uia(existing.pid, "invoke", "Settings")
        ready, statuses = wait_for_status(existing.pid, "Sidecar Running")
        steps["sidecarRunning"] = ready
        steps["runtimeStatus"] = next((s for s in statuses if "Vault bridge" in s), None)
        steps["preferencesLoaded"] = read_preferences(existing_profile)

        steps["connectionsInvoked"] = uia(existing.pid, "invoke", "Connections")
        steps["connectionRestored"] = wait_for_connection_row(existing.pid)
        if not steps["connectionRestored"]:
            report["failures"].append(
                "existing profile: the stored connection was not restored"
            )
        if not ready:
            report["failures"].append("existing profile: sidecar never reached Running")

        steps["settingsClosed"] = uia(existing.pid, "invoke", "Close")
        time.sleep(0.8)
        # The picker stays disabled until the connection's models arrive.
        steps["modelPickerEnabled"] = wait_for_enabled(existing.pid, "Select model")
        if not steps["modelPickerEnabled"]:
            report["failures"].append(
                "existing profile: the model picker never became enabled"
            )
        steps["modelPickerInvoked"] = uia(existing.pid, "invoke", "Select model")
        expected_model = "Anthropic / anthropic-chat-model"
        if wait_for_name(existing.pid, expected_model, timeout_s=15):
            steps["modelSelected"] = uia(existing.pid, "invoke", expected_model)
        else:
            steps["modelSelected"] = "MISS"
            report["failures"].append("existing profile: the model was not offered in the picker")
        time.sleep(0.8)

        prompt = "Hello from the release build"
        steps["typingResult"] = type_into(existing.pid, "Message", prompt)
        time.sleep(0.5)
        steps["composerValue"] = uia(existing.pid, "getvalue", "Message")
        if steps["composerValue"] != f"VALUE={prompt}":
            report["failures"].append(
                f"existing profile: the composer did not take the typed text: {steps['composerValue']}"
            )
        steps["sendInvoked"] = uia(existing.pid, "invoke", "Send")
        settled, statuses = wait_for_status(existing.pid, "tokens", timeout_s=45)
        steps["replySettled"] = settled
        steps["statusesAfterSend"] = statuses
        if not settled:
            report["failures"].append(
                f"existing profile: the chat reply never reached a terminal status: {statuses}"
            )
        time.sleep(1)
        steps["transcriptStatus"] = uia_statuses(existing.pid)

        close_window(existing.pid, existing)
        steps["orphanSidecars"], steps["sidecarExitSeconds"] = wait_for_no_sidecar(
            sidecar_marker_unix
        )
        if steps["orphanSidecars"]:
            report["failures"].append("existing profile: a Bun sidecar survived exit")
        report["steps"]["existingProfile"] = steps

        gateway_lines = (
            [json.loads(line) for line in log_file.read_text(encoding="utf-8").splitlines() if line]
            if log_file.exists()
            else []
        )
        report["steps"]["gatewayRequests"] = gateway_lines
        chat_requests = [
            entry
            for entry in gateway_lines
            if entry.get("route") == "/v1/chat/completions"
            and "anthropic" in str(entry.get("model", ""))
        ]
        if not chat_requests:
            report["failures"].append("the release chat never reached the gateway")
        elif chat_requests[-1].get("promptPreviewLen") != len(prompt):
            report["failures"].append(
                "the release chat sent a different prompt than the composer held: "
                f"{chat_requests[-1]}"
            )

        # ---- 3. Rollback rehearsal --------------------------------------
        note("rollback: breaking the candidate on purpose")
        shutil.copytree(candidate, rollback)
        steps = {"preservedCopy": str(rollback)}
        (candidate / "sidecar" / "main.js").unlink()
        steps["brokenCandidateHasSidecar"] = (candidate / "sidecar" / "main.js").exists()

        broken = launch(
            exe,
            candidate,
            {"OPENAGENT_DATA_DIR": str(existing_profile), **gateway_env(port)},
        )
        steps["brokenCandidateWindowOpened"] = wait_for_ui(broken.pid)
        uia(broken.pid, "invoke", "Settings")
        deadline = time.perf_counter() + 25
        failure_text = None
        while time.perf_counter() < deadline:
            for status in uia_statuses(broken.pid):
                if "Failed" in status:
                    failure_text = status
                    break
            if failure_text:
                break
            time.sleep(0.5)
        steps["brokenCandidateFailure"] = failure_text
        if not failure_text:
            report["failures"].append(
                "rollback: the broken candidate did not show a visible runtime failure"
            )
        close_window(broken.pid, broken)
        steps["brokenCandidateOrphans"], _ = wait_for_no_sidecar(sidecar_marker_unix)

        note("rollback: restoring the preserved copy")
        # Restore the preserved copy over the broken folder.
        shutil.rmtree(candidate)
        shutil.copytree(rollback, candidate)
        restored = launch(
            exe,
            candidate,
            {"OPENAGENT_DATA_DIR": str(existing_profile), **gateway_env(port)},
        )
        steps["restoredWindowOpened"] = wait_for_ui(restored.pid)
        uia(restored.pid, "invoke", "Settings")
        ready, statuses = wait_for_status(restored.pid, "Sidecar Running")
        steps["restoredRunning"] = ready
        steps["restoredPreferences"] = read_preferences(existing_profile)
        uia(restored.pid, "invoke", "Connections")
        steps["restoredConnection"] = wait_for_connection_row(restored.pid)
        if not ready:
            report["failures"].append("rollback: the restored artifact never reached Running")
        if not steps["restoredConnection"]:
            report["failures"].append("rollback: the restored artifact lost the stored connection")
        elif seeded["ok"]:
            # The temporary profile contains only the mock connection created above.
            steps["fixtureDisconnect"] = uia(
                restored.pid, "invoke-child", "Anthropic: connected", "Disconnect"
            )
            deadline = time.perf_counter() + 15
            while time.perf_counter() < deadline:
                if uia(restored.pid, "count", "Anthropic: connected") == "COUNT=0":
                    break
                time.sleep(0.4)
            else:
                report["failures"].append("the mock connection was not disconnected")
        close_window(restored.pid, restored)
        steps["restoredOrphans"], _ = wait_for_no_sidecar(sidecar_marker_unix)
        report["steps"]["rollback"] = steps
    finally:
        mock.terminate()
        try:
            mock.wait(timeout=10)
        except subprocess.TimeoutExpired:
            mock.kill()

    report["steps"]["webview"] = {
        "processesBefore": webview_before,
        "processesAfter": webview_process_count(),
        "importsContainingWebview": report["steps"]["releaseBinary"]["webviewImports"],
        "loaderDllInStage": [
            name
            for name in report["steps"]["releaseBinary"]["stageFiles"]
            if "webview" in name.lower()
        ],
    }
    shutil.rmtree(workdir, ignore_errors=True)

    REPORT.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(json.dumps(report, indent=2))
    return 0 if not report["failures"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
