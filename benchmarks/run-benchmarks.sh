#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
FIXTURES_DIR="${FIXTURES_DIR:-$SCRIPT_DIR/fixtures}"
RESULTS_PATH="${RESULTS_PATH:-$SCRIPT_DIR/results.json}"
RUST_CLI="${RUST_CLI:-$REPO_ROOT/target/release/x1t-cli}"
RUST_UD="${RUST_UD:-$REPO_ROOT/target/release/x1t-ud}"
PYTHON_CLI="${PYTHON_CLI:-$REPO_ROOT/sidecars/x1t-cli/x1t-cli}"
PYTHON_SCRIPT="${PYTHON_SCRIPT:-$REPO_ROOT/engine/x1t_cli.py}"
PYTHON_UD="${PYTHON_UD:-$REPO_ROOT/sidecars/ud-engine/backend-engine}"
WARMUP="${WARMUP:-3}"
ITERATIONS="${ITERATIONS:-15}"
SKIP_PARITY=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-parity) SKIP_PARITY=1; shift ;;
    --warmup) WARMUP="${2:-3}"; shift 2 ;;
    --iterations) ITERATIONS="${2:-15}"; shift 2 ;;
    *) echo "Usage: $0 [--skip-parity] [--warmup N] [--iterations N]" >&2; exit 2 ;;
  esac
done

PYTHON_BIN="${PYTHON_BIN:-python3}"
if ! command -v "$PYTHON_BIN" >/dev/null 2>&1; then
  PYTHON_BIN="python"
fi

if [[ "$SKIP_PARITY" -eq 0 ]]; then
  echo "=== Step 0: Enforcing Parity Gate ==="
  "$SCRIPT_DIR/parity-gate.sh"
fi

if [[ ! -x "$RUST_CLI" ]]; then
  echo "error: Rust release binary missing at $RUST_CLI" >&2
  exit 1
fi

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/x1t_bench_XXXXXX")"
LOOPBACK_PID=""
cleanup() {
  if [[ -n "$LOOPBACK_PID" ]]; then
    kill "$LOOPBACK_PID" 2>/dev/null || true
    wait "$LOOPBACK_PID" 2>/dev/null || true
  fi
  rm -rf "$TMP_ROOT"
}
trap cleanup EXIT

export XDG_CONFIG_HOME="$TMP_ROOT/config"
FPS_DIR="$XDG_CONFIG_HOME/FPSPatcherStudio"
mkdir -p "$FPS_DIR"

SMALL_MP4="$FIXTURES_DIR/small_720p_3s.mp4"
MEDIUM_MP4="$FIXTURES_DIR/medium_1080p_15s.mp4"
LARGE_MP4="$FIXTURES_DIR/large_1080p_45s.mp4"
PAYLOAD_10MB="$FIXTURES_DIR/payload_10mb.bin"

cat > "$FPS_DIR/job_history.json" <<EOF
[
  {
    "job_id": "11111111222233334444555566667777",
    "timestamp": "2026-11-25T12:00:00+07:00",
    "src": "$SMALL_MP4",
    "output": "$TMP_ROOT/sample_out.mp4",
    "backup": null,
    "timescale": 60000,
    "strategy": "zilem-mobile",
    "platform_profile": "tiktok",
    "rolled_back": false
  }
]
EOF

READY_FILE="$TMP_ROOT/bench_loopback.json"
"$PYTHON_BIN" "$SCRIPT_DIR/https_loopback.py" --root "$FIXTURES_DIR" --ready-file "$READY_FILE" &
LOOPBACK_PID=$!
for _ in $(seq 1 100); do
  [[ -f "$READY_FILE" ]] && break
  sleep 0.1
done

"$PYTHON_BIN" - "$SCRIPT_DIR" "$REPO_ROOT" "$FIXTURES_DIR" "$RESULTS_PATH" "$RUST_CLI" "$RUST_UD" "$PYTHON_CLI" "$PYTHON_SCRIPT" "$PYTHON_UD" "$READY_FILE" "$TMP_ROOT" "$WARMUP" "$ITERATIONS" <<'PYEOF'
import json
import os
import platform
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, sys.argv[1])
from bench_http_sse import bench_loop, compute_stats, http_get_once, sse_fanout_once, sse_first_event_once, wait_health

script_dir = Path(sys.argv[1])
repo_root = Path(sys.argv[2])
fixtures_dir = Path(sys.argv[3])
results_path = Path(sys.argv[4])
rust_cli = Path(sys.argv[5])
rust_ud = Path(sys.argv[6])
py_cli_bin = Path(sys.argv[7])
py_cli_script = Path(sys.argv[8])
py_ud_bin = Path(sys.argv[9])
ready_file = Path(sys.argv[10])
tmp_root = Path(sys.argv[11])
warmup = int(sys.argv[12])
iterations = int(sys.argv[13])

py_cmd = [str(py_cli_bin)] if py_cli_bin.exists() else [sys.executable, str(py_cli_script)]

def dir_size(p: Path) -> int:
    if not p.exists():
        return 0
    if p.is_file():
        return p.stat().st_size
    return sum(f.stat().st_size for f in p.rglob("*") if f.is_file())

import re

def parse_time_metrics(stderr: str) -> tuple[float | None, float | None]:
    rss_mb = None
    cpu_s = None
    m_rss = re.search(r"Maximum resident set size \(kbytes\):\s*(\d+)", stderr)
    if m_rss:
        rss_mb = round(int(m_rss.group(1)) / 1024.0, 3)
    else:
        m_mac = re.search(r"(\d+)\s+maximum resident set size", stderr)
        if m_mac:
            rss_mb = round(int(m_mac.group(1)) / (1024.0 * 1024.0), 3)
    m_u = re.search(r"User time \(seconds\):\s*([0-9.]+)", stderr)
    m_s = re.search(r"System time \(seconds\):\s*([0-9.]+)", stderr)
    if m_u and m_s:
        cpu_s = round(float(m_u.group(1)) + float(m_s.group(1)), 4)
    return rss_mb, cpu_s

def run_timed(cmd: list[str], allowed=(0,), env=None) -> dict:
    time_bin = "/usr/bin/time" if os.path.exists("/usr/bin/time") else None
    t0 = time.perf_counter()
    if time_bin:
        flag = "-l" if sys.platform == "darwin" else "-v"
        proc = subprocess.run([time_bin, flag, *cmd], capture_output=True, text=True, env=env)
    else:
        proc = subprocess.run(cmd, capture_output=True, text=True, env=env)
    dt_ms = (time.perf_counter() - t0) * 1000.0
    if proc.returncode not in allowed:
        raise RuntimeError(f"Command {cmd} failed rc={proc.returncode}: {proc.stderr.strip()}")
    rss_mb, cpu_s = parse_time_metrics(proc.stderr)
    return {"elapsed_ms": dt_ms, "rss_mb": rss_mb, "cpu_s": cpu_s}

def measure(label: str, cmd: list[str], allowed=(0,), env=None) -> dict:
    print(f"[bench] {label} ({warmup} warmup + {iterations} timed)...")
    for _ in range(warmup):
        run_timed(cmd, allowed=allowed, env=env)
    samples = []
    rss_vals = []
    cpu_vals = []
    for _ in range(iterations):
        r = run_timed(cmd, allowed=allowed, env=env)
        samples.append(r["elapsed_ms"])
        if r["rss_mb"] is not None:
            rss_vals.append(r["rss_mb"])
        if r["cpu_s"] is not None:
            cpu_vals.append(r["cpu_s"])
    stats = compute_stats(samples)
    if rss_vals:
        stats["peak_working_set_mb"] = max(rss_vals)
    if cpu_vals:
        stats["mean_cpu_seconds"] = round(sum(cpu_vals) / len(cpu_vals), 4)
    return stats

small_mp4 = str(fixtures_dir / "small_720p_3s.mp4")
medium_mp4 = str(fixtures_dir / "medium_1080p_15s.mp4")
large_mp4 = str(fixtures_dir / "large_1080p_45s.mp4")

cold_start = {
    "fps_settings_get": {
        "python": measure("cold-start fps-settings get (Python)", py_cmd + ["fps-settings", "get"]),
        "rust": measure("cold-start fps-settings get (Rust)", [str(rust_cli), "fps-settings", "get"]),
    },
    "fps_history": {
        "python": measure("cold-start fps history (Python)", py_cmd + ["fps", "history", "--limit", "20", "--json"]),
        "rust": measure("cold-start fps history (Rust)", [str(rust_cli), "fps", "history", "--limit", "20", "--json"]),
    },
    "usage_error": {
        "python": measure("cold-start usage error (Python)", py_cmd, allowed=(2,)),
        "rust": measure("cold-start usage error (Rust)", [str(rust_cli)], allowed=(2,)),
    },
}

cpu_bound = {}
for fx_name, fx_path in [("small", small_mp4), ("medium", medium_mp4), ("large", large_mp4)]:
    fx_res = {}
    for strat in ("zilem-mobile", "bxd-clean", "direct-atom"):
        py_out = tmp_root / f"py_{fx_name}_{strat}"
        rs_out = tmp_root / f"rs_{fx_name}_{strat}"
        py_out.mkdir(parents=True, exist_ok=True)
        rs_out.mkdir(parents=True, exist_ok=True)
        fx_res[strat] = {
            "python": measure(f"patch {fx_name} [{strat}] (Python)", py_cmd + ["fps", "patch", fx_path, "--strategy", strat, "--preset", "60", "--profile", "tiktok", "--output", str(py_out), "--overwrite", "--json"]),
            "rust": measure(f"patch {fx_name} [{strat}] (Rust)", [str(rust_cli), "fps", "patch", fx_path, "--strategy", strat, "--preset", "60", "--profile", "tiktok", "--output", str(rs_out), "--overwrite", "--json"]),
        }
    fx_res["probe_and_score"] = {
        "python": measure(f"probe-and-score {fx_name} (Python)", py_cmd + ["fps", "probe-and-score", fx_path, "--profile", "tiktok", "--json"]),
        "rust": measure(f"probe-and-score {fx_name} (Rust)", [str(rust_cli), "fps", "probe-and-score", fx_path, "--profile", "tiktok", "--json"]),
    }
    cpu_bound[fx_name] = fx_res

srv_info = json.loads(ready_file.read_text())
dl_env = os.environ.copy()
dl_env["CURL_CA_BUNDLE"] = srv_info["cert"]
dl_env["SSL_CERT_FILE"] = srv_info["cert"]
dl_url = f"{srv_info['url_base']}/payload_10mb.bin"
cdn_10mb = {
    "python": measure("10MB loopback download (Python)", py_cmd + ["download", dl_url, str(tmp_root / "dl_py.bin")], env=dl_env),
    "rust": measure("10MB loopback download (Rust)", [str(rust_cli), "download", dl_url, str(tmp_root / "dl_rs.bin")], env=dl_env),
}

def bench_ud_bin(name: str, exe: Path) -> dict:
    if not exe.exists():
        return {"status": "binary_not_found", "expected_path": str(exe)}
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    token = "bench-token-123"
    env = os.environ.copy()
    env["APP_SESSION_TOKEN"] = token
    env["BACKEND_PORT"] = str(port)
    env["PORT"] = str(port)
    env["TMP_DIR"] = str(tmp_root / f"ud_{name}")
    env["UD_HISTORY_FILE"] = str(tmp_root / f"ud_{name}" / "ud_history.json")
    os.makedirs(env["TMP_DIR"], exist_ok=True)
    t0 = time.perf_counter()
    proc = subprocess.Popen([str(exe), "--port", str(port)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_health(f"http://127.0.0.1:{port}/health", timeout_s=25.0)
        startup_ms = round((time.perf_counter() - t0) * 1000.0, 3)
        headers = {"X-App-Token": token}
        return {
            "startup_to_health_ms": startup_ms,
            "endpoints": {
                "health": bench_loop(lambda: http_get_once("127.0.0.1", port, "/health", headers), warmup, iterations),
                "settings": bench_loop(lambda: http_get_once("127.0.0.1", port, "/api/settings", headers), warmup, iterations),
                "sse_first_event": bench_loop(lambda: sse_first_event_once("127.0.0.1", port, "/api/queue/stream", headers), warmup, iterations),
                "sse_fanout_16": bench_loop(lambda: sse_fanout_once("127.0.0.1", port, "/api/queue/stream", 16, headers), warmup, iterations),
            },
        }
    finally:
        proc.terminate()
        proc.wait(timeout=5)

ud_server = {
    "python": bench_ud_bin("python_ud", py_ud_bin),
    "rust": bench_ud_bin("rust_ud", rust_ud),
}

criterion_in_process = {}
if shutil.which("cargo"):
    print("[bench] Running Criterion in-process mp4_bench...")
    cproc = subprocess.run(
        ["cargo", "bench", "-p", "x1t-fps", "--bench", "mp4_bench", "--", "--warm-up-time", "1", "--measurement-time", "2"],
        cwd=str(repo_root),
        capture_output=True,
    )
    crit_dir = repo_root / "target" / "criterion"
    if cproc.returncode == 0 and crit_dir.is_dir():
        for est_file in sorted(crit_dir.rglob("new/estimates.json")):
            rel = str(est_file.relative_to(crit_dir)).replace("/new/estimates.json", "")
            est = json.loads(est_file.read_text())
            criterion_in_process[rel] = {
                "mean_ms": round(est["mean"]["point_estimate"] / 1e6, 6),
                "median_ms": round(est["median"]["point_estimate"] / 1e6, 6),
                "stddev_ms": round(est["std_dev"]["point_estimate"] / 1e6, 6),
            }

rust_in_process_ipc = None
ipc_bench_bin = repo_root / "src-tauri" / "target" / "release" / "ipc_bench"
if ipc_bench_bin.is_file():
    print(f"[bench] Running Tauri in-process ipc_bench ({warmup} warmup + {iterations} timed)...")
    iproc = subprocess.run(
        [str(ipc_bench_bin), "--warmup", str(warmup), "--iterations", str(iterations), "--probe", small_mp4],
        capture_output=True,
        text=True,
    )
    if iproc.returncode == 0:
        rust_in_process_ipc = json.loads(iproc.stdout)

tauri_ipc = {
    "subprocess_bridge_fps_settings_get": cold_start["fps_settings_get"]["python"],
    "subprocess_bridge_probe_small": cpu_bound["small"]["probe_and_score"]["python"],
    "rust_in_process_tauri_ipc": rust_in_process_ipc,
    "rust_cli_release_fps_settings_get": cold_start["fps_settings_get"]["rust"],
    "rust_cli_release_probe_small": cpu_bound["small"]["probe_and_score"]["rust"],
    "rust_in_process_criterion_ms": criterion_in_process,
}

results = {
    "metadata": {
        "timestamp_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "os": platform.platform(),
        "arch": platform.machine(),
        "warmup_runs": warmup,
        "iterations": iterations,
    },
    "cold_start_cli": cold_start,
    "cpu_bound": cpu_bound,
    "async_io_sse": {"ud_server": ud_server, "cdn_10mb": cdn_10mb},
    "tauri_ipc": tauri_ipc,
    "heavy_workload_profile": {
        "zilem_mobile_large_python": cpu_bound["large"]["zilem-mobile"]["python"],
        "zilem_mobile_large_rust": cpu_bound["large"]["zilem-mobile"]["rust"],
    },
    "disk_footprint": {
        "python_sidecar_x1t_cli_bytes": dir_size(py_cli_bin.parent),
        "python_sidecar_ud_bytes": dir_size(py_ud_bin.parent),
        "rust_x1t_cli_release_bytes": dir_size(rust_cli),
        "rust_x1t_ud_release_bytes": dir_size(rust_ud),
    },
}
results_path.write_text(json.dumps(results, indent=2), encoding="utf-8")
print(f"Benchmark results written to {results_path}")
PYEOF
