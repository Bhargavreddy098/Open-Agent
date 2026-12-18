#!/usr/bin/env python3
"""Offline tests for OpenAgent Freehand ACP session extensions."""
from __future__ import annotations

import importlib.util
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

MODULE_PATH = Path(__file__).with_name("session_extensions.py")


def load_module() -> Any:
    spec = importlib.util.spec_from_file_location("openagent_session_extensions_test", MODULE_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class FakeRpcError(Exception):
    def __init__(self, code: int, message: str) -> None:
        super().__init__(message)
        self.code = code
        self.message = message


class ControlError(Exception):
    pass


class FakeAcp:
    RpcError = FakeRpcError

    class Server:
        initialized = True
        sessions: dict[str, Any] = {}

        def dispatch(self, method: str, params: dict[str, Any], rid: Any) -> dict[str, Any]:
            if method == "ping":
                return {"pong": rid}
            raise FakeRpcError(-32601, "Method not found")


class FakeController:
    def __init__(self) -> None:
        self.agent = SimpleNamespace(cfg={"model": "pinned-model", "reasoning_effort": "medium"})
        self.waiting: list[dict[str, Any]] = []
        self.configure_calls: list[tuple[str, Any]] = []
        self.sent: list[tuple[str, list[Any], str]] = []
        self.unqueued: list[tuple[str, str]] = []
        self.busy = True
        self.next_id = 0
        self.fail_configure = False
        self.fail_unqueue = False

    def configure(self, key: str, value: Any) -> None:
        if self.fail_configure:
            raise ControlError("pinned-model takes low or high.")
        self.configure_calls.append((key, value))
        self.agent.cfg[key] = value

    def send(self, text: str, images: list[Any] | None = None, mode: str = "steer") -> str:
        self.sent.append((text, list(images or []), mode))
        if not self.busy:
            return "started"
        self.next_id += 1
        self.waiting.append({"id": f"q-{self.next_id}", "text": text, "mode": mode})
        return "queued"

    def unqueue(self, text: str, queue_id: str = "") -> None:
        if self.fail_unqueue:
            raise ControlError("The model has read it already.")
        if queue_id:
            entry = next((item for item in self.waiting if item.get("id") == queue_id), None)
            if entry is None:
                raise ControlError("The model has read it already.")
            self.waiting.remove(entry)
            self.unqueued.append((entry["text"], queue_id))
            return
        for index in range(len(self.waiting) - 1, -1, -1):
            if self.waiting[index].get("text") == text:
                self.waiting.pop(index)
                self.unqueued.append((text, queue_id))
                return
        raise ControlError("The model has read it already.")


def make_server(module: Any, active: bool = True) -> tuple[Any, FakeController]:
    module.configure_from_record({"pinnedModel": "pinned-model"})
    if hasattr(FakeAcp.Server, "_openagent_session_extensions"):
        delattr(FakeAcp.Server, "_openagent_session_extensions")
    module.install_hooks(FakeAcp)
    ctl = FakeController()
    FakeAcp.Server.initialized = True
    FakeAcp.Server.sessions = {"sess-1": SimpleNamespace(ctl=ctl, active=active)}
    return FakeAcp.Server(), ctl


def test_configure_validates_and_enforces_model_connection_pins() -> None:
    module = load_module()
    server, ctl = make_server(module)
    result = server.dispatch(
        "openagent/session/configure",
        {
            "sessionId": "sess-1",
            "reasoningEffort": "high",
            "maxOutputTokens": 4096,
            "serviceTier": "priority",
            "modelOptions": {"temperature": 0.2, "seed": 7},
            "model": "pinned-model",
        },
        "rid-1",
    )
    assert result["model"] == "pinned-model"
    assert result["applied"]["reasoningEffort"] == "high"
    assert ctl.configure_calls == [("reasoning_effort", "high")]
    assert ctl.agent.cfg["max_output_tokens"] == 4096
    assert ctl.agent.cfg["service_tier"] == "priority"
    assert ctl.agent.cfg["model_options"] == {"temperature": 0.2, "seed": 7}

    with pytest.raises(FakeRpcError) as old_model:
        server.dispatch(
            "openagent/session/configure",
            {"sessionId": "sess-1", "model": "old-pinned-model"},
            "rid-2",
        )
    assert old_model.value.code == -32000
    assert "MODEL_PIN_VIOLATION" in old_model.value.message

    with pytest.raises(FakeRpcError) as connection:
        server.dispatch(
            "openagent/session/configure",
            {"sessionId": "sess-1", "connectionId": "conn-other"},
            "rid-3",
        )
    assert connection.value.code == -32000
    assert "CONNECTION_PIN_VIOLATION" in connection.value.message

    bad_payloads = [
        {"sessionId": "sess-1", "unknownField": True},
        {"sessionId": "sess-1", "maxOutputTokens": 0},
        {"sessionId": "sess-1", "maxOutputTokens": True},
        {"sessionId": "sess-1", "maxOutputTokens": 10**9},
        {"sessionId": "sess-1", "serviceTier": "bad tier"},
        {"sessionId": "sess-1", "serviceTier": 5},
        {"sessionId": "sess-1", "modelOptions": {"bad key": 1}},
        {"sessionId": "sess-1", "modelOptions": {"nested": {"a": 1}}},
        {"sessionId": "sess-1", "modelOptions": "x"},
        {"sessionId": "sess-1", "model": ""},
        {"sessionId": "sess-1", "reasoningEffort": "x" * 40},
    ]
    for payload in bad_payloads:
        with pytest.raises(FakeRpcError) as invalid:
            server.dispatch("openagent/session/configure", payload, "rid-bad")
        assert invalid.value.code == -32602

    ctl.fail_configure = True
    with pytest.raises(FakeRpcError) as effort:
        server.dispatch(
            "openagent/session/configure",
            {"sessionId": "sess-1", "reasoningEffort": "low"},
            "rid-4",
        )
    assert effort.value.code == -32000
    assert "takes low or high" in effort.value.message


def test_steer_and_queue_require_active_turn_and_validate_text() -> None:
    module = load_module()
    server, ctl = make_server(module)
    result = server.dispatch(
        "openagent/session/steer",
        {"sessionId": "sess-1", "text": "focus on tests", "mode": "steer"},
        "rid-1",
    )
    assert result == {"status": "queued", "mode": "steer", "queueId": "q-1"}
    queued = server.dispatch(
        "openagent/session/steer",
        {"sessionId": "sess-1", "text": "then update docs", "mode": "queue"},
        "rid-2",
    )
    assert queued == {"status": "queued", "mode": "queue", "queueId": "q-2"}
    assert [mode for _, _, mode in ctl.sent] == ["steer", "queue"]

    for payload in (
        {"sessionId": "sess-1", "text": "   "},
        {"sessionId": "sess-1", "text": "x" * 64_001},
        {"sessionId": "sess-1", "text": "ok", "mode": "inject"},
        {"sessionId": "sess-1", "text": "ok", "extra": 1},
    ):
        with pytest.raises(FakeRpcError) as invalid:
            server.dispatch("openagent/session/steer", payload, "rid-bad")
        assert invalid.value.code == -32602

    idle_server, _idle_ctl = make_server(module, active=False)
    with pytest.raises(FakeRpcError) as idle:
        idle_server.dispatch(
            "openagent/session/steer",
            {"sessionId": "sess-1", "text": "too early"},
            "rid-idle",
        )
    assert idle.value.code == -32000
    assert "No active turn" in idle.value.message


def test_queue_withdraw_and_edit_operate_on_waiting_entries() -> None:
    module = load_module()
    server, ctl = make_server(module)
    ctl.waiting = [
        {"id": "q-old", "text": "first queued", "mode": "queue"},
        {"id": "q-keep", "text": "keep me", "mode": "steer"},
    ]
    edited = server.dispatch(
        "openagent/session/queue_edit",
        {"sessionId": "sess-1", "queueId": "q-old", "text": "edited message"},
        "rid-1",
    )
    assert edited["status"] == "queued"
    assert edited["queueId"] is not None
    assert edited["queueId"] != "q-old"
    assert ctl.unqueued == [("first queued", "q-old")]
    assert any(item["text"] == "edited message" and item["mode"] == "queue" for item in ctl.waiting)

    withdrawn = server.dispatch(
        "openagent/session/queue_withdraw",
        {"sessionId": "sess-1", "queueId": edited["queueId"]},
        "rid-2",
    )
    assert withdrawn == {"withdrawn": True}
    assert [item["text"] for item in ctl.waiting] == ["keep me"]

    with pytest.raises(FakeRpcError) as missing:
        server.dispatch(
            "openagent/session/queue_edit",
            {"sessionId": "sess-1", "queueId": "q-missing", "text": "new"},
            "rid-3",
        )
    assert missing.value.code == -32000
    with pytest.raises(FakeRpcError) as mode_change:
        server.dispatch(
            "openagent/session/queue_edit",
            {"sessionId": "sess-1", "queueId": "q-keep", "text": "new", "mode": "queue"},
            "rid-4",
        )
    assert mode_change.value.code == -32602
    with pytest.raises(FakeRpcError) as no_target:
        server.dispatch("openagent/session/queue_withdraw", {"sessionId": "sess-1"}, "rid-5")
    assert no_target.value.code == -32602

    ctl.fail_unqueue = True
    with pytest.raises(FakeRpcError) as read:
        server.dispatch(
            "openagent/session/queue_withdraw",
            {"sessionId": "sess-1", "text": "already read"},
            "rid-6",
        )
    assert read.value.code == -32000
    assert "read it already" in read.value.message


def test_hooks_install_once_and_leave_upstream_methods_untouched() -> None:
    module = load_module()
    server, _ctl = make_server(module)
    assert server.dispatch("ping", {}, "p-1") == {"pong": "p-1"}
    with pytest.raises(FakeRpcError) as unknown_method:
        server.dispatch("session/unknown", {}, "p-2")
    assert unknown_method.value.code == -32601

    module.install_hooks(FakeAcp)
    assert FakeAcp.Server._openagent_session_extensions is True
    assert server.dispatch("ping", {}, "p-3") == {"pong": "p-3"}

    with pytest.raises(FakeRpcError) as unknown_session:
        server.dispatch(
            "openagent/session/steer",
            {"sessionId": "missing", "text": "hello"},
            "p-4",
        )
    assert unknown_session.value.code == -32602

    FakeAcp.Server.initialized = False
    with pytest.raises(FakeRpcError) as not_initialized:
        server.dispatch(
            "openagent/session/configure",
            {"sessionId": "sess-1"},
            "p-5",
        )
    assert not_initialized.value.code == -32600
    FakeAcp.Server.initialized = True


def test_configure_from_record_rejects_bad_pinned_model() -> None:
    module = load_module()
    module.configure_from_record({})
    assert module.pinned_model() == ""
    module.configure_from_record({"pinnedModel": " model-x "})
    assert module.pinned_model() == "model-x"
    for bad in ({"pinnedModel": ""}, {"pinnedModel": 5}, {"pinnedModel": "x" * 300}):
        with pytest.raises(module.ExtensionConfigError):
            module.configure_from_record(bad)

def test_model_repin_requires_bridge_grant_and_rejects_old_model() -> None:
    import os

    module = load_module()
    server, ctl = make_server(module)
    grant = "A" * 43
    previous = os.environ.get(module.GRANT_ENV_VAR)
    try:
        result = server.dispatch(
            "openagent/session/configure",
            {"sessionId": "sess-1", "model": "new-model", "reasoningEffort": "high", "bridgeGrant": grant},
            "rid-repin",
        )
        assert result["model"] == "new-model"
        assert result["applied"]["model"] == "new-model"
        assert result["applied"]["reasoningEffort"] == "high"
        assert ("reasoning_effort", "high") in ctl.configure_calls
        assert ("model", "new-model") in ctl.configure_calls
        assert os.environ.get(module.GRANT_ENV_VAR) == grant
        assert module.guard_allows_model("pinned-model") is True
        assert module.guard_allows_model("new-model") is True
        assert module.guard_allows_model("pinned-model") is False

        with pytest.raises(FakeRpcError) as missing_grant:
            server.dispatch(
                "openagent/session/configure",
                {"sessionId": "sess-1", "model": "pinned-model"},
                "rid-old",
            )
        assert missing_grant.value.code == -32000
        assert "MODEL_PIN_VIOLATION" in missing_grant.value.message

        with pytest.raises(FakeRpcError) as bad_grant:
            server.dispatch(
                "openagent/session/configure",
                {"sessionId": "sess-1", "model": "another-model", "bridgeGrant": "short"},
                "rid-bad-grant",
            )
        assert bad_grant.value.code == -32602

        with pytest.raises(FakeRpcError) as orphan_grant:
            server.dispatch(
                "openagent/session/configure",
                {"sessionId": "sess-1", "bridgeGrant": grant},
                "rid-orphan",
            )
        assert orphan_grant.value.code == -32602
    finally:
        if previous is None:
            os.environ.pop(module.GRANT_ENV_VAR, None)
        else:
            os.environ[module.GRANT_ENV_VAR] = previous
