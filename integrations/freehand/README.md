# Freehand integration (OpenAgent Phase 1: dependency and locked environment)

Freehand is embedded as the Agent-mode harness via ACP. This folder records the
pinned, reproducible install and what the protocol handshake actually returns.

## Pinned facts

| Item | Value |
| --- | --- |
| Source | `third_party/freehand` (submodule, Microsoft FreeHand) |
| Commit | `67a968330f376e5b3791e2778caf27cd908c5781` |
| Package | `freehand-ai` 0.1.5 (PyPI name; command/import are `freehand`) |
| ACP `agentInfo` | `{"name": "freehand", "version": "0.1.5"}` |
| ACP `protocolVersion` | `1` |
| Python | CPython 3.12.16 (uv-managed); `requires-python >= 3.10` |
| uv | 0.13.15 |
| Runtime | WSL2 Ubuntu, venv `~/freehand-venv` |

## Reproducible install

The source checkout is reached from WSL at
`/mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand`.
Run from Git Bash on Windows; call Linux binaries by absolute path (an unquoted
`$PATH` expansion breaks the hop because the inherited Windows PATH has parentheses).

```sh
wsl -d Ubuntu -- bash -lc '~/.local/bin/uv venv --python 3.12 ~/freehand-venv'
wsl -d Ubuntu -- bash -lc '~/.local/bin/uv pip install --python ~/freehand-venv/bin/python -e "/mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand[dev]"'
```

`[dev]` brings `pytest` and `pyflakes` (declared in `pyproject.toml`). The
checkout ships its own `uv.lock`; this install respects it and does **not**
rewrite it (`uv.lock` is unchanged).

Verify:

```sh
wsl -d Ubuntu -- bash -lc '~/freehand-venv/bin/freehand --version'   # freehand 0.1.5
```

## ACP handshake (protocol only, no credentials)

```sh
wsl -d Ubuntu -- bash -lc 'printf "%s\n" "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":1,\"clientCapabilities\":{}}}" | ~/freehand-venv/bin/freehand acp'
```

Exact response:

```json
{"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1, "agentInfo": {"name": "freehand", "version": "0.1.5"}, "agentCapabilities": {"loadSession": true, "promptCapabilities": {"image": true, "embeddedContext": true}, "mcpCapabilities": {"http": true, "sse": false}}, "authMethods": []}}
```

`authMethods` is empty: no provider credentials were given and no agent
session was started.

## Tests

Offline suite, run with the venv Python against the checkout:

```sh
wsl -d Ubuntu -- bash -lc 'cd /mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand && ~/freehand-venv/bin/python -m pytest -q -p no:cacheprovider'
```

`--suite core` skips real-browser tests (they need Chrome/Chromium).

## Upgrade / patch policy

- Upgrade only by bumping the submodule pin (new commit), then re-running the
  install command above into a fresh `~/freehand-venv`.
- Re-apply OpenAgent patches after each bump; never a second ad-hoc install, and
  never edit the venv in place.
- Keep `uv.lock` as shipped unless a pin bump changes it upstream.

## Blockers

See the Phase 1 report. Known environment issue: the checkout lives on a
OneDrive-backed `/mnt/c` mount, so test runs are I/O-slow and timing-sensitive
tests can exceed their 15 s waits.
