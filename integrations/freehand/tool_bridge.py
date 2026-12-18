#!/usr/bin/env python3
"""OpenAgent fail-closed host tool bridge client for the Freehand worker.

Reads the private tool-bridge endpoint and per-run bearer token installed by
worker.py from the trusted startup record, forwards bash and web tool requests
over loopback HTTP, and formats bounded results for the Freehand agent. This
module never spawns processes and never falls back to a local shell.
"""
from __future__ import annotations

import json
import os
import urllib.error
import urllib.parse
import urllib.request
from typing import Any

TOOL_BRIDGE_URL_ENV = "OPENAGENT_TOOL_BRIDGE_URL"
TOOL_BRIDGE_TOKEN_ENV = "OPENAGENT_TOOL_BRIDGE_TOKEN"
TOOL_BRIDGE_ROUTE_PREFIX = "/openagent/tool"
TOOL_BRIDGE_BASH_PATH = "/bash"
TOOL_BRIDGE_WEB_PATH = "/web"
TOOL_BRIDGE_MCP_PATH = "/mcp"

MAX_URL_LENGTH = 2048
MAX_TOKEN_LENGTH = 256
MAX_REQUEST_BYTES = 64 * 1024
MAX_RESPONSE_BYTES = 4 * 1024 * 1024
MAX_ERROR_BYTES = 64 * 1024
MAX_COMMAND_CHARS = 32000
MAX_DESCRIPTION_CHARS = 2000
MIN_TIMEOUT_S = 1
MAX_TIMEOUT_S = 86400
DEFAULT_TIMEOUT_S = 30
HTTP_MARGIN_S = 15.0

_WEB_TOOL_NAMES = ("web_search", "web_fetch", "web_crawl")
_MCP_TOOL_NAMES = ("mcp_list_tools", "mcp_call_tool")


class ToolBridgeConfigError(ValueError):
    """Raised when the trusted tool bridge configuration is missing or malformed."""


def validate_bridge_url(value: Any) -> str:
    if not isinstance(value, str) or not value or len(value) > MAX_URL_LENGTH:
        raise ToolBridgeConfigError("toolBridgeUrl must be a bounded non-empty string")
    parsed = urllib.parse.urlsplit(value)
    if parsed.scheme != "http":
        raise ToolBridgeConfigError("toolBridgeUrl must use http on loopback")
    if parsed.hostname != "127.0.0.1":
        raise ToolBridgeConfigError("toolBridgeUrl must target 127.0.0.1")
    if parsed.port is None or not (1 <= parsed.port <= 65535):
        raise ToolBridgeConfigError("toolBridgeUrl must include an explicit loopback port")
    if parsed.username or parsed.password or parsed.query or parsed.fragment:
        raise ToolBridgeConfigError("toolBridgeUrl must not include credentials, query or fragment")
    if not parsed.path.startswith(TOOL_BRIDGE_ROUTE_PREFIX):
        raise ToolBridgeConfigError("toolBridgeUrl must use the tool bridge route prefix")
    return value.rstrip("/")


def validate_token(value: Any) -> str:
    if not isinstance(value, str) or not (16 <= len(value) <= MAX_TOKEN_LENGTH):
        raise ToolBridgeConfigError("toolBridgeToken must be a bounded non-empty string")
    if any(ch.isspace() or ord(ch) < 33 for ch in value):
        raise ToolBridgeConfigError("toolBridgeToken contains invalid characters")
    return value


def clear_bridge_config() -> None:
    os.environ.pop(TOOL_BRIDGE_URL_ENV, None)
    os.environ.pop(TOOL_BRIDGE_TOKEN_ENV, None)


def configure_from_record(record: dict[str, Any]) -> bool:
    """Install or clear the bridge env from the trusted startup record.

    Raises ToolBridgeConfigError when the record supplies a malformed endpoint
    or token so startup fails closed instead of silently enabling a local shell.
    """
    raw_url = record.get("toolBridgeUrl")
    raw_token = record.get("toolBridgeToken")
    if raw_url is None and raw_token is None:
        clear_bridge_config()
        return False
    url = validate_bridge_url(raw_url)
    token = validate_token(raw_token)
    os.environ[TOOL_BRIDGE_URL_ENV] = url
    os.environ[TOOL_BRIDGE_TOKEN_ENV] = token
    return True


def configured_endpoint() -> tuple[str, str]:
    url = os.environ.get(TOOL_BRIDGE_URL_ENV)
    token = os.environ.get(TOOL_BRIDGE_TOKEN_ENV)
    if url is None or token is None:
        raise ToolBridgeConfigError("Tool bridge is not configured")
    return validate_bridge_url(url), validate_token(token)


def bridge_configured() -> bool:
    try:
        configured_endpoint()
        return True
    except ToolBridgeConfigError:
        return False


def validate_bash_args(args: Any) -> dict[str, Any]:
    if not isinstance(args, dict):
        raise ToolBridgeConfigError("bash arguments must be a JSON object")
    command = args.get("command")
    description = args.get("description")
    if not isinstance(description, str) or not description.strip():
        raise ToolBridgeConfigError('"description" must be a non-empty string')
    if len(description) > MAX_DESCRIPTION_CHARS:
        raise ToolBridgeConfigError('"description" is too long')
    if not isinstance(command, str) or not command.strip():
        raise ToolBridgeConfigError('"command" must be a non-empty string')
    if len(command) > MAX_COMMAND_CHARS:
        raise ToolBridgeConfigError('"command" is too long')
    payload: dict[str, Any] = {"command": command, "description": description}
    raw_timeout = args.get("timeout_s")
    if raw_timeout is not None:
        if isinstance(raw_timeout, bool) or not isinstance(raw_timeout, (int, float)):
            raise ToolBridgeConfigError('"timeout_s" must be a number of seconds')
        value = float(raw_timeout)
        if value != value or value < MIN_TIMEOUT_S or value > MAX_TIMEOUT_S:
            raise ToolBridgeConfigError('"timeout_s" must be between 1 and 86400 seconds')
        payload["timeout_s"] = value
    return payload


def _parse_error_body(raw: bytes) -> tuple[str, str]:
    try:
        parsed = json.loads(raw.decode("utf-8", errors="replace"))
    except (json.JSONDecodeError, ValueError):
        return "TOOL_BRIDGE_ERROR", "The host tool bridge rejected the request."
    if isinstance(parsed, dict):
        error = parsed.get("error")
        if isinstance(error, dict):
            code = error.get("code")
            message = error.get("message")
            if isinstance(code, str) and isinstance(message, str):
                return code, message
    return "TOOL_BRIDGE_ERROR", "The host tool bridge rejected the request."


def _post_json(path: str, payload: dict[str, Any], timeout_s: float) -> dict[str, Any]:
    url, token = configured_endpoint()
    body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    if len(body) > MAX_REQUEST_BYTES:
        return {"error": {"code": "INVALID_REQUEST", "message": "Tool request is too large"}}
    request = urllib.request.Request(
        url + path,
        data=body,
        method="POST",
        headers={
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(request, timeout=timeout_s) as response:
            raw = response.read(MAX_RESPONSE_BYTES + 1)
    except urllib.error.HTTPError as exc:
        try:
            raw_error = exc.read(MAX_ERROR_BYTES)
        except OSError:
            raw_error = b""
        code, message = _parse_error_body(raw_error)
        return {"error": {"code": code, "message": message}}
    except (urllib.error.URLError, OSError, TimeoutError, ValueError):
        return {
            "error": {
                "code": "TOOL_BRIDGE_UNAVAILABLE",
                "message": "The host tool bridge is unavailable.",
            }
        }
    if len(raw) > MAX_RESPONSE_BYTES:
        return {"error": {"code": "INVALID_RESPONSE", "message": "Tool bridge response is too large"}}
    try:
        parsed = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError, ValueError):
        return {"error": {"code": "INVALID_RESPONSE", "message": "Tool bridge returned invalid JSON"}}
    if not isinstance(parsed, dict):
        return {"error": {"code": "INVALID_RESPONSE", "message": "Tool bridge returned an invalid object"}}
    return parsed


def format_bash_result(response: dict[str, Any]) -> str:
    error = response.get("error")
    if isinstance(error, dict):
        code = str(error.get("code") or "TOOL_BRIDGE_ERROR")
        message = str(error.get("message") or "The host tool bridge rejected the request.")
        return f"bash: {code}: {message}"
    output = response.get("output")
    if not isinstance(output, str):
        return "bash: INVALID_RESPONSE: Tool bridge response is missing output"
    exit_code = response.get("exitCode")
    timed_out = response.get("timedOut") is True
    duration_ms = response.get("durationMs")
    timeout_ms = response.get("timeoutMs")
    if not isinstance(exit_code, int) or isinstance(exit_code, bool):
        return "bash: INVALID_RESPONSE: Tool bridge response is missing exitCode"
    if not isinstance(duration_ms, (int, float)) or isinstance(duration_ms, bool):
        duration_ms = 0.0
    seconds = float(duration_ms) / 1000.0
    if timed_out:
        timeout_seconds = int(round(float(timeout_ms) / 1000.0)) if isinstance(timeout_ms, (int, float)) else 0
        tail = f"[killed after {timeout_seconds}s timeout]"
    else:
        tail = f"[exit {exit_code}, {seconds:.1f}s]"
    shown = output.rstrip("\n")
    return (shown + "\n" if shown.strip() else "") + tail


def run_bash(args: Any, call_id: str | None = None) -> str:
    """Run one bash request through the host tool bridge. Never executes locally."""
    if not bridge_configured():
        raise ToolBridgeConfigError("Tool bridge is not configured")
    del call_id
    try:
        payload = validate_bash_args(args)
    except ToolBridgeConfigError as exc:
        return f"bash: {exc}; the command was not run"
    requested_timeout = float(payload.get("timeout_s", DEFAULT_TIMEOUT_S))
    response = _post_json(TOOL_BRIDGE_BASH_PATH, payload, requested_timeout + HTTP_MARGIN_S)
    return format_bash_result(response)


def call_web_tool(name: str, arguments: Any, call_id: str | None = None) -> dict[str, Any]:
    """Route one existing Hound web tool call through the host tool boundary."""
    if not bridge_configured():
        raise ToolBridgeConfigError("Tool bridge is not configured")
    if name not in _WEB_TOOL_NAMES:
        return {"error": {"code": "TOOL_UNAVAILABLE", "message": "Unknown web tool"}}
    payload: dict[str, Any] = {"name": name, "input": arguments}
    if call_id is not None:
        payload["callId"] = str(call_id)
    return _post_json(TOOL_BRIDGE_WEB_PATH, payload, DEFAULT_TIMEOUT_S + HTTP_MARGIN_S)


def call_mcp_tool(name: str, arguments: Any, call_id: str | None = None) -> dict[str, Any]:
    """Route one host MCP host-tool call through the host tool boundary."""
    if not bridge_configured():
        raise ToolBridgeConfigError("Tool bridge is not configured")
    if name not in _MCP_TOOL_NAMES:
        return {"error": {"code": "TOOL_UNAVAILABLE", "message": "Unknown MCP tool"}}
    payload: dict[str, Any] = {"name": name, "input": arguments}
    if call_id is not None:
        payload["callId"] = str(call_id)
    return _post_json(TOOL_BRIDGE_MCP_PATH, payload, DEFAULT_TIMEOUT_S + HTTP_MARGIN_S)
