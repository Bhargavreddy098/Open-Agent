"""Phase 7 chat responsiveness harness for the native GPUI Kit shell.

Runs the real debug binary against a loopback mock Bifrost gateway and the
supervised Bun sidecar, and measures how long a short reply and a 120-chunk
long transcript take to reach their terminal status. The numbers are compared
with the Phase 0 legacy baseline recorded in `runtime-baseline.json`
(`chatFirstResponse`: 528 ms, `longTranscript`: 942 ms).

Usage (repo root, after building the driver binary):

  cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver
  bun run docs/gpui-migration/evidence/mock-bifrost.ts   # started by this script
  python docs/gpui-migration/evidence/run-phase-7-chat-perf.py
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
EXE = REPO_ROOT / "apps/desktop/native/target/debug/openagent-native.exe"
MOCK = REPO_ROOT / "docs/gpui-migration/evidence/mock-bifrost.ts"
EVIDENCE = REPO_ROOT / "docs/gpui-migration/evidence"
REPORT = EVIDENCE / "phase-7-chat-perf.json"


class Driver:
    def __init__(self, exe: Path, env: dict[str, str]) -> None:
        environment = os.environ.copy()
        environment.update(env)
        environment["GPUI_KIT_DRIVER"] = "stdin"
        environment["GPUI_KIT_DRIVER_SIZE"] = "1000x700"
        self.process = subprocess.Popen(
            [str(exe)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            cwd=str(REPO_ROOT),
            env=environment,
            text=True,
            encoding="utf-8",
            bufsize=1,
        )

    def send(self, command: str) -> dict:
        assert self.process.stdin is not None
        self.process.stdin.write(command + "\n")
        self.process.stdin.flush()
        assert self.process.stdout is not None
        line = self.process.stdout.readline()
        return json.loads(line) if line.strip() else {"ok": False, "error": "no reply"}

    def wait_for(self, command: str, predicate, timeout_s: float = 60.0) -> dict:
        deadline = time.perf_counter() + timeout_s
        last: dict = {}
        while time.perf_counter() < deadline:
            last = self.send(command)
            if predicate(last):
                return last
            time.sleep(0.05)
        return last

    def close(self) -> None:
        try:
            self.send("quit")
        except Exception:
            pass
        try:
            self.process.wait(timeout=20)
        except subprocess.TimeoutExpired:
            self.process.kill()


def first_label(reply: dict) -> str:
    elements = reply.get("elements") or []
    return (elements[0].get("label") or "") if elements else ""


def has_element(reply: dict) -> bool:
    return bool(reply.get("count"))


def sidecar_pids() -> list[int]:
    output = subprocess.run(
        [
            "powershell",
            "-NoProfile",
            "-Command",
            "(Get-CimInstance Win32_Process -Filter \"Name = 'bun.exe'\" | "
            "Where-Object { $_.CommandLine -match 'sidecar' } | "
            "ForEach-Object { $_.ProcessId })",
        ],
        capture_output=True,
        text=True,
        check=False,
    ).stdout
    return [int(line) for line in output.split() if line.strip().isdigit()]


def wait_for_port_file(path: Path, timeout_s: float = 30.0) -> str:
    deadline = time.perf_counter() + timeout_s
    while time.perf_counter() < deadline:
        if path.exists():
            text = path.read_text(encoding="utf-8").strip()
            if text:
                return text
        time.sleep(0.1)
    raise RuntimeError("mock Bifrost did not write its port file")


def main() -> int:
    if not EXE.exists():
        print(f"Missing driver build at {EXE}", file=sys.stderr)
        return 2

    workdir = Path(tempfile.mkdtemp(prefix="openagent-phase-7-chat-"))
    port_file = workdir / "port.txt"
    log_file = workdir / "bifrost.jsonl"
    data_dir = workdir / "data"
    data_dir.mkdir(parents=True, exist_ok=True)

    mock_env = os.environ.copy()
    mock_env["MOCK_BIFROST_PORT_FILE"] = str(port_file)
    mock_env["MOCK_BIFROST_LOG_FILE"] = str(log_file)
    mock = subprocess.Popen(
        ["bun", "run", str(MOCK)],
        cwd=str(REPO_ROOT),
        env=mock_env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )

    report: dict = {
        "capturedAtUtc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "steps": {},
        "measurements": {},
        "screenshots": [],
        "failures": [],
    }

    driver = None
    try:
        port = wait_for_port_file(port_file)
        report["steps"]["mockBifrostPort"] = port

        driver = Driver(
            EXE,
            {
                "OPENAGENT_DATA_DIR": str(data_dir),
                "OPENAGENT_ENABLE_FIXTURE_TOOL": "1",
                "BIFROST_BASE_URL": f"http://127.0.0.1:{port}/v1",  # the SDK posts to {baseURL}/chat/completions
                "BIFROST_MANAGEMENT_URL": f"http://127.0.0.1:{port}",
                "BIFROST_MANAGEMENT_USERNAME": "phase0-admin",
                "BIFROST_MANAGEMENT_PASSWORD": "phase0-pass",
            },
        )
        driver.send("windows")

        # Settings owns the runtime status and the provider catalog.
        driver.send("click label:Settings")
        status = driver.wait_for(
            "find id:runtime-status",
            lambda reply: "Running" in first_label(reply),
            timeout_s=90.0,
        )
        report["steps"]["runtimeStatus"] = first_label(status)
        if "Running" not in first_label(status):
            report["failures"].append("sidecar never reported Running")

        driver.send("click id:settings-providers")
        connect = driver.wait_for(
            "find id:connect:anthropic",
            has_element,
            timeout_s=60.0,
        )
        if not has_element(connect):
            report["failures"].append("the mock provider catalog never offered a connect button")
            raise SystemExit(_finish(report, driver, mock, log_file, data_dir))

        # The Settings surface is taller than the window: wheel down until each
        # control is on screen before driving it.
        def scroll_until_visible(command: str) -> bool:
            for _ in range(14):
                found = driver.send(command)
                elements = found.get("elements") or []
                if elements and elements[0].get("visible"):
                    return True
                driver.send("scroll 500 400 0 -400")
                time.sleep(0.2)
            return False

        if not scroll_until_visible("find id:connect:anthropic"):
            report["failures"].append("the Connect control never became visible")
            raise SystemExit(_finish(report, driver, mock, log_file, data_dir))
        driver.send("click id:connect:anthropic")

        if not scroll_until_visible("find id:connection-api-key"):
            report["failures"].append("the API key field never became visible")
            raise SystemExit(_finish(report, driver, mock, log_file, data_dir))
        driver.send("click id:connection-api-key")
        driver.send("type sk-mock-key")
        driver.send("click id:connection-submit")
        connected = driver.wait_for(
            "find id:connections-list", has_element, timeout_s=30.0
        )
        if not has_element(connected):
            report["failures"].append("the connection was not created")
            raise SystemExit(_finish(report, driver, mock, log_file, data_dir))
        report["steps"]["connected"] = True

        # Pick the connected model for chat.
        driver.send("click label:Close")
        driver.send("click id:model-picker")
        driver.wait_for("find id:model-picker-list", has_element, timeout_s=20.0)
        option = driver.send("find role:button within=model-picker-dialog")
        labels = [
            element.get("label")
            for element in (option.get("elements") or [])
            if element.get("label") and "/" in (element.get("label") or "")
        ]
        report["steps"]["modelOptions"] = labels
        if not labels:
            report["failures"].append("the model picker listed no models")
            raise SystemExit(_finish(report, driver, mock, log_file, data_dir))
        # The option label contains " / ", so the selector value must be quoted.
        picked = driver.send(f'click label:"{labels[0]}"')
        if not picked.get("ok"):
            report["failures"].append(f"picking the model failed: {picked}")
            raise SystemExit(_finish(report, driver, mock, log_file, data_dir))

        def send_and_time(prompt: str, expected: str) -> float | None:
            # Selecting a model returns focus to the composer, so typing goes
            # straight into it; clicking the wrapper would blur the input.
            typed = driver.send(f"type {prompt}")
            if typed.get("characters", 0) != len(prompt):
                report["failures"].append(
                    f"the composer only accepted {typed.get('characters')} of "
                    f"{len(prompt)} characters for {prompt!r}"
                )
                return None
            started = time.perf_counter()
            reply = driver.send("key enter")
            if not reply.get("ok"):
                report["failures"].append(f"typing {prompt!r} and Enter was refused: {reply}")
                return None
            final = driver.wait_for(
                "find id:chat-status",
                lambda state: expected in first_label(state),
                timeout_s=60.0,
            )
            elapsed = (time.perf_counter() - started) * 1000
            if expected not in first_label(final):
                error = driver.send("find id:chat-error")
                report["failures"].append(
                    f"{prompt!r} never reached a terminal status; "
                    f"status was {first_label(final)!r}, error was "
                    f"{first_label(error)!r}"
                )
                return None
            return round(elapsed, 1)

        report["measurements"]["firstResponseMs"] = send_and_time("Hello", "tokens")
        shot = driver.send(f"screenshot {EVIDENCE / 'phase-7-chat.png'}")
        report["screenshots"].append(shot.get("path"))
        report["measurements"]["longTranscriptMs"] = send_and_time(
            "LONG_TRANSCRIPT", "tokens"
        )
        shot = driver.send(f"screenshot {EVIDENCE / 'phase-7-chat-long.png'}")
        report["screenshots"].append(shot.get("path"))
    except SystemExit as exit_signal:
        return int(exit_signal.code or 0)
    except Exception as error:  # noqa: BLE001 - the report records the failure
        report["failures"].append(str(error))
    finally:
        pass

    return _finish(report, driver, mock, log_file, data_dir)


def _finish(report: dict, driver, mock, log_file: Path, data_dir: Path) -> int:
    if driver is not None:
        driver.close()
    mock.terminate()
    time.sleep(1.0)
    report["orphanSidecarPids"] = sidecar_pids()
    if report["orphanSidecarPids"]:
        report["failures"].append("a Bun sidecar process survived quit")
    if log_file.exists():
        report["gatewayRequests"] = [
            json.loads(line) for line in log_file.read_text(encoding="utf-8").splitlines() if line
        ]
    REPORT.write_text(json.dumps(report, indent=2), encoding="utf-8")
    shutil.rmtree(data_dir.parent, ignore_errors=True)
    print(json.dumps(report, indent=2))
    return 0 if not report["failures"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
