#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
FIXTURES_DIR="${FIXTURES_DIR:-$SCRIPT_DIR/fixtures}"
RUST_CLI="${RUST_CLI:-$REPO_ROOT/target/release/x1t-cli}"
PYTHON_CLI="${PYTHON_CLI:-$REPO_ROOT/sidecars/x1t-cli/x1t-cli}"
PYTHON_SCRIPT="${PYTHON_SCRIPT:-$REPO_ROOT/engine/x1t_cli.py}"
PYTHON_BIN="${PYTHON_BIN:-python3}"

if ! command -v "$PYTHON_BIN" >/dev/null 2>&1; then
  PYTHON_BIN="python"
fi

FFPROBE_BIN="${FFPROBE_BIN:-$(command -v ffprobe || true)}"
if [[ -z "$FFPROBE_BIN" ]]; then
  echo "error: ffprobe not found on PATH; set FFPROBE_BIN" >&2
  exit 1
fi

if [[ ! -x "$RUST_CLI" ]]; then
  echo "error: Rust release binary missing at $RUST_CLI" >&2
  exit 1
fi

SMALL_FIXTURE="$FIXTURES_DIR/small_720p_3s.mp4"
PAYLOAD_10MB="$FIXTURES_DIR/payload_10mb.bin"
if [[ ! -f "$SMALL_FIXTURE" || ! -f "$PAYLOAD_10MB" ]]; then
  echo "error: fixtures missing in $FIXTURES_DIR; run ./generate-fixtures.sh first" >&2
  exit 1
fi

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/x1t_parity_XXXXXX")"
SERVER_PID=""
cleanup() {
  if [[ -n "$SERVER_PID" ]]; then
    kill "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
  fi
  rm -rf "$TMP_ROOT"
}
trap cleanup EXIT

export XDG_CONFIG_HOME="$TMP_ROOT/config"
FPS_DIR="$XDG_CONFIG_HOME/FPSPatcherStudio"
mkdir -p "$FPS_DIR"

cat > "$FPS_DIR/job_history.json" <<EOF
[
  {
    "job_id": "11111111222233334444555566667777",
    "timestamp": "2026-11-25T12:00:00+07:00",
    "src": "$SMALL_FIXTURE",
    "output": "$TMP_ROOT/sample_out.mp4",
    "backup": null,
    "timescale": 60000,
    "strategy": "zilem-mobile",
    "platform_profile": "tiktok",
    "rolled_back": false
  }
]
EOF

run_py_cli() {
  if [[ -x "$PYTHON_CLI" ]]; then
    "$PYTHON_CLI" "$@"
  else
    "$PYTHON_BIN" "$PYTHON_SCRIPT" "$@"
  fi
}

PASS_COUNT=0
FAIL_COUNT=0

record_result() {
  local ok="$1"
  local label="$2"
  local detail="${3:-}"
  if [[ "$ok" -eq 1 ]]; then
    PASS_COUNT=$((PASS_COUNT + 1))
    echo "[PASS] $label"
  else
    FAIL_COUNT=$((FAIL_COUNT + 1))
    echo "[FAIL] $label${detail:+ :: $detail}" >&2
  fi
}

echo "=== Parity Gate (POSIX): Rust ($RUST_CLI) ==="

# 1. fps-settings get
PY_SET="$TMP_ROOT/py_settings.json"
RS_SET="$TMP_ROOT/rs_settings.json"
if run_py_cli fps-settings get >"$PY_SET" && "$RUST_CLI" fps-settings get >"$RS_SET"; then
  if "$PYTHON_BIN" -c '
import json, sys
a = json.load(open(sys.argv[1]))
b = json.load(open(sys.argv[2]))
assert a == b, f"diff: {set(a)^set(b)}"
' "$PY_SET" "$RS_SET" 2>/dev/null; then
    record_result 1 "fps-settings get"
  else
    record_result 0 "fps-settings get" "JSON mismatch"
  fi
else
  record_result 0 "fps-settings get" "non-zero exit"
fi

# 2. fps history --limit 20 --json
PY_HIST="$TMP_ROOT/py_hist.json"
RS_HIST="$TMP_ROOT/rs_hist.json"
if run_py_cli fps history --limit 20 --json >"$PY_HIST" && "$RUST_CLI" fps history --limit 20 --json >"$RS_HIST"; then
  if "$PYTHON_BIN" -c '
import json, sys
assert json.load(open(sys.argv[1])) == json.load(open(sys.argv[2]))
' "$PY_HIST" "$RS_HIST" 2>/dev/null; then
    record_result 1 "fps history --limit 20 --json"
  else
    record_result 0 "fps history --limit 20 --json" "JSON mismatch"
  fi
else
  record_result 0 "fps history --limit 20 --json" "non-zero exit"
fi

# 3. usage error (exit 2)
set +e
run_py_cli >/dev/null 2>&1; PY_RC=$?
"$RUST_CLI" >/dev/null 2>&1; RS_RC=$?
set -e
if [[ "$PY_RC" -eq 2 && "$RS_RC" -eq 2 ]]; then
  record_result 1 "usage error exit code 2"
else
  record_result 0 "usage error exit code 2" "python=$PY_RC rust=$RS_RC"
fi

# 4. invalid checker URL (non-zero)
set +e
run_py_cli checker "not-a-valid-url" --json >/dev/null 2>&1; PY_CHK=$?
"$RUST_CLI" checker "not-a-valid-url" --json >/dev/null 2>&1; RS_CHK=$?
set -e
if [[ "$PY_CHK" -ne 0 && "$RS_CHK" -ne 0 ]]; then
  record_result 1 "invalid checker URL non-zero"
else
  record_result 0 "invalid checker URL non-zero" "python=$PY_CHK rust=$RS_CHK"
fi

# 5. fps probe-and-score
PY_PS="$TMP_ROOT/py_ps.json"
RS_PS="$TMP_ROOT/rs_ps.json"
set +e
run_py_cli fps probe-and-score "$SMALL_FIXTURE" --profile tiktok --json >"$PY_PS" 2>/dev/null
PY_PS_RC=$?
if [[ "$PY_PS_RC" -ne 0 && -f "$PYTHON_SCRIPT" ]]; then
  "$PYTHON_BIN" "$PYTHON_SCRIPT" fps probe-and-score "$SMALL_FIXTURE" --profile tiktok --json >"$PY_PS" 2>/dev/null
  PY_PS_RC=$?
fi
"$RUST_CLI" fps probe-and-score "$SMALL_FIXTURE" --profile tiktok --json >"$RS_PS" 2>/dev/null
RS_PS_RC=$?
set -e
if [[ "$PY_PS_RC" -eq 0 && "$RS_PS_RC" -eq 0 ]] && "$PYTHON_BIN" -c '
import json, sys
p = json.load(open(sys.argv[1]))
r = json.load(open(sys.argv[2]))
assert p["probe"]["file"]["codec"] == r["probe"]["file"]["codec"]
assert p["probe"]["file"]["width"] == r["probe"]["file"]["width"]
assert p["probe"]["file"]["height"] == r["probe"]["file"]["height"]
assert abs(p["probe"]["file"]["fps"] - r["probe"]["file"]["fps"]) < 1e-3
assert p["score"]["score"] == r["score"]["score"]
assert p["score"]["status"] == r["score"]["status"]
assert [(c["id"], c["status"]) for c in p["score"]["checks"]] == [(c["id"], c["status"]) for c in r["score"]["checks"]]
' "$PY_PS" "$RS_PS" 2>/dev/null; then
  record_result 1 "fps probe-and-score --profile tiktok"
else
  record_result 0 "fps probe-and-score --profile tiktok" "py_rc=$PY_PS_RC rs_rc=$RS_PS_RC"
fi

# 6. fps patch across all 14 strategies
STRATEGIES=(
  zilem-mobile zilem-v3 zilem
  tiktok-ts-remux tiktok-ts-1080 tiktok-ts
  bxd-mobile bxd-pc bxd-hybrid bxd-clean bxd-experimental
  v4-forensic direct-atom ffmpeg-copy
)
for strat in "${STRATEGIES[@]}"; do
  PY_DIR="$TMP_ROOT/patch_py/$strat"
  RS_DIR="$TMP_ROOT/patch_rs/$strat"
  mkdir -p "$PY_DIR" "$RS_DIR"
  set +e
  PY_JSON="$(run_py_cli fps patch "$SMALL_FIXTURE" --strategy "$strat" --preset 60 --profile tiktok --output "$PY_DIR" --overwrite --json 2>/dev/null)"
  PY_P_RC=$?
  RS_JSON="$("$RUST_CLI" fps patch "$SMALL_FIXTURE" --strategy "$strat" --preset 60 --profile tiktok --output "$RS_DIR" --overwrite --json 2>/dev/null)"
  RS_P_RC=$?
  set -e
  if [[ "$PY_P_RC" -ne 0 || "$RS_P_RC" -ne 0 ]]; then
    record_result 0 "fps patch [$strat]" "py_rc=$PY_P_RC rs_rc=$RS_P_RC"
    continue
  fi
  PY_OUT="$("$PYTHON_BIN" -c 'import json,sys; print(json.loads(sys.argv[1])["files"][0]["output"])' "$PY_JSON")"
  RS_OUT="$("$PYTHON_BIN" -c 'import json,sys; print(json.loads(sys.argv[1])["files"][0]["output"])' "$RS_JSON")"
  if "$PYTHON_BIN" "$SCRIPT_DIR/validate_mp4.py" --ffprobe "$FFPROBE_BIN" --strategy "$strat" --python-out "$PY_OUT" --rust-out "$RS_OUT" >/dev/null 2>&1; then
    record_result 1 "fps patch [$strat] ffprobe + stco/co64 parity"
  else
    record_result 0 "fps patch [$strat] ffprobe + stco/co64 parity" "validator failed"
  fi
done

# 7. download against loopback HTTPS server
READY_FILE="$TMP_ROOT/loopback_ready.json"
"$PYTHON_BIN" "$SCRIPT_DIR/https_loopback.py" --root "$FIXTURES_DIR" --ready-file "$READY_FILE" &
SERVER_PID=$!
for _ in $(seq 1 100); do
  [[ -f "$READY_FILE" ]] && break
  sleep 0.1
done
if [[ ! -f "$READY_FILE" ]]; then
  record_result 0 "download loopback SHA-256 parity" "server did not start"
else
  URL_BASE="$("$PYTHON_BIN" -c 'import json,sys; print(json.load(open(sys.argv[1]))["url_base"])' "$READY_FILE")"
  CERT_PATH="$("$PYTHON_BIN" -c 'import json,sys; print(json.load(open(sys.argv[1]))["cert"])' "$READY_FILE")"
  export CURL_CA_BUNDLE="$CERT_PATH"
  export SSL_CERT_FILE="$CERT_PATH"
  PY_DL="$TMP_ROOT/py_10mb.bin"
  RS_DL="$TMP_ROOT/rs_10mb.bin"
  set +e
  run_py_cli download "$URL_BASE/payload_10mb.bin" "$PY_DL" >/dev/null 2>&1; PY_DL_RC=$?
  "$RUST_CLI" download "$URL_BASE/payload_10mb.bin" "$RS_DL" >/dev/null 2>&1; RS_DL_RC=$?
  set -e
  if [[ "$PY_DL_RC" -eq 0 && "$RS_DL_RC" -eq 0 ]] && "$PYTHON_BIN" -c '
import hashlib, sys
def h(p):
    x = hashlib.sha256()
    with open(p, "rb") as f:
        for c in iter(lambda: f.read(65536), b""): x.update(c)
    return x.hexdigest()
assert h(sys.argv[1]) == h(sys.argv[2]) == h(sys.argv[3])
' "$PAYLOAD_10MB" "$PY_DL" "$RS_DL" 2>/dev/null; then
    record_result 1 "download loopback SHA-256 parity"
  else
    record_result 0 "download loopback SHA-256 parity" "py_rc=$PY_DL_RC rs_rc=$RS_DL_RC"
  fi
fi

echo ""
echo "Parity Gate summary: $PASS_COUNT passed, $FAIL_COUNT failed."
[[ "$FAIL_COUNT" -eq 0 ]]
