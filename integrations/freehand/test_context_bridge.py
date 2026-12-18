#!/usr/bin/env python3
"""Offline tests for the Freehand context-sync/compaction/meter bridge.

Runs without importing the vendored Freehand package: fake modules stand in
for `freehand.runtime.agent` and `freehand.acp` so the fail-closed compaction
settings and the emitted `openagent_*` payloads are verified in isolation.
"""
from __future__ import annotations

import importlib.util
import threading
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

MODULE_PATH = Path(__file__).with_name("context_bridge.py")


def load_module() -> Any:
    spec = importlib.util.spec_from_file_location("openagent_context_bridge_test", MODULE_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_compaction_defaults_off_and_rejects_bad_settings() -> None:
    bridge = load_module()
    assert bridge.validate_compaction_override(None) == {"enabled": False}
    assert bridge.validate_compaction_override({"enabled": True}) == {"enabled": True}
    assert bridge.validate_compaction_override(
        {
            "enabled": True,
            "threshold_tokens": 50_000,
            "reserve_tokens": 1024,
            "keep_recent_tokens": 2000,
        }
    ) == {
        "enabled": True,
        "threshold_tokens": 50_000,
        "reserve_tokens": 1024,
        "keep_recent_tokens": 2000,
    }
    for bad in (
        [],
        {"enabled": "yes"},
        {"enabled": True, "mystery": 1},
        {"enabled": True, "threshold_tokens": 0},
        {"enabled": True, "reserve_tokens": -1},
        {"enabled": True, "keep_recent_tokens": 1.5},
        {"enabled": True, "keep_recent_tokens": True},
    ):
        with pytest.raises(bridge.ContextBridgeConfigError):
            bridge.validate_compaction_override(bad)


def test_configure_from_record_defaults_disabled() -> None:
    bridge = load_module()
    bridge.configure_from_record({})
    assert bridge.compaction_override() == {"enabled": False}
    bridge.configure_from_record({"compaction": {"enabled": True, "threshold_tokens": 100}})
    assert bridge.compaction_override() == {"enabled": True, "threshold_tokens": 100}
    override = bridge.compaction_override()
    override["enabled"] = False
    assert bridge.compaction_override()["enabled"] is True
    with pytest.raises(bridge.ContextBridgeConfigError):
        bridge.configure_from_record({"compaction": {"enabled": 1}})


def test_context_edited_payload_is_bounded_and_typed() -> None:
    bridge = load_module()
    payload = bridge.build_context_edited(
        {
            "when": "before the call",
            "before": 12,
            "after": 8,
            "bytes_before": 40_000,
            "bytes_after": 21_000,
            "tokens_before": None,
            "tokens_after_est": 4800,
            "images_before": 2,
            "images_after": 1,
            "viewed": [{"kb": 12}],
            "ignored": "secret",
        }
    )
    assert payload == {
        "sessionUpdate": "openagent_context_edited",
        "phase": "accepted",
        "when": "before the call",
        "itemsBefore": 12,
        "itemsAfter": 8,
        "bytesBefore": 40_000,
        "bytesAfter": 21_000,
        "tokensAfterEstimate": 4800,
        "imagesBefore": 2,
        "imagesAfter": 1,
        "viewedImages": 1,
    }
    assert bridge.build_context_edited({"when": "x" * 300, "after": -5, "before": True}) == {
        "sessionUpdate": "openagent_context_edited",
        "phase": "accepted",
        "when": "x" * 120,
    }


def test_context_reverted_truncates_error_summary() -> None:
    bridge = load_module()
    payload = bridge.build_context_reverted({"error": "E" * 500})
    assert payload == {
        "sessionUpdate": "openagent_context_edited",
        "phase": "reverted",
        "when": "after rejection",
        "errorSummary": "E" * 240,
    }
    assert bridge.build_context_reverted({}) == {
        "sessionUpdate": "openagent_context_edited",
        "phase": "reverted",
        "when": "after rejection",
    }


def test_compaction_events_require_measured_tokens_and_normalize_reason() -> None:
    bridge = load_module()
    state: dict[str, Any] = {}
    assert bridge.build_compaction_start({"reason": "threshold"}, state) is None
    start = bridge.build_compaction_start({"tokens_before": 41_000, "reason": "threshold"}, state)
    assert start == {
        "sessionUpdate": "openagent_compaction_start",
        "tokensBefore": 41_000,
        "reason": "threshold",
    }
    assert state == {"tokensBefore": 41_000, "reason": "threshold"}

    completed = bridge.build_compaction_finish(
        "compaction",
        {
            "tokens_before": 41_000,
            "estimated_tokens_after": 12_000,
            "old_items": 20,
            "new_items": 3,
            "archive": "/home/private/compaction.json",
            "reason": "threshold",
        },
        state,
    )
    assert completed == {
        "sessionUpdate": "openagent_compaction_finish",
        "status": "completed",
        "tokensBefore": 41_000,
        "reason": "threshold",
        "tokensAfterEstimate": 12_000,
        "oldItems": 20,
        "newItems": 3,
    }

    failed = bridge.build_compaction_finish("compaction_failed", {"error": "F" * 400}, state)
    assert failed == {
        "sessionUpdate": "openagent_compaction_finish",
        "status": "failed",
        "tokensBefore": 41_000,
        "reason": "threshold",
        "errorSummary": "F" * 240,
    }
    state.clear()
    assert bridge.build_compaction_finish("compaction_failed", {"error": "no start"}, state) is None
    unknown_reason = bridge.build_compaction_start({"tokens_before": 5, "reason": "mystery"}, {})
    assert unknown_reason == {
        "sessionUpdate": "openagent_compaction_start",
        "tokensBefore": 5,
        "reason": "fallback",
    }


def test_usage_payload_preserves_zero_and_unknown_cost() -> None:
    bridge = load_module()
    known_agent = SimpleNamespace(
        meta={
            "input_tokens": 0,
            "cached_tokens": 0,
            "cache_write_tokens": 0,
            "output_tokens": 0,
            "reasoning_tokens": 0,
            "last_context_tokens": 0,
            "model_calls": 1,
            "transcript_edits": 0,
            "cost_usd": 0.0,
            "cost_known": True,
            "model_latency_s": 1.26,
        },
        cfg={"context_window": 8000},
    )
    assert bridge.build_usage(known_agent) == {
        "sessionUpdate": "openagent_usage",
        "costKnown": True,
        "inputTokens": 0,
        "cachedTokens": 0,
        "cacheWriteTokens": 0,
        "outputTokens": 0,
        "reasoningTokens": 0,
        "contextTokens": 0,
        "modelCalls": 1,
        "contextEdits": 0,
        "contextWindow": 8000,
        "modelLatencyMs": 1260,
        "costUsd": 0.0,
    }

    unknown_agent = SimpleNamespace(
        meta={
            "input_tokens": 50,
            "output_tokens": 0,
            "cost_usd": 0.0,
            "cost_known": False,
        },
        cfg={"context_window": 0},
    )
    assert bridge.build_usage(unknown_agent) == {
        "sessionUpdate": "openagent_usage",
        "costKnown": False,
        "inputTokens": 50,
        "outputTokens": 0,
    }

    assert bridge.build_usage(SimpleNamespace(meta=None, cfg=None)) is None


class FakeAgentBase:
    def observe(self, kind: str, **data: Any) -> Any:
        self.observed.append((kind, dict(data)))
        return "observed"

    def journal(self, kind: str, **fields: Any) -> Any:
        self.journaled.append((kind, dict(fields)))
        return "journaled"


class FakeConversationBase:
    def __init__(self, ctl: Any, broker: Any, write: Any) -> None:
        self.ctl = ctl
        self.broker = broker
        self.write = write
        self.active = True
        self.lock = threading.RLock()
        self.writes: list[dict[str, Any]] = []

    def update(self, **update: Any) -> None:
        self.writes.append(update)


def make_fake_freehand(bridge: Any) -> tuple[Any, Any, FakeAgentBase, FakeConversationBase]:
    fh_agent = SimpleNamespace(Agent=FakeAgentBase)
    fh_acp = SimpleNamespace(Conversation=FakeConversationBase)
    bridge.install_hooks(fh_agent, fh_acp)
    bridge.install_hooks(fh_agent, fh_acp)
    agent = FakeAgentBase()
    agent.observed = []
    agent.journaled = []
    agent.meta = {"input_tokens": 10, "output_tokens": 4, "model_calls": 1, "cost_usd": 0.0, "cost_known": True}
    agent.cfg = {"context_window": 8000}
    ctl = SimpleNamespace(agent=agent)
    conversation = FakeConversationBase(ctl, None, None)
    return fh_agent, fh_acp, agent, conversation


def test_hooks_bind_conversation_and_forward_updates() -> None:
    bridge = load_module()
    bridge.configure_from_record({"compaction": {"enabled": True, "threshold_tokens": 1000}})
    fh_agent, fh_acp, agent, conversation = make_fake_freehand(bridge)

    agent.observe("transcript_edit", when="before the call", before=4, after=3, viewed=None)
    agent.observe("compaction_start", tokens_before=1500, reason="threshold")
    agent.observe("compaction", tokens_before=1500, estimated_tokens_after=600, old_items=8, new_items=2,
                  archive="/home/private/archive.json", reason="threshold")
    agent.journal("transcript_revert", error="HTTP 400 unpaired tool call")
    agent.journal("model_call", input_tokens=10)
    agent.observe("text", delta="hello")

    sent = conversation.writes
    assert [item["sessionUpdate"] for item in sent] == [
        "openagent_context_edited",
        "openagent_compaction_start",
        "openagent_compaction_finish",
        "openagent_context_edited",
        "openagent_usage",
    ]
    assert sent[0] == {
        "sessionUpdate": "openagent_context_edited",
        "phase": "accepted",
        "when": "before the call",
        "itemsBefore": 4,
        "itemsAfter": 3,
    }
    assert sent[2] == {
        "sessionUpdate": "openagent_compaction_finish",
        "status": "completed",
        "tokensBefore": 1500,
        "reason": "threshold",
        "tokensAfterEstimate": 600,
        "oldItems": 8,
        "newItems": 2,
    }
    assert sent[3]["phase"] == "reverted"
    assert sent[4]["sessionUpdate"] == "openagent_usage"
    assert sent[4]["inputTokens"] == 10
    assert agent.observed[-1] == ("text", {"delta": "hello"})
    assert agent.journaled[-1][0] == "model_call"


def test_hooks_drop_updates_when_conversation_inactive_or_failing() -> None:
    bridge = load_module()
    fh_agent, _, agent, conversation = make_fake_freehand(bridge)
    conversation.active = False
    agent.observe("transcript_edit", when="before the call", before=1, after=1)
    assert conversation.writes == []

    class ExplodingConversation(FakeConversationBase):
        def update(self, **update: Any) -> None:
            raise RuntimeError("socket closed")

    conversation.active = True
    exploding = ExplodingConversation(SimpleNamespace(agent=agent), None, None)
    agent._openagent_context_conversation = exploding
    assert agent.journal("model_call") == "journaled"
    assert agent.observe("transcript_edit", when="before the call") == "observed"
    assert exploding.writes == []


def test_conversation_init_binds_agent_for_hooks() -> None:
    bridge = load_module()
    _, fh_acp, agent, _ = make_fake_freehand(bridge)
    ctl = SimpleNamespace(agent=agent)
    conversation = fh_acp.Conversation(ctl, None, None)
    assert agent._openagent_context_conversation is conversation
    assert conversation.active is True
