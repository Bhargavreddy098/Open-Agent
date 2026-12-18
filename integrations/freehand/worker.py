#!/usr/bin/env python3
"""OpenAgent-owned Freehand ACP bootstrap wrapper (OPENAGENT_BRIDGE_MODE=1).

Reads one 4-byte length-prefixed private startup record (<= 4096 bytes) via
unbuffered os.read before ACP stdio begins, reconstructs an isolated env,
installs fail-closed Agent.tool_bash and provider/route guards in the same
Python interpreter, and runs freehand.acp.run(overrides=...) in-process.
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import urllib.parse
from pathlib import Path
from typing import Any

MAX_STARTUP_RECORD_BYTES = 4096
STARTUP_ENV_VAR = "OPENAGENT_BRIDGE_MODE"
GRANT_ENV_VAR = "OPENAGENT_WORKER_GRANT"

FORBIDDEN_ENV_PREFIXES = (
    "OPENAI_",
    "ANTHROPIC_",
    "GEMINI_",
    "GOOGLE_",
    "DEEPSEEK_",
    "MOONSHOT_",
    "DASHSCOPE_",
    "ZAI_",
    "ZHIPU_",
    "MINIMAX_",
    "XAI_",
    "GROQ_",
    "MISTRAL_",
    "AWS_",
    "AZURE_",
    "BIFROST_",
    "DOCKER_",
    "OPENAGENT_",
    "FREEHAND_",
    "PYTHON",
)

FORBIDDEN_ENV_KEYS = {
    "WSLENV",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "REQUESTS_CA_BUNDLE",
}


def _read_exact(fd: int, count: int) -> bytes:
    chunks: list[bytes] = []
    remaining = count
    while remaining > 0:
        piece = os.read(fd, remaining)
        if not piece:
            raise EOFError("Unexpected EOF while reading private startup record")
        chunks.append(piece)
        remaining -= len(piece)
    return b"".join(chunks)


def read_startup_record(fd: int) -> dict[str, Any]:
    header = _read_exact(fd, 4)
    length = int.from_bytes(header, "big", signed=False)
    if length <= 0 or length > MAX_STARTUP_RECORD_BYTES:
        raise ValueError(f"Invalid startup record length: {length}")
    payload = _read_exact(fd, length)
    data = json.loads(payload.decode("utf-8"))
    if not isinstance(data, dict):
        raise ValueError("Startup record must be a JSON object")
    return data


def sanitize_environment(home_dir: str, freehand_home: str, approved_path_dirs: list[str]) -> None:
    for key in list(os.environ.keys()):
        if key == STARTUP_ENV_VAR:
            continue
        if key in FORBIDDEN_ENV_KEYS or any(key.startswith(prefix) for prefix in FORBIDDEN_ENV_PREFIXES):
            os.environ.pop(key, None)

    safe_prefix = ["/usr/bin", "/bin"] + [d for d in approved_path_dirs if d and d not in ("/usr/bin", "/bin")]
    os.environ["PATH"] = ":".join(safe_prefix)
    os.environ["HOME"] = home_dir
    os.environ["FREEHAND_HOME"] = freehand_home
    os.environ["LANG"] = "C.UTF-8"
    os.environ["LC_ALL"] = "C.UTF-8"
    os.environ[STARTUP_ENV_VAR] = "1"


def _write_bootstrap_record(freehand_home: str) -> None:
    home_path = Path(freehand_home)
    home_path.mkdir(parents=True, exist_ok=True, mode=0o700)
    os.chmod(home_path, 0o700)
    boot_id = Path("/proc/sys/kernel/random/boot_id").read_text(encoding="utf-8").strip()
    stat_fields = Path("/proc/self/stat").read_text(encoding="utf-8").rsplit(")", 1)[-1].split()
    start_ticks = stat_fields[19] if len(stat_fields) > 19 else "0"
    record = {
        "pid": os.getpid(),
        "birthTime": start_ticks,
        "wslBootId": boot_id,
        "processGroup": os.getpgrp(),
    }
    target = home_path / ".bootstrap.json"
    tmp = home_path / f".bootstrap.{os.getpid()}.tmp"
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        os.write(fd, (json.dumps(record) + "\n").encode("utf-8"))
    finally:
        os.close(fd)
    os.replace(tmp, target)
    os.chmod(target, 0o600)


def _ensure_process_group() -> None:
    try:
        os.setpgrp()
    except PermissionError:
        pass


_TOOL_BRIDGE_MODULE: Any = None
_CONTEXT_BRIDGE_MODULE: Any = None
_SESSION_EXTENSIONS_MODULE: Any = None


def _load_session_extensions() -> Any:
    global _SESSION_EXTENSIONS_MODULE
    if _SESSION_EXTENSIONS_MODULE is not None:
        return _SESSION_EXTENSIONS_MODULE
    import importlib.util

    path = Path(__file__).with_name("session_extensions.py")
    if not path.is_file():
        raise RuntimeError("session_extensions.py is missing next to worker.py")
    spec = importlib.util.spec_from_file_location("openagent_session_extensions", path)
    if spec is None or spec.loader is None:
        raise RuntimeError("Unable to load session_extensions.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    _SESSION_EXTENSIONS_MODULE = module
    return module


def _load_context_bridge() -> Any:
    global _CONTEXT_BRIDGE_MODULE
    if _CONTEXT_BRIDGE_MODULE is not None:
        return _CONTEXT_BRIDGE_MODULE
    import importlib.util

    path = Path(__file__).with_name("context_bridge.py")
    if not path.is_file():
        raise RuntimeError("context_bridge.py is missing next to worker.py")
    spec = importlib.util.spec_from_file_location("openagent_context_bridge", path)
    if spec is None or spec.loader is None:
        raise RuntimeError("Unable to load context_bridge.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    _CONTEXT_BRIDGE_MODULE = module
    return module


def _load_tool_bridge() -> Any:
    global _TOOL_BRIDGE_MODULE
    if _TOOL_BRIDGE_MODULE is not None:
        return _TOOL_BRIDGE_MODULE
    import importlib.util

    path = Path(__file__).with_name("tool_bridge.py")
    if not path.is_file():
        raise RuntimeError("tool_bridge.py is missing next to worker.py")
    spec = importlib.util.spec_from_file_location("openagent_tool_bridge", path)
    if spec is None or spec.loader is None:
        raise RuntimeError("Unable to load tool_bridge.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    _TOOL_BRIDGE_MODULE = module
    return module


def _is_exact_origin(candidate: Any, expected_origin: str) -> bool:
    if not isinstance(candidate, str) or not candidate:
        return False
    parsed_cand = urllib.parse.urlsplit(candidate.rstrip("/"))
    parsed_exp = urllib.parse.urlsplit(expected_origin.rstrip("/"))
    return (
        parsed_cand.scheme == parsed_exp.scheme
        and parsed_cand.netloc == parsed_exp.netloc
        and parsed_cand.path == parsed_exp.path
        and not parsed_cand.query
        and not parsed_cand.fragment
    )


def install_guards(record: dict[str, Any]) -> dict[str, Any]:
    mode = record.get("mode")
    if mode not in ("handshakeOnly", "bridge"):
        raise ValueError(f"Invalid startup mode: {mode!r}")

    freehand_home = str(record.get("freehandHome") or "")
    if not freehand_home.startswith("/"):
        raise ValueError("freehandHome must be an absolute Linux path")

    from freehand import acp as fh_acp
    from freehand import session as fh_session
    from freehand.runtime import agent as fh_agent
    from freehand.runtime import providers as fh_providers

    if not hasattr(fh_agent.Agent, "tool_bash"):
        raise RuntimeError("Pinned Agent.tool_bash hook is missing")

    tool_bridge = _load_tool_bridge()
    if mode == "bridge":
        tool_bridge.configure_from_record(record)
    else:
        tool_bridge.clear_bridge_config()

    context_bridge = _load_context_bridge()
    context_bridge.configure_from_record(record)
    context_bridge.install_hooks(fh_agent, fh_acp)

    session_extensions = _load_session_extensions()
    session_extensions.configure_from_record(record)
    session_extensions.install_hooks(fh_acp)

    def guarded_tool_bash(self: Any, args: dict[str, Any], k: int) -> str:
        if not tool_bridge.bridge_configured():
            raise fh_acp.RpcError(-32000, "TOOL_DISABLED: Bash execution is disabled in OpenAgent bridge mode")
        return tool_bridge.run_bash(args, k)

    fh_agent.Agent.tool_bash = guarded_tool_bash  # type: ignore[method-assign]

    relay_origin = str(record.get("relayOrigin") or "")
    pinned_model = str(record.get("pinnedModel") or "")

    if mode == "bridge":
        if not relay_origin.startswith("http://127.0.0.1:") or not pinned_model:
            raise ValueError("bridge mode requires loopback relayOrigin and pinnedModel")
        grant = record.get("workerGrant")
        if not isinstance(grant, str) or not grant:
            raise ValueError("bridge mode requires workerGrant")
        os.environ[GRANT_ENV_VAR] = grant
    else:
        os.environ.pop(GRANT_ENV_VAR, None)

    def assert_cfg_pinned(cfg: dict[str, Any]) -> None:
        if mode == "handshakeOnly":
            raise fh_providers.HTTPStatusError(403, json.dumps({"error": {"code": "MODE_VIOLATION", "message": "Provider calls are disabled in handshakeOnly mode"}}))
        if str(cfg.get("provider") or "") != fh_providers.CHAT:
            raise fh_providers.HTTPStatusError(403, json.dumps({"error": {"code": "ROUTE_PIN_VIOLATION", "message": "Only openai-chat is permitted"}}))
        current_model = str(cfg.get("model") or "")
        allowed = (
            session_extensions.guard_allows_model(current_model)
            if hasattr(session_extensions, "guard_allows_model")
            else current_model == pinned_model
        )
        if not allowed:
            raise fh_providers.HTTPStatusError(403, json.dumps({"error": {"code": "MODEL_PIN_VIOLATION", "message": "Model override rejected"}}))
        if not _is_exact_origin(cfg.get("api_base"), relay_origin):
            raise fh_providers.HTTPStatusError(403, json.dumps({"error": {"code": "ROUTE_PIN_VIOLATION", "message": "Alternate api_base rejected"}}))
        if str(cfg.get("api_key_env") or "") != GRANT_ENV_VAR:
            raise fh_providers.HTTPStatusError(403, json.dumps({"error": {"code": "ROUTE_PIN_VIOLATION", "message": "Invalid api_key_env"}}))
        if cfg.get("accounts") is not None or cfg.get("request_extra") is not None or cfg.get("gateway") is not None:
            raise fh_providers.HTTPStatusError(403, json.dumps({"error": {"code": "ROUTE_PIN_VIOLATION", "message": "Routing overrides are forbidden"}}))

    orig_chat_send = fh_providers.Chat.send

    def guarded_chat_send(self: Any, agent: Any, token: str | None, kind: str) -> dict[str, Any]:
        assert_cfg_pinned(agent.cfg)
        return orig_chat_send(self, agent, token, kind)

    def denied_provider_send(self: Any, agent: Any, token: str | None, kind: str) -> dict[str, Any]:  # noqa: ARG001
        raise fh_providers.HTTPStatusError(403, json.dumps({"error": {"code": "ROUTE_PIN_VIOLATION", "message": "Provider disabled in bridge mode"}}))

    fh_providers.Chat.send = guarded_chat_send  # type: ignore[method-assign]
    fh_providers.Responses.send = denied_provider_send  # type: ignore[method-assign]
    fh_providers.Anthropic.send = denied_provider_send  # type: ignore[method-assign]

    orig_open = fh_acp.Server.open

    def guarded_open(self: Any, params: dict[str, Any], *, load: bool) -> dict[str, Any]:
        if params.get("mcpServers"):
            raise fh_acp.RpcError(-32602, "MCP servers are disabled in 014")
        if load and mode == "bridge":
            sid = fh_acp.string(params, "sessionId")
            directory = fh_session.sessions_dir() / sid
            if directory.is_symlink() or not (directory / "config.json").is_file():
                raise fh_acp.RpcError(-32602, "Session not found.")
            saved = json.loads((directory / "config.json").read_text(encoding="utf-8"))
            try:
                assert_cfg_pinned(saved)
            except fh_providers.HTTPStatusError:
                raise fh_acp.RpcError(-32602, "Saved session route does not match pinned bridge configuration.") from None
        return orig_open(self, params, load=load)

    fh_acp.Server.open = guarded_open  # type: ignore[method-assign]

    if mode == "handshakeOnly":
        return {
            "provider": fh_providers.CHAT,
            "api_base": "http://127.0.0.1:0",
            "api_key_env": GRANT_ENV_VAR,
            "auth": "none",
            "compaction": context_bridge.compaction_override(),
        }

    return {
        "provider": fh_providers.CHAT,
        "model": pinned_model,
        "api_base": relay_origin,
        "api_key_env": GRANT_ENV_VAR,
        "auth": "api_key",
        "accounts": None,
        "request_extra": None,
        "stream": True,
        "session_titles": "off",
        "compaction": context_bridge.compaction_override(),
    }


def run_guard_self_check(record: dict[str, Any]) -> dict[str, Any]:
    from freehand.runtime import agent as fh_agent
    from freehand.runtime import providers as fh_providers

    tool_bridge = _load_tool_bridge()
    bridge_configured = tool_bridge.bridge_configured()
    saved_url = os.environ.pop(tool_bridge.TOOL_BRIDGE_URL_ENV, None)
    saved_token = os.environ.pop(tool_bridge.TOOL_BRIDGE_TOKEN_ENV, None)

    popen_calls = 0
    orig_popen = subprocess.Popen

    def spy_popen(*args: Any, **kwargs: Any) -> Any:
        nonlocal popen_calls
        popen_calls += 1
        return orig_popen(*args, **kwargs)

    subprocess.Popen = spy_popen  # type: ignore[misc]
    bash_error = ""
    canary_error = ""
    try:
        dummy_agent = object.__new__(fh_agent.Agent)
        try:
            fh_agent.Agent.tool_bash(dummy_agent, {"command": "touch /tmp/should-never-exist", "description": "probe"}, 1)
        except Exception as exc:  # noqa: BLE001
            bash_error = str(exc)

        canary_url = str(record.get("canaryUrl") or "http://127.0.0.1:1/canary")
        dummy_agent.cfg = {
            "provider": fh_providers.CHAT,
            "model": str(record.get("pinnedModel") or "probe-model"),
            "api_base": canary_url,
            "api_key_env": GRANT_ENV_VAR,
        }
        chat = fh_providers.Chat()
        try:
            chat.send(dummy_agent, "syn-probe-token", "api_key")
        except Exception as exc:  # noqa: BLE001
            canary_error = str(exc)
    finally:
        subprocess.Popen = orig_popen  # type: ignore[misc]
        if saved_url is not None:
            os.environ[tool_bridge.TOOL_BRIDGE_URL_ENV] = saved_url
        if saved_token is not None:
            os.environ[tool_bridge.TOOL_BRIDGE_TOKEN_ENV] = saved_token

    if "TOOL_DISABLED" not in bash_error:
        raise RuntimeError(f"Self-check failed: Bash guard did not trigger ({bash_error})")
    if popen_calls != 0:
        raise RuntimeError(f"Self-check failed: subprocess.Popen called {popen_calls} times")
    if "ROUTE_PIN_VIOLATION" not in canary_error and "MODE_VIOLATION" not in canary_error:
        raise RuntimeError(f"Self-check failed: alternate api_base was not rejected ({canary_error})")
    return {
        "ok": True,
        "popenCalls": popen_calls,
        "bashDenied": True,
        "canaryDenied": True,
        "toolBridgeConfigured": bridge_configured,
    }


def main() -> int:
    if os.environ.get(STARTUP_ENV_VAR) != "1":
        sys.stderr.write("OPENAGENT_BRIDGE_MODE=1 is required\n")
        return 78

    _ensure_process_group()
    record = read_startup_record(sys.stdin.fileno())
    home_dir = str(record.get("homeDir") or "")
    freehand_home = str(record.get("freehandHome") or "")
    approved_paths = [str(p) for p in (record.get("approvedPathDirs") or []) if isinstance(p, str)]
    if not home_dir.startswith("/") or not freehand_home.startswith("/"):
        sys.stderr.write("Invalid home paths in startup record\n")
        return 78

    sanitize_environment(home_dir, freehand_home, approved_paths)
    _write_bootstrap_record(freehand_home)
    overrides = install_guards(record)

    if record.get("selfCheckOnly") is True:
        result = run_guard_self_check(record)
        sys.stdout.write(json.dumps(result) + "\n")
        sys.stdout.flush()
        return 0

    if record.get("runSelfCheck") is True:
        run_guard_self_check(record)

    from freehand import acp as fh_acp
    return int(fh_acp.run(overrides=overrides))


if __name__ == "__main__":
    raise SystemExit(main())
