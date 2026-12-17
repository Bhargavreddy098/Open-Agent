"""Geometry and screenshot audit of the migrated GPUI Kit surfaces.

Drives the debug driver binary in an empty data directory and audits every
visible interactive element on each screen through the real Windows window:
bounds inside the window, non-zero size, no overlapping interactive controls,
and no visible control with an empty accessible label. Also audits the
captured PNGs with Pillow for blank frames and appearance (light vs dark).

Usage (repo root, after building the driver binary):

  cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver
  python docs/gpui-migration/evidence/audit-layout.py
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

from PIL import Image

REPO_ROOT = Path(__file__).resolve().parents[3]
EXE = REPO_ROOT / "apps/desktop/native/target/debug/openagent-native.exe"
EVIDENCE = REPO_ROOT / "docs/gpui-migration/evidence"
REPORT = EVIDENCE / "component-migration-layout-audit.json"
WIDTH, HEIGHT = 1000.0, 720.0
ROLES = (
    "button",
    "radiobutton",
    "combobox",
    "textinput",
    "multilinetextinput",
    "checkbox",
    "switch",
    "slider",
    "link",
)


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
            stderr=subprocess.DEVNULL,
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


def overlaps(a: dict, b: dict) -> bool:
    ax, ay, aw, ah = a["x"], a["y"], a["width"], a["height"]
    bx, by, bw, bh = b["x"], b["y"], b["width"], b["height"]
    return (
        ax < bx + bw - 0.5
        and bx < ax + aw - 0.5
        and ay < by + bh - 0.5
        and by < ay + ah - 0.5
    )


SURFACES = {
    "chat-section": lambda path: "chat-section" in path,
    "workspace-sidebar": lambda path: "workspace-sidebar" in path,
    "dialog": lambda path: any(part.startswith("dialog-instance-") for part in path),
}


def audit_screen(
    driver: Driver, name: str, width: float, height: float, surface: str
) -> dict:
    issues: list[str] = []
    interactive: list[dict] = []
    matches = SURFACES[surface]
    for role in ROLES:
        reply = driver.send(f"find role:{role}")
        for element in reply.get("elements") or []:
            path = element.get("path") or []
            if not element.get("visible") or not matches(path):
                continue
            entry = {
                "role": role,
                "label": element.get("label") or "",
                "value": element.get("value"),
                "bounds": element.get("bounds") or {},
                "disabled": element.get("disabled"),
            }
            interactive.append(entry)
            bounds = entry["bounds"]
            x, y, w, h = (
                bounds.get("x", -1),
                bounds.get("y", -1),
                bounds.get("width", 0),
                bounds.get("height", 0),
            )
            if w <= 0 or h <= 0:
                issues.append(f"{role} '{entry['label']}' has empty bounds")
            if x < -0.5 or y < -0.5 or x + w > width + 0.5 or y + h > height + 0.5:
                issues.append(
                    f"{role} '{entry['label']}' escapes the {width:.0f}x{height:.0f} window: {bounds}"
                )
            if role != "multilinetextinput" and not entry["label"].strip():
                issues.append(f"{role} without an accessible label at {bounds}")
    for index, first in enumerate(interactive):
        for second in interactive[index + 1 :]:
            if first["role"] == second["role"] == "radio":
                continue
            if overlaps(first["bounds"], second["bounds"]):
                issues.append(
                    "overlap: "
                    f"{first['role']} '{first['label']}' and {second['role']} '{second['label']}'"
                )
    return {
        "screen": name,
        "interactiveCount": len(interactive),
        "labels": sorted({f"{item['role']}:{item['label']}" for item in interactive}),
        "issues": issues,
    }


def audit_png(path: Path) -> dict:
    if not path.exists():
        return {"path": str(path), "ok": False, "issues": ["missing screenshot"]}
    with Image.open(path) as raw:
        image = raw.convert("RGB")
        width, height = image.size
        small = image.resize((max(1, width // 4), max(1, height // 4)))
        colors = small.getcolors(maxcolors=1_000_000) or []
    issues: list[str] = []
    distinct = len(colors)
    total = sum(count for count, _ in colors) or 1
    mean = tuple(
        round(sum(count * color[channel] for count, color in colors) / total, 1)
        for channel in range(3)
    )
    if distinct < 24:
        issues.append(f"suspiciously flat image: only {distinct} distinct colors")
    appearance = "dark" if sum(mean) / 3 < 128 else "light"
    if appearance == "dark" and sum(mean) / 3 > 90:
        issues.append(f"dark screenshot is too bright (mean {mean})")
    if appearance == "light" and sum(mean) / 3 < 180:
        issues.append(f"light screenshot is too dark (mean {mean})")
    stem = path.stem
    if stem.endswith("-dark") and appearance != "dark":
        issues.append(f"file name says dark but mean {mean} reads as {appearance}")
    if stem.endswith("-light") and appearance != "light":
        issues.append(f"file name says light but mean {mean} reads as {appearance}")
    return {
        "path": path.name,
        "ok": not issues,
        "pixels": [width, height],
        "distinctColors": distinct,
        "meanRgb": list(mean),
        "appearance": appearance,
        "issues": issues,
    }


def main() -> int:
    workdir = Path(tempfile.mkdtemp(prefix="openagent-layout-audit-"))
    data_dir = workdir / "data"
    data_dir.mkdir(parents=True, exist_ok=True)
    report: dict = {
        "capturedAtUtc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "window": {"width": WIDTH, "height": HEIGHT},
        "screens": [],
        "screenshots": [],
        "failures": [],
    }
    driver = None
    try:
        driver = Driver(EXE, {"OPENAGENT_DATA_DIR": str(data_dir)})
        driver.send("windows")
        driver.send("frame")
        report["screens"].append(
            audit_screen(driver, "chat-empty-dark", WIDTH, HEIGHT, "chat-section")
        )
        report["screens"].append(
            audit_screen(driver, "sidebar-dark", WIDTH, HEIGHT, "workspace-sidebar")
        )

        driver.send("click id:nav-settings")
        driver.send("frame")
        report["screens"].append(
            audit_screen(driver, "settings-general-dark", WIDTH, HEIGHT, "dialog")
        )
        for page in ("providers", "connections", "web", "shortcuts"):
            driver.send(f"click id:settings-{page}")
            driver.send("frame")
            report["screens"].append(
                audit_screen(driver, f"settings-{page}-dark", WIDTH, HEIGHT, "dialog")
            )

        driver.send("click id:settings-general")
        driver.send("frame")
        driver.send("appearance light")
        driver.send("frame")
        report["screens"].append(
            audit_screen(driver, "settings-general-light", WIDTH, HEIGHT, "dialog")
        )
        driver.send("key escape")
        driver.send("frame")
        report["screens"].append(
            audit_screen(driver, "chat-empty-light", WIDTH, HEIGHT, "chat-section")
        )

        driver.send("resize 760 560")
        driver.send("frame")
        report["screens"].append(
            audit_screen(driver, "chat-min-window", 760.0, 560.0, "chat-section")
        )
        driver.send("click id:nav-settings")
        driver.send("frame")
        report["screens"].append(
            audit_screen(driver, "settings-min-window", 760.0, 560.0, "dialog")
        )
    except Exception as error:  # noqa: BLE001 - the report records the failure
        report["failures"].append(str(error))
    finally:
        if driver is not None:
            driver.close()
        shutil.rmtree(data_dir.parent, ignore_errors=True)

    for screen in report["screens"]:
        for issue in screen["issues"]:
            report["failures"].append(f"{screen['screen']}: {issue}")

    screenshots = sorted(EVIDENCE.glob("component-migration-*.png")) + sorted(
        EVIDENCE.glob("chat-redesign-*.png")
    )
    report["screenshots"] = [audit_png(path) for path in screenshots]
    for shot in report["screenshots"]:
        for issue in shot["issues"]:
            report["failures"].append(f"{shot['path']}: {issue}")

    REPORT.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(
        json.dumps(
            {
                "screens": len(report["screens"]),
                "screenshots": len(report["screenshots"]),
                "failures": report["failures"],
            },
            indent=2,
        )
    )
    return 0 if not report["failures"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
