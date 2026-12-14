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
# install the project (editable, dev extras) then pin every dependency to uv.lock exactly
wsl -d Ubuntu -- bash -lc '~/.local/bin/uv pip install --python ~/freehand-venv/bin/python -e "/mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand[dev]"'
wsl -d Ubuntu -- bash -lc '~/.local/bin/uv export --project "/mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand" --frozen --extra dev --format requirements-txt --no-emit-project > /root/freehand-locked-requirements.txt && ~/.local/bin/uv pip install --python ~/freehand-venv/bin/python -r /root/freehand-locked-requirements.txt'
```

`[dev]` brings `pytest` and `pyflakes` (declared in `pyproject.toml`). The
checkout ships its own `uv.lock`; this install respects it and does **not**
rewrite it (`uv.lock` is unchanged).

Verify:

```sh
wsl -d Ubuntu -- bash -lc '~/freehand-venv/bin/freehand --version'
```

Exact output: `freehand 0.1.5`

`freehand --help` usage (first line): `usage: freehand [-h] [--version] [-p TASK] [--json] [-c] [--resume [SESSION]] ...`
Subcommands: `login logout status models sessions trace skills mcp acp web stats doctor gc update check`.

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

Offline suite, run with the venv Python against the checkout (Linux git must come
first on PATH, see blockers):

```sh
wsl -d Ubuntu -- bash -lc 'cd /mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand && PATH=/usr/bin:/bin ~/freehand-venv/bin/python -m pytest -q -p no:cacheprovider'
```

Baseline result on this environment (with the PATH fix, lock-pinned venv):
`59 failed, 2186 passed, 459 skipped` (2704 collected). The 59 remaining
failures are environment artifacts, not Freehand bugs (see Blockers); all
`tests/test_acp.py` (18) pass. `--suite core` skips real-browser tests (they
need Chrome/Chromium).

## Upgrade / patch policy

- Upgrade only by bumping the submodule pin (new commit), then re-running the
  install command above into a fresh `~/freehand-venv`.
- Re-apply OpenAgent patches after each bump; never a second ad-hoc install, and
  never edit the venv in place.
- Keep `uv.lock` as shipped unless a pin bump changes it upstream.

## Blockers

Known environment issues, both outside Freehand's code:

1. The checkout lives on a OneDrive-backed `/mnt/c` mount, so runs are I/O-slow;
   timing-sensitive tests that wait 15 s can time out (`tests/test_acp.py:257`).
   The same test passes with a longer wait, and all ACP tests pass on rerun.
2. `/usr/local/bin/git` is a symlink to the Windows `git.exe`, which shadows the
   Linux git. Tests that spawn `git` fail until Linux git comes first on PATH:
   `PATH=/usr/bin:/bin ...`. This is a WSL PATH issue, not a Freehand bug.
3. The checkout has CRLF line endings (`core.autocrlf=true` on the Windows side),
   which breaks `run.sh` and prompt-text comparisons in `test_runtime.py`.
   A LF checkout (`git -c core.autocrlf=false checkout -- .` or a WSL clone) fixes it.
4. Nested-repo artifacts: the parent OpenAgent `package.json` (`"type": "module"`)
   makes node treat Freehand's `.js` test scripts as ESM (`test_web_sessions.py`,
   `test_web_storage.py`, `test_progress_updates.py`); desktop icon/terminal
   tests are platform-rendering differences.
