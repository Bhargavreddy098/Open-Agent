#!/usr/bin/env python3
"""WSL2 loopback HTTP-to-stdio relay v1 for OpenAgent 014 private inference bridge.

Binds strictly to 127.0.0.1:0, allows one active HTTP exchange at a time,
frames records over stdio with 4-byte big-endian length + UTF-8 JSON (<= 96 KiB),
strips any worker-supplied X-OpenAgent-Session header, bounds queued chunks to 4
with a 4 s stall cutoff, and monitors peer socket disconnects concurrently.
"""
from __future__ import annotations

import base64
import http.server
import json
import os
import queue
import select
import socketserver
import struct
import sys
import threading
import time
from pathlib import Path
from typing import Any

PROTOCOL_VERSION = 1
MAX_RECORD_BYTES = 96 * 1024
MAX_CHUNK_BYTES = 64 * 1024
MAX_QUEUED_CHUNKS = 4
STALL_TIMEOUT_S = 4.0
MAX_HEADER_BYTES = 16 * 1024

ALLOWED_REQUEST_HEADERS = {"host", "content-type", "authorization", "accept", "content-length"}
ALLOWED_RESPONSE_HEADERS = {"content-type", "retry-after"}


def _wsl_boot_id() -> str:
    try:
        return Path("/proc/sys/kernel/random/boot_id").read_text(encoding="utf-8").strip()
    except OSError:
        return "linux-boot-unavailable"


class _ActiveExchange:
    def __init__(self, request_id: int, sock: Any) -> None:
        self.request_id = request_id
        self.sock = sock
        self.head_received = False
        self.finished = False
        self.status = 502
        self.headers: dict[str, str] = {}
        self.head_event = threading.Event()
        self.resp_queue: queue.Queue[tuple[str, Any]] = queue.Queue(maxsize=MAX_QUEUED_CHUNKS)
        self.disconnected = threading.Event()
        self.cancel_sent = False
        self.lock = threading.Lock()


class RelayRuntime:
    def __init__(self, stdin_fd: int, stdout_fd: int) -> None:
        self.stdin_fd = stdin_fd
        self.stdout_fd = stdout_fd
        self.write_lock = threading.Lock()
        self.state_lock = threading.Lock()
        self.stopped = threading.Event()
        self.next_request_id = 1
        self.active: _ActiveExchange | None = None
        self.server: socketserver.ThreadingTCPServer | None = None

    def send_record(self, obj: dict[str, Any]) -> bool:
        if self.stopped.is_set():
            return False
        raw = json.dumps(obj, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
        if len(raw) > MAX_RECORD_BYTES:
            self.shutdown()
            return False
        frame = struct.pack(">I", len(raw)) + raw
        with self.write_lock:
            if self.stopped.is_set():
                return False
            view = memoryview(frame)
            while view:
                try:
                    written = os.write(self.stdout_fd, view)
                    if written <= 0:
                        self.shutdown()
                        return False
                    view = view[written:]
                except OSError:
                    self.shutdown()
                    return False
        return True

    def _read_exact(self, n: int) -> bytes:
        chunks: list[bytes] = []
        remaining = n
        while remaining > 0 and not self.stopped.is_set():
            try:
                piece = os.read(self.stdin_fd, remaining)
            except OSError:
                raise EOFError("stdin error") from None
            if not piece:
                raise EOFError("stdin EOF")
            chunks.append(piece)
            remaining -= len(piece)
        if remaining > 0:
            raise EOFError("stopped")
        return b"".join(chunks)

    def read_loop(self) -> None:
        try:
            while not self.stopped.is_set():
                hdr = self._read_exact(4)
                (length,) = struct.unpack(">I", hdr)
                if length <= 0 or length > MAX_RECORD_BYTES:
                    raise ValueError(f"Invalid relay frame length: {length}")
                payload = self._read_exact(length)
                rec = json.loads(payload.decode("utf-8"))
                if not isinstance(rec, dict) or rec.get("version") != PROTOCOL_VERSION:
                    raise ValueError("Invalid relay frame version")
                kind = rec.get("kind")
                rid = rec.get("requestId")
                if not isinstance(rid, int) or isinstance(rid, bool) or rid < 1:
                    raise ValueError("Invalid requestId")

                with self.state_lock:
                    ex = self.active
                if ex is None or ex.request_id != rid:
                    # Stale or mismatched requestId is terminal protocol drift
                    raise ValueError(f"Unexpected requestId {rid}")

                if kind == "head":
                    if ex.head_received:
                        raise ValueError("Duplicate head frame")
                    status = rec.get("status")
                    raw_headers = rec.get("headers") or {}
                    if not isinstance(status, int) or isinstance(status, bool) or not isinstance(raw_headers, dict):
                        raise ValueError("Invalid head frame")
                    clean_headers: dict[str, str] = {}
                    for hk, hv in raw_headers.items():
                        if isinstance(hk, str) and isinstance(hv, str) and hk.lower() in ALLOWED_RESPONSE_HEADERS:
                            clean_headers[hk.lower()] = hv
                    ex.status = status
                    ex.headers = clean_headers
                    ex.head_received = True
                    ex.head_event.set()
                elif kind == "data":
                    if not ex.head_received:
                        raise ValueError("data frame before head")
                    b64 = rec.get("chunkBase64")
                    if not isinstance(b64, str):
                        raise ValueError("Invalid chunkBase64")
                    chunk = base64.b64decode(b64, validate=True)
                    if len(chunk) > MAX_CHUNK_BYTES:
                        raise ValueError("Chunk exceeds 64 KiB")
                    try:
                        ex.resp_queue.put(("data", chunk), timeout=STALL_TIMEOUT_S)
                    except queue.Full:
                        raise TimeoutError("Downstream response queue stalled") from None
                elif kind == "end":
                    if not ex.head_received:
                        raise ValueError("end frame before head")
                    try:
                        ex.resp_queue.put(("end", None), timeout=STALL_TIMEOUT_S)
                    except queue.Full:
                        raise TimeoutError("Downstream response queue stalled on end") from None
                elif kind == "error":
                    status = rec.get("status")
                    code = rec.get("code")
                    if not isinstance(status, int) or not isinstance(code, str):
                        raise ValueError("Invalid error frame")
                    if not ex.head_received:
                        ex.status = status
                        ex.headers = {"content-type": "application/json; charset=utf-8"}
                        ex.head_received = True
                        ex.head_event.set()
                        body = json.dumps({"error": {"code": code, "message": "Relay upstream failure"}}).encode("utf-8")
                        ex.resp_queue.put(("data", body), timeout=STALL_TIMEOUT_S)
                    ex.resp_queue.put(("end", None), timeout=STALL_TIMEOUT_S)
                else:
                    raise ValueError(f"Unsupported host->relay kind: {kind!r}")
        except (EOFError, ValueError, TimeoutError, json.JSONDecodeError, OSError):
            self.shutdown()

    def shutdown(self) -> None:
        if self.stopped.is_set():
            return
        self.stopped.set()
        with self.state_lock:
            ex = self.active
        if ex is not None:
            ex.head_event.set()
            try:
                ex.resp_queue.put_nowait(("abort", None))
            except queue.Full:
                pass
        if self.server is not None:
            threading.Thread(target=self.server.shutdown, daemon=True).start()


def _make_handler(runtime: RelayRuntime):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
            return

        def _reject(self, status: int, code: str, message: str) -> None:
            body = json.dumps({"error": {"code": code, "message": message}}).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)
            self.wfile.flush()

        def _handle_any(self) -> None:
            if runtime.stopped.is_set():
                self._reject(503, "RELAY_STOPPED", "Relay is shutting down")
                return

            with runtime.state_lock:
                if runtime.active is not None:
                    self._reject(503, "RELAY_BUSY", "Relay allows one exchange at a time")
                    return
                rid = runtime.next_request_id
                runtime.next_request_id += 1
                ex = _ActiveExchange(rid, self.connection)
                runtime.active = ex

            try:
                header_bytes = sum(len(k) + len(v) + 4 for k, v in self.headers.items())
                if header_bytes > MAX_HEADER_BYTES:
                    self._reject(431, "HEADERS_TOO_LARGE", "Headers exceed 16 KiB")
                    return

                clean_headers: dict[str, str] = {}
                for k, v in self.headers.items():
                    low = k.lower()
                    if low == "x-openagent-session":
                        continue
                    if low in ALLOWED_REQUEST_HEADERS and low not in clean_headers:
                        clean_headers[low] = v

                if not runtime.send_record({
                    "version": PROTOCOL_VERSION,
                    "kind": "open",
                    "requestId": rid,
                    "method": self.command,
                    "target": self.path,
                    "headers": clean_headers,
                }):
                    return

                content_len_raw = self.headers.get("Content-Length")
                remaining = int(content_len_raw) if content_len_raw and content_len_raw.isdigit() else 0
                while remaining > 0:
                    to_read = min(MAX_CHUNK_BYTES, remaining)
                    chunk = self.rfile.read(to_read)
                    if not chunk:
                        runtime.send_record({"version": PROTOCOL_VERSION, "kind": "cancel", "requestId": rid, "reason": "early_request_eof"})
                        return
                    remaining -= len(chunk)
                    if not runtime.send_record({
                        "version": PROTOCOL_VERSION,
                        "kind": "data",
                        "requestId": rid,
                        "chunkBase64": base64.b64encode(chunk).decode("ascii"),
                    }):
                        return

                if not runtime.send_record({"version": PROTOCOL_VERSION, "kind": "end", "requestId": rid}):
                    return

                # Monitor peer socket disconnect concurrently while waiting/streaming response
                def watch_disconnect() -> None:
                    sock = self.connection
                    while not ex.finished and not runtime.stopped.is_set():
                        try:
                            r, _, _ = select.select([sock], [], [], 0.05)
                            if r:
                                peek = sock.recv(1, getattr(sock, "MSG_PEEK", 2))
                                if peek == b"":
                                    ex.disconnected.set()
                                    with ex.lock:
                                        if not ex.cancel_sent and not ex.finished:
                                            ex.cancel_sent = True
                                            runtime.send_record({
                                                "version": PROTOCOL_VERSION,
                                                "kind": "cancel",
                                                "requestId": rid,
                                                "reason": "peer_disconnect",
                                            })
                                    return
                        except OSError:
                            ex.disconnected.set()
                            with ex.lock:
                                if not ex.cancel_sent and not ex.finished:
                                    ex.cancel_sent = True
                                    runtime.send_record({
                                        "version": PROTOCOL_VERSION,
                                        "kind": "cancel",
                                        "requestId": rid,
                                        "reason": "peer_disconnect",
                                    })
                            return

                watcher = threading.Thread(target=watch_disconnect, daemon=True)
                watcher.start()

                if not ex.head_event.wait(timeout=30.0) or runtime.stopped.is_set():
                    if not ex.finished:
                        self._reject(504, "RELAY_TIMEOUT", "Timed out waiting for bridge head")
                    return

                self.send_response(ex.status)
                for hk, hv in ex.headers.items():
                    self.send_header(hk, hv)
                is_sse = "text/event-stream" in ex.headers.get("content-type", "").lower()
                if is_sse:
                    self.send_header("Transfer-Encoding", "chunked")
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.flush()

                while not runtime.stopped.is_set() and not ex.disconnected.is_set():
                    try:
                        kind, payload = ex.resp_queue.get(timeout=0.1)
                    except queue.Empty:
                        continue
                    if kind == "data":
                        if is_sse:
                            chunk_hdr = f"{len(payload):x}\r\n".encode("ascii")
                            self.wfile.write(chunk_hdr + payload + b"\r\n")
                        else:
                            self.wfile.write(payload)
                        self.wfile.flush()
                    elif kind == "end":
                        if is_sse:
                            self.wfile.write(b"0\r\n\r\n")
                            self.wfile.flush()
                        break
                    elif kind == "abort":
                        break
            except (BrokenPipeError, ConnectionResetError, OSError):
                with ex.lock:
                    if not ex.cancel_sent:
                        ex.cancel_sent = True
                        runtime.send_record({
                            "version": PROTOCOL_VERSION,
                            "kind": "cancel",
                            "requestId": rid,
                            "reason": "peer_write_error",
                        })
            finally:
                ex.finished = True
                ex.disconnected.set()
                with runtime.state_lock:
                    if runtime.active is ex:
                        runtime.active = None
                self.close_connection = True

        def do_POST(self) -> None:
            self._handle_any()

        def do_GET(self) -> None:
            self._handle_any()

        def do_PUT(self) -> None:
            self._handle_any()

        def do_DELETE(self) -> None:
            self._handle_any()

    return Handler


class _LoopbackServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


def main() -> int:
    try:
        os.setpgrp()
    except PermissionError:
        pass

    runtime = RelayRuntime(sys.stdin.fileno(), sys.stdout.fileno())
    handler_cls = _make_handler(runtime)
    server = _LoopbackServer(("127.0.0.1", 0), handler_cls)
    runtime.server = server
    port = int(server.server_address[1])

    reader = threading.Thread(target=runtime.read_loop, name="relay-stdin-reader", daemon=True)
    reader.start()

    if not runtime.send_record({
        "version": PROTOCOL_VERSION,
        "kind": "ready",
        "port": port,
        "pid": os.getpid(),
        "processGroup": os.getpgrp(),
        "wslBootId": _wsl_boot_id(),
    }):
        server.server_close()
        return 1

    try:
        server.serve_forever(poll_interval=0.1)
    finally:
        runtime.shutdown()
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
