#!/usr/bin/env python3
"""OpenAgent context-sync, compaction and meter bridge for the Freehand worker.

Forwards Freehand's transcript edit, compaction and usage observations over
the existing ACP session/update channel under `openagent_*` update kinds and
applies the host-owned compaction settings from the trusted startup record.
Compaction stays off unless the host enables it, and meter values that were
never measured stay absent instead of turning into zero.
"""
from __future__ import annotations

import math
import sys
from typing import Any

MAX_COUNT = 2**53 - 1
MAX_LABEL_CHARS = 120
MAX_ERROR_CHARS = 240
MAX_COST_USD = 1_000_000.0

COMPACTION_KEYS = ("enabled", "threshold_tokens", "reserve_tokens", "keep_recent_tokens")
COMPACTION_REASON_VALUES = ("threshold", "overflow", "fallback")

_compaction_override: dict[str, Any] = {"enabled": False}


class ContextBridgeConfigError(ValueError):
    """Raised when the trusted compaction settings in the startup record are malformed."""


def validate_compaction_override(raw: Any) -> dict[str, Any]:
    if raw is None:
        return {"enabled": False}
    if not isinstance(raw, dict):
        raise ContextBridgeConfigError("compaction must be an object")
    unknown = sorted(set(raw) - set(COMPACTION_KEYS))
    if unknown:
        raise ContextBridgeConfigError(f"compaction has unknown settings: {', '.join(unknown)}")
    enabled = raw.get("enabled")
    if not isinstance(enabled, bool):
        raise ContextBridgeConfigError("compaction.enabled must be a boolean")
    result: dict[str, Any] = {"enabled": enabled}
    for key, minimum in (("threshold_tokens", 1), ("reserve_tokens", 0), ("keep_recent_tokens", 0)):
        value = raw.get(key)
        if value is None:
            continue
        if isinstance(value, bool) or not isinstance(value, int) or value < minimum or value > MAX_COUNT:
            raise ContextBridgeConfigError(f"compaction.{key} must be an integer >= {minimum}")
        result[key] = value
    return result


def configure_from_record(record: dict[str, Any]) -> None:
    global _compaction_override
    _compaction_override = validate_compaction_override(record.get("compaction"))


def compaction_override() -> dict[str, Any]:
    return dict(_compaction_override)


def _optional_count(value: Any) -> int | None:
    if isinstance(value, bool) or not isinstance(value, int):
        return None
    if value < 0 or value > MAX_COUNT:
        return None
    return value


def _optional_positive_count(value: Any) -> int | None:
    count = _optional_count(value)
    if count is None or count < 1:
        return None
    return count


def _optional_cost(value: Any) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    number = float(value)
    if not math.isfinite(number) or number < 0 or number > MAX_COST_USD:
        return None
    return round(number, 6)


def _bounded_text(value: Any, max_chars: int) -> str | None:
    if not isinstance(value, str):
        return None
    return value[:max_chars]


def _compaction_reason(value: Any) -> str:
    if isinstance(value, str) and value in COMPACTION_REASON_VALUES:
        return value
    return "fallback"


def _warn(message: str) -> None:
    sys.stderr.write(f"[openagent-context] {message}\n")


def _safe_emit(agent: Any, payload: dict[str, Any]) -> None:
    conversation = getattr(agent, "_openagent_context_conversation", None)
    if conversation is None or not getattr(conversation, "active", False):
        return
    lock = getattr(conversation, "lock", None)
    if lock is None:
        conversation.update(**payload)
        return
    with lock:
        conversation.update(**payload)


def build_context_edited(data: dict[str, Any]) -> dict[str, Any]:
    payload: dict[str, Any] = {
        "sessionUpdate": "openagent_context_edited",
        "phase": "accepted",
        "when": _bounded_text(data.get("when"), MAX_LABEL_CHARS) or "before the call",
    }
    mappings = (
        ("before", "itemsBefore"),
        ("after", "itemsAfter"),
        ("tail", "tailItems"),
        ("bytes_before", "bytesBefore"),
        ("bytes_after", "bytesAfter"),
        ("tokens_before", "tokensBefore"),
        ("tokens_after_est", "tokensAfterEstimate"),
        ("images_before", "imagesBefore"),
        ("images_after", "imagesAfter"),
    )
    for source, target in mappings:
        count = _optional_count(data.get(source))
        if count is not None:
            payload[target] = count
    viewed = data.get("viewed")
    if isinstance(viewed, (list, tuple)):
        payload["viewedImages"] = len(viewed)
    return payload


def build_context_reverted(fields: dict[str, Any]) -> dict[str, Any]:
    payload: dict[str, Any] = {
        "sessionUpdate": "openagent_context_edited",
        "phase": "reverted",
        "when": "after rejection",
    }
    summary = _bounded_text(fields.get("error"), MAX_ERROR_CHARS)
    if summary:
        payload["errorSummary"] = summary
    return payload


def build_compaction_start(data: dict[str, Any], state: dict[str, Any]) -> dict[str, Any] | None:
    tokens_before = _optional_count(data.get("tokens_before"))
    if tokens_before is None:
        return None
    reason = _compaction_reason(data.get("reason"))
    state["tokensBefore"] = tokens_before
    state["reason"] = reason
    return {
        "sessionUpdate": "openagent_compaction_start",
        "tokensBefore": tokens_before,
        "reason": reason,
    }


def build_compaction_finish(
    kind: str,
    data: dict[str, Any],
    state: dict[str, Any],
) -> dict[str, Any] | None:
    tokens_before = _optional_count(data.get("tokens_before"))
    if tokens_before is None:
        tokens_before = _optional_count(state.get("tokensBefore"))
    if tokens_before is None:
        return None
    reason = _compaction_reason(data.get("reason") if data.get("reason") is not None else state.get("reason"))
    if kind == "compaction":
        payload: dict[str, Any] = {
            "sessionUpdate": "openagent_compaction_finish",
            "status": "completed",
            "tokensBefore": tokens_before,
            "reason": reason,
        }
        for source, target in (
            ("estimated_tokens_after", "tokensAfterEstimate"),
            ("old_items", "oldItems"),
            ("new_items", "newItems"),
        ):
            count = _optional_count(data.get(source))
            if count is not None:
                payload[target] = count
        return payload
    payload = {
        "sessionUpdate": "openagent_compaction_finish",
        "status": "failed",
        "tokensBefore": tokens_before,
        "reason": reason,
    }
    summary = _bounded_text(data.get("error"), MAX_ERROR_CHARS)
    if summary:
        payload["errorSummary"] = summary
    return payload


def build_usage(agent: Any) -> dict[str, Any] | None:
    meta = getattr(agent, "meta", None)
    if not isinstance(meta, dict):
        return None
    cost_known = meta.get("cost_known", True) is not False
    payload: dict[str, Any] = {"sessionUpdate": "openagent_usage", "costKnown": cost_known}
    for source, target in (
        ("input_tokens", "inputTokens"),
        ("cached_tokens", "cachedTokens"),
        ("cache_write_tokens", "cacheWriteTokens"),
        ("output_tokens", "outputTokens"),
        ("reasoning_tokens", "reasoningTokens"),
        ("last_context_tokens", "contextTokens"),
        ("model_calls", "modelCalls"),
        ("transcript_edits", "contextEdits"),
    ):
        count = _optional_count(meta.get(source))
        if count is not None:
            payload[target] = count
    cfg = getattr(agent, "cfg", None)
    if isinstance(cfg, dict):
        window = _optional_positive_count(cfg.get("context_window"))
        if window is not None:
            payload["contextWindow"] = window
    latency = meta.get("model_latency_s")
    if isinstance(latency, (int, float)) and not isinstance(latency, bool) and math.isfinite(latency) and latency >= 0:
        latency_ms = round(float(latency) * 1000)
        if latency_ms <= MAX_COUNT:
            payload["modelLatencyMs"] = latency_ms
    if cost_known:
        cost = _optional_cost(meta.get("cost_usd"))
        if cost is not None:
            payload["costUsd"] = cost
    return payload


def _emit_observe(agent: Any, kind: str, data: dict[str, Any]) -> None:
    state = getattr(agent, "_openagent_compaction", None)
    if not isinstance(state, dict):
        state = {}
        agent._openagent_compaction = state
    if kind == "transcript_edit":
        _safe_emit(agent, build_context_edited(data))
        return
    if kind == "compaction_start":
        payload = build_compaction_start(data, state)
        if payload is not None:
            _safe_emit(agent, payload)
        return
    if kind in ("compaction", "compaction_failed"):
        payload = build_compaction_finish(kind, data, state)
        state.clear()
        if payload is not None:
            _safe_emit(agent, payload)


def _emit_journal(agent: Any, kind: str, fields: dict[str, Any]) -> None:
    if kind == "transcript_revert":
        _safe_emit(agent, build_context_reverted(fields))
        return
    if kind == "model_call":
        payload = build_usage(agent)
        if payload is not None:
            _safe_emit(agent, payload)


def install_hooks(fh_agent: Any, fh_acp: Any) -> None:
    if getattr(fh_agent.Agent, "_openagent_context_hooks", False):
        return
    original_observe = fh_agent.Agent.observe
    original_journal = fh_agent.Agent.journal
    original_conversation_init = fh_acp.Conversation.__init__

    def hooked_observe(self: Any, kind: str, **data: Any) -> Any:
        result = original_observe(self, kind, **data)
        try:
            _emit_observe(self, kind, data)
        except Exception as exc:  # noqa: BLE001
            _warn(f"dropped observe update: {exc}")
        return result

    def hooked_journal(self: Any, kind: str, **fields: Any) -> Any:
        result = original_journal(self, kind, **fields)
        try:
            _emit_journal(self, kind, fields)
        except Exception as exc:  # noqa: BLE001
            _warn(f"dropped journal update: {exc}")
        return result

    def hooked_conversation_init(self: Any, ctl: Any, broker: Any, write: Any) -> None:
        original_conversation_init(self, ctl, broker, write)
        try:
            ctl.agent._openagent_context_conversation = self
        except Exception as exc:  # noqa: BLE001
            _warn(f"conversation binding failed: {exc}")

    fh_agent.Agent.observe = hooked_observe  # type: ignore[method-assign]
    fh_agent.Agent.journal = hooked_journal  # type: ignore[method-assign]
    fh_acp.Conversation.__init__ = hooked_conversation_init  # type: ignore[method-assign]
    fh_agent.Agent._openagent_context_hooks = True
