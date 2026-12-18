#!/usr/bin/env python3
"""OpenAgent-namespaced ACP session extensions for the Freehand worker.

Adds `openagent/session/configure`, `openagent/session/steer`,
`openagent/session/queue_edit` and `openagent/session/queue_withdraw` without
changing the upstream ACP method surface. Model and connection pins are owned
by the host startup record and are never relaxed by a client request.
"""
from __future__ import annotations

import json
import os
import re
from typing import Any

EXTENSION_METHODS = frozenset(
    {
        "openagent/session/configure",
        "openagent/session/steer",
        "openagent/session/queue_edit",
        "openagent/session/queue_withdraw",
    }
)
MAX_TEXT_CHARS = 64000
MAX_OUTPUT_TOKENS = 10**6
MAX_MODEL_OPTIONS_KEYS = 32
MAX_MODEL_OPTIONS_BYTES = 4096
MAX_SERVICE_TIER_CHARS = 64
MAX_ERROR_CHARS = 240
GRANT_ENV_VAR = "OPENAGENT_WORKER_GRANT"
_BRIDGE_GRANT = re.compile(r"^[A-Za-z0-9_-]{43}$")
_OPTION_KEY = re.compile(r"^[A-Za-z0-9_.-]{1,64}$")
_CONFIG_FIELDS = frozenset(
    {
        "sessionId",
        "reasoningEffort",
        "maxOutputTokens",
        "serviceTier",
        "modelOptions",
        "model",
        "connectionId",
        "bridgeGrant",
    }
)


class ExtensionConfigError(ValueError):
    pass


_pinned_model = ""
_allowed_models: set[str] = set()


def configure_from_record(record: dict[str, Any]) -> None:
    global _pinned_model, _allowed_models
    model = record.get("pinnedModel")
    if model is None:
        _pinned_model = ""
        _allowed_models = set()
        return
    if not isinstance(model, str) or not model.strip() or len(model) > 200:
        raise ExtensionConfigError("pinnedModel must be a nonempty bounded string")
    _pinned_model = model.strip()
    _allowed_models = {_pinned_model}


def pinned_model() -> str:
    return _pinned_model


def guard_allows_model(model: str) -> bool:
    """Allow the active turn's old model until the host-applied re-pin takes effect, then reject it."""
    global _allowed_models
    if model == _pinned_model:
        _allowed_models = {model}
        return True
    return model in _allowed_models


def _rpcerror(fh_acp: Any, code: int, message: str) -> Exception:
    return fh_acp.RpcError(code, message[:MAX_ERROR_CHARS])


def _require_text(value: Any, field: str) -> str:
    if not isinstance(value, str) or not value.strip() or len(value) > MAX_TEXT_CHARS:
        raise ExtensionConfigError(f"{field} must be a nonempty string of at most {MAX_TEXT_CHARS} characters")
    return value


def _validate_model_options(value: Any) -> dict[str, Any]:
    if not isinstance(value, dict) or len(value) > MAX_MODEL_OPTIONS_KEYS:
        raise ExtensionConfigError(f"modelOptions must be an object with at most {MAX_MODEL_OPTIONS_KEYS} keys")
    validated: dict[str, Any] = {}
    for key, entry in value.items():
        if not isinstance(key, str) or not _OPTION_KEY.match(key):
            raise ExtensionConfigError("modelOptions keys must be short ASCII identifiers")
        if not (entry is None or isinstance(entry, (str, int, float, bool))):
            raise ExtensionConfigError("modelOptions values must be JSON scalars")
        if isinstance(entry, float) and not (entry == entry and entry not in (float("inf"), float("-inf"))):
            raise ExtensionConfigError("modelOptions numbers must be finite")
        if isinstance(entry, str) and len(entry) > 512:
            raise ExtensionConfigError("modelOptions string values are too long")
        validated[key] = entry
    encoded = json.dumps(validated, ensure_ascii=True)
    if len(encoded.encode("utf-8")) > MAX_MODEL_OPTIONS_BYTES:
        raise ExtensionConfigError("modelOptions exceed the size limit")
    return validated


def _agent_cfg(ctl: Any, fh_acp: Any) -> dict[str, Any]:
    cfg = getattr(getattr(ctl, "agent", None), "cfg", None)
    if not isinstance(cfg, dict):
        raise _rpcerror(fh_acp, -32000, "Session configuration is unavailable")
    return cfg


def _configure_payload(ctl: Any, params: dict[str, Any], fh_acp: Any) -> dict[str, Any]:
    unknown = sorted(set(params) - _CONFIG_FIELDS)
    if unknown:
        raise _rpcerror(fh_acp, -32602, f"Unknown configure field: {unknown[0]}")
    if "connectionId" in params:
        connection = params["connectionId"]
        if not isinstance(connection, str) or not connection:
            raise _rpcerror(fh_acp, -32602, "connectionId must be a nonempty string")
        raise _rpcerror(fh_acp, -32000, "CONNECTION_PIN_VIOLATION: the connection is pinned for this run")
    applied: dict[str, Any] = {}
    if "bridgeGrant" in params and "model" not in params:
        raise _rpcerror(fh_acp, -32602, "bridgeGrant requires a model re-pin")
    if "model" in params:
        global _pinned_model
        model = params["model"]
        if not isinstance(model, str) or not model.strip() or len(model) > 200:
            raise _rpcerror(fh_acp, -32602, "model must be a nonempty bounded string")
        model = model.strip()
        if not _pinned_model:
            raise _rpcerror(fh_acp, -32000, "MODEL_PIN_VIOLATION: no pinned model is configured")
        bridge_grant = params.get("bridgeGrant")
        if bridge_grant is not None and (not isinstance(bridge_grant, str) or not _BRIDGE_GRANT.match(bridge_grant)):
            raise _rpcerror(fh_acp, -32602, "bridgeGrant must be a canonical host grant token")
        if model != _pinned_model:
            if bridge_grant is None:
                raise _rpcerror(
                    fh_acp,
                    -32000,
                    "MODEL_PIN_VIOLATION: model switching requires a host-authorized bridge grant",
                )
            try:
                ctl.configure("model", model)
            except Exception as exc:  # noqa: BLE001
                if type(exc).__name__ == "ControlError":
                    raise _rpcerror(fh_acp, -32000, str(exc) or "model cannot be switched") from None
                raise
            previous_model = _pinned_model
            _pinned_model = model
            _allowed_models.add(model)
            _allowed_models.add(previous_model)
            os.environ[GRANT_ENV_VAR] = bridge_grant
        elif bridge_grant is not None:
            os.environ[GRANT_ENV_VAR] = bridge_grant
        applied["model"] = model
    if "reasoningEffort" in params:
        effort = params["reasoningEffort"]
        if not isinstance(effort, str) or not effort or len(effort) > 32:
            raise _rpcerror(fh_acp, -32602, "reasoningEffort must be a short string")
        try:
            ctl.configure("reasoning_effort", effort)
        except Exception as exc:  # noqa: BLE001
            if type(exc).__name__ == "ControlError":
                raise _rpcerror(fh_acp, -32000, str(exc) or "reasoningEffort cannot be set") from None
            raise
        applied["reasoningEffort"] = effort
    if "maxOutputTokens" in params:
        value = params["maxOutputTokens"]
        if isinstance(value, bool) or not isinstance(value, int) or value < 1 or value > MAX_OUTPUT_TOKENS:
            raise _rpcerror(fh_acp, -32602, f"maxOutputTokens must be an integer 1..{MAX_OUTPUT_TOKENS}")
        _agent_cfg(ctl, fh_acp)["max_output_tokens"] = value
        applied["maxOutputTokens"] = value
    if "serviceTier" in params:
        value = params["serviceTier"]
        if value is not None and (
            not isinstance(value, str) or not value or len(value) > MAX_SERVICE_TIER_CHARS
            or not _OPTION_KEY.match(value)
        ):
            raise _rpcerror(fh_acp, -32602, "serviceTier must be null or a short identifier")
        _agent_cfg(ctl, fh_acp)["service_tier"] = value
        applied["serviceTier"] = value
    if "modelOptions" in params:
        try:
            options = _validate_model_options(params["modelOptions"])
        except ExtensionConfigError as exc:
            raise _rpcerror(fh_acp, -32602, str(exc)) from None
        _agent_cfg(ctl, fh_acp)["model_options"] = options
        applied["modelOptions"] = options
    return {"model": _pinned_model, "applied": applied}


def _waiting_for(ctl: Any, queue_id: str) -> dict[str, Any] | None:
    waiting = getattr(ctl, "waiting", None)
    if not isinstance(waiting, list):
        return None
    for entry in waiting:
        if isinstance(entry, dict) and entry.get("id") == queue_id:
            return entry
    return None


def _call_controller(action: Any, fh_acp: Any, fallback: str) -> Any:
    try:
        return action()
    except Exception as exc:  # noqa: BLE001
        if type(exc).__name__ == "ControlError":
            raise _rpcerror(fh_acp, -32000, str(exc) or fallback) from None
        raise


def handle_configure(ctl: Any, params: dict[str, Any], fh_acp: Any) -> dict[str, Any]:
    return _configure_payload(ctl, params, fh_acp)


def handle_steer(ctl: Any, params: dict[str, Any], fh_acp: Any) -> dict[str, Any]:
    unknown = sorted(set(params) - {"sessionId", "text", "mode"})
    if unknown:
        raise _rpcerror(fh_acp, -32602, f"Unknown steer field: {unknown[0]}")
    try:
        text = _require_text(params.get("text"), "text")
    except ExtensionConfigError as exc:
        raise _rpcerror(fh_acp, -32602, str(exc)) from None
    mode = params.get("mode", "steer")
    if mode not in ("steer", "queue"):
        raise _rpcerror(fh_acp, -32602, "mode must be steer or queue")
    status = _call_controller(lambda: ctl.send(text, [], mode=mode), fh_acp, "Message could not be queued")
    normalized = status if status in ("started", "queued") else "queued"
    queue_id: str | None = None
    if normalized == "queued":
        waiting = getattr(ctl, "waiting", None)
        if isinstance(waiting, list):
            for candidate in reversed(waiting):
                if isinstance(candidate, dict) and candidate.get("text") == text and candidate.get("mode") == mode:
                    cid = candidate.get("id")
                    if isinstance(cid, str) and cid:
                        queue_id = cid
                    break
    return {"status": normalized, "mode": mode, "queueId": queue_id}


def handle_queue_withdraw(ctl: Any, params: dict[str, Any], fh_acp: Any) -> dict[str, Any]:
    unknown = sorted(set(params) - {"sessionId", "queueId", "text"})
    if unknown:
        raise _rpcerror(fh_acp, -32602, f"Unknown queue_withdraw field: {unknown[0]}")
    queue_id = params.get("queueId")
    text = params.get("text")
    if queue_id is None and text is None:
        raise _rpcerror(fh_acp, -32602, "queue_withdraw requires queueId or text")
    if queue_id is not None and (not isinstance(queue_id, str) or not queue_id or len(queue_id) > 128):
        raise _rpcerror(fh_acp, -32602, "queueId must be a bounded nonempty string")
    if text is not None and (not isinstance(text, str) or not text.strip() or len(text) > MAX_TEXT_CHARS):
        raise _rpcerror(fh_acp, -32602, "text must be a bounded nonempty string")
    _call_controller(
        lambda: ctl.unqueue(text or "", queue_id or ""),
        fh_acp,
        "The queued message was already delivered or withdrawn.",
    )
    return {"withdrawn": True}


def handle_queue_edit(ctl: Any, params: dict[str, Any], fh_acp: Any) -> dict[str, Any]:
    unknown = sorted(set(params) - {"sessionId", "queueId", "text", "mode"})
    if unknown:
        raise _rpcerror(fh_acp, -32602, f"Unknown queue_edit field: {unknown[0]}")
    queue_id = params.get("queueId")
    if not isinstance(queue_id, str) or not queue_id or len(queue_id) > 128:
        raise _rpcerror(fh_acp, -32602, "queueId must be a bounded nonempty string")
    try:
        text = _require_text(params.get("text"), "text")
    except ExtensionConfigError as exc:
        raise _rpcerror(fh_acp, -32602, str(exc)) from None
    entry = _waiting_for(ctl, queue_id)
    if entry is None:
        raise _rpcerror(fh_acp, -32000, "The queued message was already delivered or withdrawn.")
    mode = entry.get("mode", "queue")
    if mode not in ("steer", "queue"):
        mode = "queue"
    if "mode" in params and params["mode"] != mode:
        raise _rpcerror(fh_acp, -32602, "mode cannot change while editing a queued message")
    original = entry.get("text")
    if not isinstance(original, str):
        raise _rpcerror(fh_acp, -32000, "The queued message is unavailable")
    status = _call_controller(
        lambda: (ctl.unqueue(original, queue_id), ctl.send(text, [], mode=mode))[1],
        fh_acp,
        "The queued message could not be edited",
    )
    if status != "queued":
        raise _rpcerror(fh_acp, -32000, "The turn ended before the edited message could be queued.")
    new_id: str | None = None
    waiting = getattr(ctl, "waiting", None)
    if isinstance(waiting, list):
        for candidate in reversed(waiting):
            if isinstance(candidate, dict) and candidate.get("text") == text and candidate.get("mode") == mode:
                candidate_id = candidate.get("id")
                if isinstance(candidate_id, str):
                    new_id = candidate_id
                break
    return {"status": "queued", "queueId": new_id}


def install_hooks(fh_acp: Any) -> None:
    server_cls = fh_acp.Server
    if getattr(server_cls, "_openagent_session_extensions", False):
        return
    original_dispatch = server_cls.dispatch

    def resolve_session(server: Any, params: dict[str, Any]) -> tuple[Any, Any]:
        sid = params.get("sessionId")
        if not isinstance(sid, str) or not sid:
            raise _rpcerror(fh_acp, -32602, "sessionId must be a nonempty string")
        conversation = server.sessions.get(sid)
        ctl = getattr(conversation, "ctl", None)
        if conversation is None or ctl is None:
            raise _rpcerror(fh_acp, -32602, "Unknown sessionId; create or load the session first.")
        return conversation, ctl

    def dispatch(server: Any, method: str, params: dict[str, Any], rid: Any) -> dict[str, Any]:
        if method not in EXTENSION_METHODS:
            return original_dispatch(server, method, params, rid)
        if not getattr(server, "initialized", False):
            raise _rpcerror(fh_acp, -32600, "Initialize the connection first.")
        if not isinstance(params, dict):
            raise _rpcerror(fh_acp, -32602, "params must be an object.")
        conversation, ctl = resolve_session(server, params)
        if method == "openagent/session/configure":
            return handle_configure(ctl, params, fh_acp)
        if not getattr(conversation, "active", False):
            raise _rpcerror(fh_acp, -32000, "No active turn to steer or queue.")
        if method == "openagent/session/steer":
            return handle_steer(ctl, params, fh_acp)
        if method == "openagent/session/queue_withdraw":
            return handle_queue_withdraw(ctl, params, fh_acp)
        return handle_queue_edit(ctl, params, fh_acp)

    server_cls.dispatch = dispatch  # type: ignore[method-assign]
    server_cls._openagent_session_extensions = True
