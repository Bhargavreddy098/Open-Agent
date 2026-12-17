"""Real-window check of the redesigned conversation shell.

Drives the debug driver binary with an empty data directory (no provider
connected) and checks what the real window shows: the empty state, the
composer's controls and geometry at two window sizes, the inline error card
when a send has no model yet, the mode switch, and both appearances. The
provider-backed conversation flows are covered by the headless UI integration
tests in `apps/desktop/native/tests/chat_research.rs`; the loopback mock
gateway harness (`run-phase-7-chat-perf.py`) stops at the same provider
connection step on this working tree with or without the redesign.

Usage (repo root, after building the driver binary):

  cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver
  python docs/gpui-migration/evidence/run-chat-redesign.py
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
EVIDENCE = REPO_ROOT / "docs/gpui-migration/evidence"
REPORT = EVIDENCE / "chat-redesign-runtime.json"


class Driver:
    def __init__(self, exe: Path, env: dict[str, str]) -> None:
        environment = os.environ.copy()
        environment.update(env)
        environment["GPUI_KIT_DRIVER"] = "stdin"
        environment["GPUI_KIT_DRIVER_SIZE"] = "1000x720"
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

    def wait_for(self, command: str, predicate, timeout_s: float = 30.0) -> dict:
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


def first_element(reply: dict) -> dict:
    elements = reply.get("elements") or []
    return elements[0] if elements else {}


def label_of(reply: dict) -> str:
    return first_element(reply).get("label") or ""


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


def inside(bounds: dict, width: float, height: float) -> bool:
    if not bounds:
        return False
    x = bounds.get("x", -1)
    y = bounds.get("y", -1)
    return x >= 0 and y >= 0 and x + bounds.get("width", 0) <= width + 0.5 and y + bounds.get(
        "height", 0
    ) <= height + 0.5


def main() -> int:
    if not EXE.exists():
        print(f"Missing driver build at {EXE}", file=sys.stderr)
        return 2

    workdir = Path(tempfile.mkdtemp(prefix="openagent-chat-redesign-"))
    data_dir = workdir / "data"
    data_dir.mkdir(parents=True, exist_ok=True)
    report: dict = {
        "capturedAtUtc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "steps": {},
        "screenshots": [],
        "failures": [],
    }
    driver = None
    try:
        driver = Driver(EXE, {"OPENAGENT_DATA_DIR": str(data_dir)})
        windows = driver.send("windows")
        report["steps"]["windows"] = windows.get("count", windows)

        driver.send("frame")
        empty = driver.send("find id:transcript-empty")
        report["steps"]["emptyState"] = has_element(empty)
        if not has_element(empty):
            report["failures"].append("the empty conversation state is missing")

        composer = first_element(driver.send("find id:composer"))
        report["steps"]["composer"] = composer
        if not inside(composer.get("bounds", {}), 1000, 720):
            report["failures"].append("the composer is outside the 1000x720 window")

        for control in ("chat-input", "model-picker", "send"):
            found = driver.send(f"find id:{control}")
            if not has_element(found):
                report["failures"].append(f"the composer is missing {control}")
            elif not first_element(found).get("visible"):
                report["failures"].append(f"{control} is not visible")

        for removed in ("mode-chat", "mode-agent"):
            if has_element(driver.send(f"find id:{removed}")):
                report["failures"].append(f"unexpected legacy mode toggle {removed}")

        # A send with no model keeps the draft and explains itself inline.
        driver.send("click id:chat-input")
        typed = driver.send("type Hello there")
        report["steps"]["typedCharacters"] = typed.get("characters")
        driver.send("key enter")
        driver.send("frame")
        error = driver.wait_for("find id:chat-error", has_element, timeout_s=5.0)
        report["steps"]["sendWithoutModelError"] = label_of(error)
        if "Connect a provider" not in label_of(error):
            report["failures"].append("a send without a model did not show its inline error")

        # Both appearances keep the composer and controls inside the window.
        for appearance in ("dark", "light"):
            driver.send(f"appearance {appearance}")
            driver.send("frame")
            bounds = first_element(driver.send("find id:composer")).get("bounds", {})
            if not inside(bounds, 1000, 720):
                report["failures"].append(
                    f"the composer left the window in {appearance} appearance"
                )
            shot = driver.send(
                f"screenshot {EVIDENCE / f'chat-redesign-{appearance}.png'}"
            )
            report["screenshots"].append(shot)

        # The minimum window keeps the composer usable and inside the frame.
        resized = driver.send("resize 760 560")
        driver.send("frame")
        resized_bounds = first_element(driver.send("find id:composer")).get("bounds", {})
        input_bounds = first_element(driver.send("find id:chat-input")).get("bounds", {})
        report["steps"]["minimumWindow"] = {
            "resize": resized.get("ok"),
            "composer": resized_bounds,
            "input": input_bounds,
        }
        if not inside(resized_bounds, 760, 560):
            report["failures"].append("the composer overflowed the 760x560 window")
        if not inside(input_bounds, 760, 560):
            report["failures"].append("the message input overflowed the 760x560 window")

        shot = driver.send(f"screenshot {EVIDENCE / 'chat-redesign-shell.png'}")
        report["screenshots"].append(shot)
        if not shot.get("ok"):
            report["steps"]["screenshotNote"] = (
                "the Windows driver has no offscreen renderer; visual facts rest on "
                "measured element bounds and headless UI tests"
            )
    except Exception as error:  # noqa: BLE001 - the report records the failure
        report["failures"].append(str(error))
    finally:
        if driver is not None:
            driver.close()
        time.sleep(1.0)
        report["orphanSidecarPids"] = sidecar_pids()
        if report["orphanSidecarPids"]:
            report["failures"].append("a Bun sidecar process survived quit")
        REPORT.write_text(json.dumps(report, indent=2), encoding="utf-8")
        shutil.rmtree(data_dir.parent, ignore_errors=True)

    print(json.dumps(report, indent=2))
    return 0 if not report["failures"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
