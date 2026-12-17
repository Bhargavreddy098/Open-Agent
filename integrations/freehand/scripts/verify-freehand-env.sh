#!/usr/bin/env bash
set -euo pipefail

# Reproducible WSL2 environment, lock, handshake, and offline ACP test verifier
# for pinned Microsoft Freehand (0.1.5, 67a968330f376e5b3791e2778caf27cd908c5781).

export PATH="/usr/bin:/bin:$HOME/.local/bin:$HOME/freehand-venv/bin"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
SUBMODULE_DIR="$REPO_ROOT/third_party/freehand"
EXPECTED_COMMIT="67a968330f376e5b3791e2778caf27cd908c5781"
EXPECTED_VERSION="freehand 0.1.5"
LOCK_FILE="$REPO_ROOT/integrations/freehand/requirements.lock.txt"
RUN_ACP_TESTS=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --run-acp-tests)
      RUN_ACP_TESTS=1
      shift
      ;;
    --lock-file)
      if [ "$#" -lt 2 ]; then
        echo "ERROR: --lock-file requires a path argument" >&2
        exit 2
      fi
      LOCK_FILE="$2"
      shift 2
      ;;
    *)
      echo "ERROR: Unknown option: $1" >&2
      exit 2
      ;;
  esac
done

fail() {
  echo "FAIL: $1" >&2
  exit 1
}

[ -d "$SUBMODULE_DIR" ] || fail "Missing submodule directory: $SUBMODULE_DIR"
[ -f "$SUBMODULE_DIR/LICENSE" ] || fail "Missing MIT LICENSE in $SUBMODULE_DIR"
[ -f "$SUBMODULE_DIR/THIRD_PARTY_NOTICES.md" ] || fail "Missing THIRD_PARTY_NOTICES.md in $SUBMODULE_DIR"
[ -f "$LOCK_FILE" ] || fail "Missing exported lockfile: $LOCK_FILE"

ACTUAL_COMMIT="$(git -C "$SUBMODULE_DIR" rev-parse HEAD)"
[ "$ACTUAL_COMMIT" = "$EXPECTED_COMMIT" ] || fail "Submodule HEAD mismatch: expected $EXPECTED_COMMIT, got $ACTUAL_COMMIT"

SUBMODULE_DIFF="$(git -c core.filemode=false -C "$SUBMODULE_DIR" diff --ignore-cr-at-eol --name-status)"
SUBMODULE_UNTRACKED="$(git -C "$SUBMODULE_DIR" ls-files --others --exclude-standard)"
[ -z "$SUBMODULE_DIFF" ] && [ -z "$SUBMODULE_UNTRACKED" ] || fail "Submodule working tree is dirty: ${SUBMODULE_DIFF}${SUBMODULE_UNTRACKED}"

PYTHON_BIN="$HOME/freehand-venv/bin/python"
FREEHAND_BIN="$HOME/freehand-venv/bin/freehand"
UV_BIN="$HOME/.local/bin/uv"

[ -x "$PYTHON_BIN" ] || fail "Missing WSL2 venv python: $PYTHON_BIN"
[ -x "$FREEHAND_BIN" ] || fail "Missing WSL2 freehand CLI: $FREEHAND_BIN"
[ -x "$UV_BIN" ] || fail "Missing uv binary: $UV_BIN"

"$PYTHON_BIN" -c 'import sys; assert sys.version_info >= (3, 10), sys.version' \
  || fail "Python version in $PYTHON_BIN must be >= 3.10"

ACTUAL_VERSION="$("$FREEHAND_BIN" --version)"
[ "$ACTUAL_VERSION" = "$EXPECTED_VERSION" ] || fail "Version mismatch: expected '$EXPECTED_VERSION', got '$ACTUAL_VERSION'"

TMP_EXPORT="$(mktemp)"
trap 'rm -f "$TMP_EXPORT"' EXIT

"$UV_BIN" export --project "$SUBMODULE_DIR" --frozen --extra dev --format requirements-txt --no-emit-project > "$TMP_EXPORT"
if ! diff -u <(tr -d '\r' < "$LOCK_FILE") <(tr -d '\r' < "$TMP_EXPORT"); then
  fail "Dependency lock drift detected between $LOCK_FILE and $SUBMODULE_DIR/uv.lock"
fi

# Confirm uv.lock itself remains clean after uv export --frozen
UV_LOCK_STATUS="$(git -c core.filemode=false -C "$SUBMODULE_DIR" diff --ignore-cr-at-eol --name-status -- uv.lock)"
[ -z "$UV_LOCK_STATUS" ] || fail "third_party/freehand/uv.lock was modified"

HANDSHAKE_REQ='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}'
HANDSHAKE_RES="$(printf '%s\n' "$HANDSHAKE_REQ" | "$FREEHAND_BIN" acp)"

"$PYTHON_BIN" - "$HANDSHAKE_RES" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
result = payload.get("result", {})
assert result.get("protocolVersion") == 1, f"Unexpected protocolVersion: {result}"
agent = result.get("agentInfo", {})
assert agent.get("name") == "freehand", f"Unexpected agentInfo.name: {agent}"
assert agent.get("version") == "0.1.5", f"Unexpected agentInfo.version: {agent}"
assert result.get("authMethods") == [], f"Expected empty authMethods, got: {result.get('authMethods')}"
print("ACP handshake OK:", json.dumps(result))
PY

if [ "$RUN_ACP_TESTS" -eq 1 ]; then
  echo "Running offline ACP protocol tests in $SUBMODULE_DIR (Linux PATH enforced)..."
  set +e
  TEST_OUT="$(cd "$SUBMODULE_DIR" && PATH="/usr/bin:/bin" "$PYTHON_BIN" -m pytest tests/test_acp.py -q -p no:cacheprovider 2>&1)"
  TEST_RC=$?
  set -e
  echo "$TEST_OUT"
  if [ "$TEST_RC" -ne 0 ]; then
    if echo "$TEST_OUT" | grep -qiE "timed out|timeout"; then
      echo "NOTE: /mnt/c OneDrive mount latency can trigger timing-sensitive timeouts (e.g., tests/test_acp.py:257)." >&2
    fi
    fail "tests/test_acp.py failed with exit code $TEST_RC"
  fi
fi

echo "Freehand WSL2 baseline verification PASSED."
