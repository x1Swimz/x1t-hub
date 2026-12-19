"""HTTP, SSE, and statistical benchmark helper for x1t-ud vs backend-engine."""
from __future__ import annotations

import argparse
import http.client
import json
import math
import statistics
import sys
import threading
import time
import urllib.request
from typing import Any


def compute_stats(samples_ms: list[float]) -> dict[str, Any]:
    if not samples_ms:
        raise ValueError("Cannot compute stats for empty sample list")
    ordered = sorted(samples_ms)
    n = len(ordered)
    mean_v = statistics.fmean(ordered)
    med_v = statistics.median(ordered)
    std_v = statistics.stdev(ordered) if n > 1 else 0.0
    # Linear interpolation percentile for P95
    rank = 0.95 * (n - 1)
    lo = int(math.floor(rank))
    hi = int(math.ceil(rank))
    frac = rank - lo
    p95_v = ordered[lo] + (ordered[hi] - ordered[lo]) * frac
    return {
        "count": n,
        "min_ms": round(ordered[0], 4),
        "mean_ms": round(mean_v, 4),
        "median_ms": round(med_v, 4),
        "p95_ms": round(p95_v, 4),
        "stddev_ms": round(std_v, 4),
        "samples_ms": [round(x, 4) for x in samples_ms],
    }


def http_get_once(host: str, port: int, path: str, headers: dict[str, str] | None = None) -> None:
    conn = http.client.HTTPConnection(host, port, timeout=10)
    try:
        conn.request("GET", path, headers=headers or {})
        resp = conn.getresponse()
        body = resp.read()
        if resp.status >= 400:
            raise RuntimeError(f"GET {path} returned HTTP {resp.status}: {body[:200]!r}")
    finally:
        conn.close()


def sse_first_event_once(host: str, port: int, path: str, headers: dict[str, str] | None = None) -> float:
    t0 = time.perf_counter()
    conn = http.client.HTTPConnection(host, port, timeout=10)
    try:
        req_headers = {"Accept": "text/event-stream"}
        if headers:
            req_headers.update(headers)
        conn.request("GET", path, headers=req_headers)
        resp = conn.getresponse()
        if resp.status >= 400:
            raise RuntimeError(f"SSE {path} returned HTTP {resp.status}")
        while True:
            line = resp.readline()
            if not line:
                raise RuntimeError(f"SSE {path} closed before first event")
            if line.startswith(b"data:"):
                return (time.perf_counter() - t0) * 1000.0
    finally:
        conn.close()


def sse_fanout_once(
    host: str, port: int, path: str, clients: int, headers: dict[str, str] | None = None
) -> float:
    barrier = threading.Barrier(clients + 1)
    errors: list[Exception] = []
    lock = threading.Lock()

    def worker() -> None:
        conn = http.client.HTTPConnection(host, port, timeout=15)
        try:
            req_headers = {"Accept": "text/event-stream"}
            if headers:
                req_headers.update(headers)
            barrier.wait()
            conn.request("GET", path, headers=req_headers)
            resp = conn.getresponse()
            if resp.status >= 400:
                raise RuntimeError(f"SSE {path} HTTP {resp.status}")
            while True:
                line = resp.readline()
                if not line:
                    raise RuntimeError("SSE closed before first event")
                if line.startswith(b"data:"):
                    break
        except Exception as exc:
            with lock:
                errors.append(exc)
        finally:
            conn.close()

    threads = [threading.Thread(target=worker, daemon=True) for _ in range(clients)]
    for t in threads:
        t.start()
    barrier.wait()
    t0 = time.perf_counter()
    for t in threads:
        t.join()
    elapsed_ms = (time.perf_counter() - t0) * 1000.0
    if errors:
        raise RuntimeError(f"SSE fan-out error ({len(errors)}/{clients}): {errors[0]}")
    return elapsed_ms


def bench_loop(fn: Any, warmup: int, iterations: int) -> dict[str, Any]:
    for _ in range(warmup):
        fn()
    samples: list[float] = []
    for _ in range(iterations):
        t0 = time.perf_counter()
        res = fn()
        dt = (time.perf_counter() - t0) * 1000.0
        samples.append(res if isinstance(res, float) else dt)
    return compute_stats(samples)


def wait_health(url: str, timeout_s: float = 25.0) -> None:
    deadline = time.perf_counter() + timeout_s
    while time.perf_counter() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=1.0) as r:
                if r.status == 200:
                    return
        except Exception:
            time.sleep(0.05)
    raise TimeoutError(f"Timed out waiting for {url}")


def main() -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_wait = sub.add_parser("wait-health")
    p_wait.add_argument("--url", required=True)
    p_wait.add_argument("--timeout", type=float, default=25.0)

    p_http = sub.add_parser("bench-server")
    p_http.add_argument("--host", default="127.0.0.1")
    p_http.add_argument("--port", type=int, required=True)
    p_http.add_argument("--token", default="")
    p_http.add_argument("--warmup", type=int, default=3)
    p_http.add_argument("--iterations", type=int, default=15)
    p_http.add_argument("--fanout-clients", type=int, default=16)

    p_stats = sub.add_parser("stats")
    p_stats.add_argument("--samples-json", required=True)

    args = parser.parse_args()
    if args.cmd == "wait-health":
        wait_health(args.url, args.timeout)
        return 0
    if args.cmd == "stats":
        vals = json.loads(args.samples_json)
        print(json.dumps(compute_stats([float(v) for v in vals])))
        return 0
    if args.cmd == "bench-server":
        headers = {"X-App-Token": args.token} if args.token else {}
        out = {
            "health": bench_loop(
                lambda: http_get_once(args.host, args.port, "/health", headers),
                args.warmup,
                args.iterations,
            ),
            "settings": bench_loop(
                lambda: http_get_once(args.host, args.port, "/api/settings", headers),
                args.warmup,
                args.iterations,
            ),
            "sse_first_event": bench_loop(
                lambda: sse_first_event_once(args.host, args.port, "/api/queue/stream", headers),
                args.warmup,
                args.iterations,
            ),
            f"sse_fanout_{args.fanout_clients}": bench_loop(
                lambda: sse_fanout_once(
                    args.host, args.port, "/api/queue/stream", args.fanout_clients, headers
                ),
                args.warmup,
                args.iterations,
            ),
        }
        print(json.dumps(out))
        return 0
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
