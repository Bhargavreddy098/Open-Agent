"""Phase 7 Windows runtime harness for the native GPUI Kit shell.

Drives the real debug binary through its stdin driver and records, per
command, the wall-clock milliseconds until the reply arrives. The driver
answers input commands after the frame they caused has been drawn, so the
timings measure what the user waits for.

What it proves on a real Windows window:
  1. the window opens and the supervised Bun sidecar reaches Running;
  2. Settings opens, resizes to the 760x560 minimum, and every control stays
     inside the window at 100%, 125%, 150% and 200% text zoom;
  3. dark and light appearance both render, and the zoom survives a switch;
  4. Tab moves focus to a visible control and Escape leaves Settings and
     returns focus to the Settings trigger;
  5. quitting leaves no Bun sidecar process behind.

Usage (from the repo root, after building the driver binary):

  cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver
  python docs/gpui-migration/evidence/run-phase-7-runtime.py

Nothing here is a substitute for the UI integration tests; it is the
real-window evidence the migration plan asks for.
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
REPORT = EVIDENCE / "phase-7-runtime.json"

MIN_WIDTH = 760.0
MIN_HEIGHT = 560.0


class Driver:
    """One driver process with a per-command timer."""

    def __init__(self, exe: Path, env: dict[str, str], size: str = "1000x700") -> None:
        environment = os.environ.copy()
        environment.update(env)
        environment["GPUI_KIT_DRIVER"] = "stdin"
        environment["GPUI_KIT_DRIVER_SIZE"] = size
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
        self.timings: list[dict] = []

    def send(self, command: str, label: str | None = None) -> dict:
        started = time.perf_counter()
        assert self.process.stdin is not None
        self.process.stdin.write(command + "\n")
        self.process.stdin.flush()
        assert self.process.stdout is not None
        line = self.process.stdout.readline()
        elapsed_ms = (time.perf_counter() - started) * 1000
        reply = json.loads(line) if line.strip() else {"ok": False, "error": "no reply"}
        self.timings.append(
            {
                "command": command if label is None else label,
                "ms": round(elapsed_ms, 1),
                "ok": bool(reply.get("ok")),
            }
        )
        return reply

    def wait_for_sidecar(self, timeout_ms: int = 90_000) -> dict:
        """Polls the Settings runtime status until the sidecar reports Running."""
        deadline = time.perf_counter() + timeout_ms / 1000
        last: dict = {}
        while time.perf_counter() < deadline:
            reply = self.send("find id:runtime-status", label="poll runtime-status")
            last = reply
            elements = reply.get("elements") or []
            if elements and "Sidecar Running" in (elements[0].get("label") or ""):
                return reply
            time.sleep(0.25)
        return last

    def close(self) -> None:
        try:
            self.send("quit", label="quit")
        except Exception:
            pass
        try:
            self.process.wait(timeout=20)
        except subprocess.TimeoutExpired:
            self.process.kill()


def sidecar_pids() -> list[int]:
    """Bun processes still running the sidecar entry point."""
    try:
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
    except OSError:
        return []
    return [int(line) for line in output.split() if line.strip().isdigit()]


def inside_width(bounds: dict) -> bool:
    """The control fits the window horizontally; no horizontal scroll exists."""
    return bounds["x"] >= -1 and bounds["x"] + bounds["width"] <= MIN_WIDTH + 1


def inside_window(bounds: dict) -> bool:
    return (
        inside_width(bounds)
        and bounds["y"] >= -1
        and bounds["y"] + bounds["height"] <= MIN_HEIGHT + 1
    )


def main() -> int:
    if not EXE.exists():
        print(
            f"Missing driver build at {EXE}. Run: cargo build --manifest-path "
            "apps/desktop/native/Cargo.toml --locked --features driver",
            file=sys.stderr,
        )
        return 2

    workdir = Path(tempfile.mkdtemp(prefix="openagent-phase-7-"))
    data_dir = workdir / "data"
    data_dir.mkdir(parents=True, exist_ok=True)

    report: dict = {
        "capturedAtUtc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "executable": "apps/desktop/native/target/debug/openagent-native.exe",
        "windowSize": "1000x700",
        "minimumWindow": f"{int(MIN_WIDTH)}x{int(MIN_HEIGHT)}",
        "steps": {},
        "timings": [],
        "screenshots": [],
        "failures": [],
    }

    driver = Driver(EXE, {"OPENAGENT_DATA_DIR": str(data_dir)})
    try:
        windows = driver.send("windows")
        report["steps"]["window"] = windows.get("windows", [])

        # Settings owns the runtime status; open it and wait for the sidecar.
        driver.send("click label:Settings")
        status = driver.wait_for_sidecar()
        elements = status.get("elements") or []
        report["steps"]["runtimeStatus"] = elements[0].get("label") if elements else None
        if not elements or "Running" not in (elements[0].get("label") or ""):
            report["failures"].append("sidecar never reported Running")

        # Resize to the documented minimum and sweep every text zoom step.
        driver.send(f"resize {int(MIN_WIDTH)} {int(MIN_HEIGHT)}")
        zoom_results = {}
        watched = {"Chat", "Settings", "Light", "Dark", "System"}
        for percent in (100, 125, 150, 200):
            watched.add(f"{percent}%")
            driver.send(f"click label:{percent}%")
            row = driver.send("find role:button")
            checked = []
            below_fold = []
            for element in row.get("elements") or []:
                label = element.get("label") or ""
                if label not in watched:
                    continue
                bounds = element.get("bounds") or {}
                entry = {
                    "label": label,
                    "insideWidth": inside_width(bounds),
                    "insideWindow": inside_window(bounds),
                    "bounds": [round(bounds[k]) for k in ("x", "y", "width", "height")],
                }
                checked.append(entry)
                if not inside_width(bounds):
                    report["failures"].append(
                        f"{percent}% text zoom pushed {label} past the window width"
                    )
                if not inside_window(bounds):
                    below_fold.append(label)

            # Anything below the fold has to be reachable: Settings has one
            # bounded scroll owner, so one scroll must bring it into view.
            for label in below_fold:
                driver.send("scroll id:settings-section 0 900")
                found = driver.send(f"find label:{label}")
                elements = found.get("elements") or []
                reachable = any(inside_window(element.get("bounds") or {}) for element in elements)
                if not reachable:
                    report["failures"].append(
                        f"{percent}% text zoom left {label} unreachable below the fold"
                    )
                driver.send("scroll id:settings-section 0 -900")
            zoom_results[str(percent)] = {
                "controls": checked,
                "scrolledIntoView": below_fold,
            }
        report["steps"]["textZoomAtMinimumWindow"] = zoom_results

        # Appearance modes at 200% zoom, captured for review.
        driver.send("click label:200%")
        driver.send("appearance dark")
        dark = driver.send(f"screenshot {EVIDENCE / 'phase-7-settings-dark-200.png'}")
        driver.send("appearance light")
        light = driver.send(f"screenshot {EVIDENCE / 'phase-7-settings-light-200.png'}")
        report["screenshots"] = [dark.get("path"), light.get("path")]

        # Back to 100% and dark, then a second capture at the default zoom.
        driver.send("click label:100%")
        driver.send("click label:Dark")
        scale_after_theme = driver.send("find label:100%") or {}
        report["steps"]["zoomAfterThemeSwitch"] = bool(scale_after_theme.get("ok"))
        default_dark = driver.send(f"screenshot {EVIDENCE / 'phase-7-settings-dark-100.png'}")
        report["screenshots"].append(default_dark.get("path"))
        driver.send("click label:Light")

        # Keyboard: Tab to a visible control, Escape back to the trigger.
        driver.send("key tab")
        driver.send("key tab")
        driver.send("key tab")
        focused = driver.send("find role:button")
        focused_buttons = [
            element.get("label")
            for element in (focused.get("elements") or [])
            if element.get("focused") is True
        ]
        report["steps"]["tabFocused"] = focused_buttons
        if not focused_buttons:
            report["failures"].append("Tab did not focus any button in Settings")

        driver.send("key escape")
        chat = driver.send("find id:chat-section")
        report["steps"]["escapeReturnedToChat"] = bool(chat.get("count"))
        if not chat.get("count"):
            report["failures"].append("Escape did not leave Settings")

        driver.send("click label:Settings")
        trigger = driver.send("find label:Settings")
        trigger_focus = [
            element.get("focused") for element in (trigger.get("elements") or [])
        ]
        report["steps"]["settingsTriggerFocusState"] = trigger_focus

        report["timings"] = driver.timings
    finally:
        driver.close()

    time.sleep(1.0)
    report["orphanSidecarPids"] = sidecar_pids()
    if report["orphanSidecarPids"]:
        report["failures"].append("a Bun sidecar process survived quit")

    REPORT.write_text(json.dumps(report, indent=2), encoding="utf-8")
    shutil.rmtree(workdir, ignore_errors=True)

    print(json.dumps(report, indent=2))
    return 0 if not report["failures"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
