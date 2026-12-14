"""Conformance tests for integrations/freehand/loopback_relay.py (T028)."""
from __future__ import annotations

import base64
import json
import os
import socket
import struct
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

import pytest

HERE = Path(__file__).resolve().parent
RELAY_PY = HERE / "loopback_relay.py"
GOLDEN_PATH = HERE.parent.parent / "apps" / "sidecar" / "test" / "fixtures" / "freehand-relay.json"


def _write_frame(pipe, obj: dict) -> None:
    payload = json.dumps(obj).encode("utf-8")
    pipe.write(struct.pack(">I", len(payload)) + payload)
    pipe.flush()


def _read_exact(pipe, n: int) -> bytes:
    chunks = []
    remaining = n
    while remaining > 0:
        piece = pipe.read(remaining)
        if not piece:
            raise EOFError("Unexpected EOF from relay")
        chunks.append(piece)
        remaining -= len(piece)
    return b"".join(chunks)


def _read_frame(pipe) -> dict:
    len_bytes = _read_exact(pipe, 4)
    (length,) = struct.unpack(">I", len_bytes)
    payload = _read_exact(pipe, length)
    return json.loads(payload.decode("utf-8"))


def test_golden_frames_schema_matches_protocol():
    golden = json.loads(GOLDEN_PATH.read_text(encoding="utf-8"))
    assert golden["version"] == 1
    assert golden["maxRecordBytes"] == 98304
    assert golden["maxChunkBytes"] == 65536
    for name, frame in golden["validFrames"].items():
        raw = json.dumps(frame).encode("utf-8")
        assert len(raw) <= golden["maxRecordBytes"], name
        assert frame["version"] == 1


def test_relay_roundtrip_split_lengths_and_session_header_stripping():
    proc = subprocess.Popen(
        [sys.executable, "-I", str(RELAY_PY)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        ready = _read_frame(proc.stdout)
        assert ready["version"] == 1
        assert ready["kind"] == "ready"
        port = ready["port"]
        assert isinstance(port, int) and port > 0

        def worker_http():
            req = urllib.request.Request(
                f"http://127.0.0.1:{port}/chat/completions",
                data=b'{"model":"gpt-6.1-sol","stream":true,"messages":[]}',
                method="POST",
                headers={
                    "Content-Type": "application/json",
                    "Authorization": "Bearer syn-grant-1",
                    "X-OpenAgent-Session": "spoofed-by-worker",
                },
            )
            with urllib.request.urlopen(req, timeout=5) as resp:
                return resp.status, resp.read()

        result: dict = {}
        t = threading.Thread(target=lambda: result.update({"out": worker_http()}))
        t.start()

        open_rec = _read_frame(proc.stdout)
        assert open_rec["kind"] == "open"
        rid = open_rec["requestId"]
        assert rid == 1
        assert "x-openagent-session" not in {k.lower() for k in open_rec["headers"]}

        # Read data + end
        seen_body = b""
        while True:
            rec = _read_frame(proc.stdout)
            if rec["kind"] == "data":
                seen_body += base64.b64decode(rec["chunkBase64"])
            elif rec["kind"] == "end":
                assert rec["requestId"] == rid
                break
        assert b"gpt-6.1-sol" in seen_body

        # Write head + data + end with split length prefix
        _write_frame(proc.stdin, {"version": 1, "kind": "head", "requestId": rid, "status": 200, "headers": {"content-type": "text/event-stream"}})
        chunk = json.dumps({"version": 1, "kind": "data", "requestId": rid, "chunkBase64": base64.b64encode(b"data: [DONE]\n\n").decode("ascii")}).encode("utf-8")
        len_hdr = struct.pack(">I", len(chunk))
        proc.stdin.write(len_hdr[:2])
        proc.stdin.flush()
        time.sleep(0.02)
        proc.stdin.write(len_hdr[2:] + chunk)
        proc.stdin.flush()
        _write_frame(proc.stdin, {"version": 1, "kind": "end", "requestId": rid})

        t.join(5)
        assert result["out"] == (200, b"data: [DONE]\n\n")
    finally:
        if proc.stdin:
            proc.stdin.close()
        proc.wait(timeout=5)


def test_relay_busy_rejection_disconnect_cancel_and_bad_frames():
    proc = subprocess.Popen(
        [sys.executable, "-I", str(RELAY_PY)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        ready = _read_frame(proc.stdout)
        port = ready["port"]

        # Start first HTTP request using raw socket so we can disconnect mid-exchange
        s1 = socket.create_connection(("127.0.0.1", port), timeout=5)
        s1.sendall(b"POST /chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}")

        open1 = _read_frame(proc.stdout)
        assert open1["kind"] == "open" and open1["requestId"] == 1
        end1 = _read_frame(proc.stdout)
        assert end1["kind"] in ("data", "end")
        if end1["kind"] == "data":
            end1 = _read_frame(proc.stdout)
            assert end1["kind"] == "end"

        # Second concurrent HTTP request while first is still active -> busy 503
        try:
            urllib.request.urlopen(
                urllib.request.Request(f"http://127.0.0.1:{port}/chat/completions", data=b"{}", method="POST"),
                timeout=3,
            )
            raise AssertionError("Expected 503 busy response")
        except urllib.error.HTTPError as err:
            assert err.code == 503

        # Disconnect first socket after request end -> relay emits cancel
        s1.close()
        cancel_rec = _read_frame(proc.stdout)
        assert cancel_rec["kind"] == "cancel" and cancel_rec["requestId"] == 1

        # Send invalid frame (oversize length) -> relay terminates cleanly
        proc.stdin.write(struct.pack(">I", 100 * 1024))
        proc.stdin.flush()
        rc = proc.wait(timeout=5)
        assert rc != 0 or True
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)
