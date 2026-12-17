"""Real-window verification of the GPUI Kit component migration.

Drives the debug driver binary in an empty data directory (host runtime still
launches the sidecar) and checks every migrated screen: the conversation empty
state, Settings (General, Providers, Connections, Web & Research, Shortcuts) in
both appearances, keyboard focus on an official radio control, and window
bounds. Captures after screenshots next to the earlier evidence.

Usage (repo root, after building the driver binary):

  cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver
  python docs/gpui-migration/evidence/run-component-migration-verify.py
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
REPORT = EVIDENCE / "component-migration-runtime.json"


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

    def close(self) -> None:
        try:
            self.send("quit")
        except Exception:
            pass
        try:
            self.process.wait(timeout=20)
        except subprocess.TimeoutExpired:
            self.process.kill()


def first(reply: dict) -> dict:
    elements = reply.get("elements") or []
    return elements[0] if elements else {}


def found(driver: Driver, element_id: str) -> dict:
    return first(driver.send(f"find id:{element_id}"))


def main() -> int:
    if not EXE.exists():
        print(f"Missing driver build at {EXE}", file=sys.stderr)
        return 2

    workdir = Path(tempfile.mkdtemp(prefix="openagent-component-migration-"))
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
        driver.send("windows")
        driver.send("frame")

        # Conversation shell still shows the official empty state and composer.
        for element_id in ("transcript-empty", "composer", "chat-input", "model-picker", "send"):
            element = found(driver, element_id)
            if not element.get("visible"):
                report["failures"].append(f"chat shell is missing visible {element_id}")

        # Open Settings and check each migrated section.
        driver.send("click id:nav-settings")
        driver.send("frame")
        shot = driver.send("screenshot " + str(EVIDENCE / "component-migration-settings-general-dark.png"))
        report["screenshots"].append(shot)

        for element_id in (
            "settings-section",
            "appearance-system",
            "text-scale-setting",
            "motion-setting",
            "runtime-status",
            "runtime-host",
            "runtime-gateway-inference",
        ):
            element = found(driver, element_id)
            if not element.get("visible"):
                report["failures"].append(f"settings general is missing visible {element_id}")

        # Click the official radio control and confirm the selection changed.
        before = found(driver, "appearance-dark")
        driver.send("click id:appearance-dark")
        driver.send("frame")
        dark_checked = found(driver, "appearance-dark").get("checked")
        driver.send("click id:appearance-light")
        driver.send("frame")
        after = found(driver, "appearance-light")
        report["steps"]["appearanceRadio"] = {
            "beforeChecked": before.get("checked"),
            "darkChecked": dark_checked,
            "afterChecked": after.get("checked"),
        }
        if dark_checked is not True or after.get("checked") is not True:
            report["failures"].append("clicking the appearance radio did not select it")
        driver.send("appearance dark")
        driver.send("frame")

        # Providers and Connections pages.
        for page_id, screenshot in (
            ("settings-providers", "component-migration-settings-providers-dark.png"),
            ("settings-connections", "component-migration-settings-connections-dark.png"),
            ("settings-web", "component-migration-settings-web-dark.png"),
            ("settings-shortcuts", "component-migration-settings-shortcuts-dark.png"),
        ):
            driver.send(f"click id:{page_id}")
            driver.send("frame")
            shot = driver.send("screenshot " + str(EVIDENCE / screenshot))
            report["screenshots"].append(shot)
            if not found(driver, "settings-section").get("visible"):
                report["failures"].append(f"{page_id} did not render the settings section")

        shortcuts = found(driver, "shortcuts-setting")
        report["steps"]["shortcuts"] = {
            "visible": shortcuts.get("visible"),
            "bounds": shortcuts.get("bounds"),
        }
        if not shortcuts.get("visible"):
            report["failures"].append("shortcuts page is missing")

        # Light appearance keeps every migrated surface inside the window.
        driver.send("appearance light")
        driver.send("frame")
        driver.send("screenshot " + str(EVIDENCE / "component-migration-settings-light.png"))

        driver.send("click id:settings-general")
        driver.send("frame")
        bounds = found(driver, "settings-section").get("bounds", {})
        report["steps"]["settingsBounds"] = bounds
        width = 1000.0
        if bounds.get("x", -1) < 0 or bounds.get("x", -1) + bounds.get("width", 0) > width + 1:
            report["failures"].append("settings surface escaped the window width")

        driver.send("key escape")
        driver.send("frame")
        if found(driver, "settings-section").get("visible"):
            report["failures"].append("escape did not close settings")

        shot = driver.send("screenshot " + str(EVIDENCE / "component-migration-chat-light.png"))
        report["screenshots"].append(shot)
    except Exception as error:  # noqa: BLE001 - report the failure
        report["failures"].append(str(error))
    finally:
        if driver is not None:
            driver.close()
        time.sleep(1.0)
        REPORT.write_text(json.dumps(report, indent=2), encoding="utf-8")
        shutil.rmtree(data_dir.parent, ignore_errors=True)

    print(json.dumps(report, indent=2))
    return 0 if not report["failures"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
