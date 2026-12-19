# X1T Hub: Python vs. Rust Edition Benchmark Report

All Rust measurements ran against `--release` binaries after `benchmarks/parity-gate.ps1` passed **20/20** behavioral and binary-container parity checks. Raw sample arrays and statistics are stored in [results.json](benchmarks/results.json).

---

## 1. Environment & Build Metadata

| Property | Value |
| :--- | :--- |
| **OS** | Microsoft Windows NT 10.0.26100.0 (Windows 11 x64) |
| **CPU** | 13th Gen Intel Core i5-13500 (14 cores / 20 logical processors) |
| **RAM** | 31.7 GB |
| **Rust Toolchain** | `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, `cargo 1.99.1 (5f94df478 2026-08-27)` |
| **Cargo Release Profile** | Workspace: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = true`; `src-tauri`: `opt-level = "s"`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"` |
| **Python Reference** | `sidecars/x1t-cli/x1t-cli.exe` & `sidecars/ud-engine/backend-engine.exe` (PyInstaller 6 + Python 3.11.18); `.venv` Python 3.11.18 for `engine/x1t_cli.py` `probe-and-score` |
| **Protocol** | **3 warmup runs + 15 timed iterations** per scenario |

> [!NOTE]
> The prebuilt `sidecars/x1t-cli/x1t-cli.exe` predates the `probe-and-score` subcommand added in `engine/x1t_cli.py`, so `probe-and-score` Python timings and parity checks use `e:\Project\fps-patcher-studio\.venv\Scripts\python.exe e:\Project\x1t-hub\engine\x1t_cli.py`. All other CLI scenarios benchmark the shipped PyInstaller `x1t-cli.exe` directly.

---

## 2. One-Line Reproduction Commands

### Windows (PowerShell)

```powershell
# 1. Build release artifacts
cargo build --workspace --release; cargo build --manifest-path src-tauri/Cargo.toml --release

# 2. Generate synthetic H.264/AAC MP4 + 10 MB HTTP fixtures
powershell -NoProfile -ExecutionPolicy Bypass -File .\benchmarks\generate-fixtures.ps1

# 3. Verify 100% parity (20/20 checks: CLI, probe-and-score, all 14 patch strategies, loopback HTTPS download)
powershell -NoProfile -ExecutionPolicy Bypass -File .\benchmarks\parity-gate.ps1

# 4. Run full benchmark suite (3 warmups + 15 iterations -> benchmarks/results.json)
powershell -NoProfile -ExecutionPolicy Bypass -File .\benchmarks\run-benchmarks.ps1

# 5. Run Criterion hot-path micro-benchmarks + in-process Tauri IPC benchmark
cargo bench -p x1t-fps --bench mp4_bench
cargo run --release --manifest-path src-tauri/Cargo.toml --bin ipc_bench
```

### POSIX (Linux / macOS)

```sh
cargo build --workspace --release && ./benchmarks/generate-fixtures.sh && ./benchmarks/parity-gate.sh && ./benchmarks/run-benchmarks.sh
```

---

## 3. Side-by-Side Benchmark Summary

### A. Cold-Start CLI Invocation (`x1t-cli`)

| Scenario | Python Med (Min / Mean / P95 / StdDev) | Rust `--release` Med (Min / Mean / P95 / StdDev) | Speedup (Median) |
| :--- | :--- | :--- | :--- |
| `fps-settings get` | **123.42 ms** (121.31 / 126.36 / 139.40 / 6.20) | **30.02 ms** (29.06 / 30.02 / 30.57 / 0.45) | **4.11x** (-75.7%) |
| `fps history --limit 20 --json` | **155.50 ms** (142.36 / 155.19 / 166.90 / 6.54) | **30.45 ms** (29.64 / 30.51 / 31.87 / 0.72) | **5.11x** (-80.4%) |
| Usage error (exit `2`) | **93.68 ms** (90.31 / 98.51 / 119.15 / 10.64) | **30.32 ms** (28.26 / 30.25 / 31.73 / 1.02) | **3.09x** (-67.6%) |

### B. CPU-Bound Core Processing (Synthetic H.264 + AAC 48 kHz Fixtures)

Fixtures: **Small** (`small_720p_3s.mp4`, 1.52 MB), **Medium** (`medium_1080p_15s.mp4`, 15.51 MB), **Large** (`large_1080p_45s.mp4`, 46.7 MB).

| Fixture & Operation | Python Med (Mean / P95 / StdDev) | Rust `--release` Med (Mean / P95 / StdDev) | Speedup (Median) |
| :--- | :--- | :--- | :--- |
| Small `zilem-mobile` | **431.65 ms** (427.14 / 440.99 / 12.26) | **218.67 ms** (230.48 / 265.24 / 23.54) | **1.97x** (-49.3%) |
| Small `bxd-clean` | **340.17 ms** (339.07 / 363.74 / 14.31) | **196.95 ms** (202.39 / 217.97 / 11.57) | **1.73x** (-42.1%) |
| Small `direct-atom` | **336.12 ms** (335.38 / 348.75 / 8.85) | **188.44 ms** (193.29 / 203.93 / 7.94) | **1.78x** (-43.9%) |
| Small `probe-and-score` | **341.07 ms** (338.81 / 349.57 / 8.82) | **153.83 ms** (149.71 / 160.16 / 11.05) | **2.22x** (-54.9%) |
| Medium `zilem-mobile` | **528.50 ms** (528.49 / 553.81 / 15.58) | **249.47 ms** (252.01 / 266.04 / 6.26) | **2.12x** (-52.8%) |
| Medium `bxd-clean` | **453.14 ms** (454.41 / 469.50 / 11.13) | **248.02 ms** (248.83 / 269.21 / 13.01) | **1.83x** (-45.3%) |
| Medium `direct-atom` | **435.10 ms** (431.16 / 441.06 / 9.02) | **242.98 ms** (240.33 / 259.04 / 15.60) | **1.79x** (-44.2%) |
| Medium `probe-and-score` | **327.13 ms** (327.67 / 343.11 / 12.77) | **140.05 ms** (143.59 / 155.17 / 7.40) | **2.34x** (-57.2%) |
| Large `zilem-mobile` | **764.40 ms** (762.31 / 781.52 / 13.44) | **289.47 ms** (293.30 / 324.82 / 23.08) | **2.64x** (-62.1%) |
| Large `bxd-clean` | **812.20 ms** (814.37 / 830.04 / 11.40) | **343.16 ms** (345.10 / 358.20 / 12.65) | **2.37x** (-57.7%) |
| Large `direct-atom` | **749.51 ms** (752.17 / 769.01 / 11.53) | **334.60 ms** (332.33 / 356.47 / 14.70) | **2.24x** (-55.4%) |
| Large `probe-and-score` | **325.68 ms** (329.48 / 362.06 / 19.65) | **140.81 ms** (144.83 / 160.99 / 10.61) | **2.31x** (-56.8%) |

### C. Async I/O, HTTP Control Plane & SSE Streaming (`ud-engine` vs. `x1t-ud`)

| Scenario | Python (`backend-engine.exe`) | Rust `--release` (`x1t-ud.exe` / `x1t-cli.exe`) | Improvement |
| :--- | :--- | :--- | :--- |
| Server startup to `/health` | **689.26 ms** | **171.36 ms** | **4.02x** (-75.1%) |
| `GET /health` median (P95) | **0.83 ms** (5.36 ms) | **0.30 ms** (6.57 ms) | **2.82x** (-64.5%) |
| `GET /api/settings` median (P95) | **0.76 ms** (16.03 ms) | **0.28 ms** (0.31 ms) | **2.75x** (-63.6%) |
| SSE `/api/queue/stream` first event median (P95) | **1.43 ms** (17.10 ms) | **0.28 ms** (5.42 ms) | **5.15x** (-80.6%) |
| SSE 16-client fan-out median (P95) | **45.98 ms** (60.72 ms) | **3.31 ms** (7.80 ms) | **13.90x** (-92.8%) |
| 10 MB loopback HTTPS `download` median (P95) | **200.69 ms** (222.50 ms) | **61.51 ms** (75.26 ms) | **3.26x** (-69.4%) |

### D. Tauri IPC Round-Trip Latency

Original Tauri commands spawn `x1t-cli.exe` per invoke; the Rust edition executes `x1t-fps` / `x1t-checker` / `x1t-ud` directly in-process (`ipc_bench` in `src-tauri`).

| Command / Operation | Original Subprocess Bridge (Med / P95) | Rust In-Process IPC (Med / P95) | Improvement |
| :--- | :--- | :--- | :--- |
| `fps_get_settings` | **124.15 ms** (140.69 ms) | **0.078 ms** (0.093 ms) | **1,591.7x** (-99.9%) |
| `fps_history` (20 limit) | **155.50 ms** (166.90 ms) | **0.617 ms** (0.843 ms) | **252.0x** (-99.6%) |
| `fps_probe` (`small_720p_3s.mp4`) | **326.96 ms** (344.16 ms) | **102.13 ms** (118.79 ms) | **3.20x** (-68.8%) |
| `ud_bridge` state read | — | **< 0.001 ms** (0.000 ms) | In-memory lock |

### E. Criterion Hot-Path Micro-Benchmarks (`crates/x1t-fps/benches/mp4_bench.rs`)

| Benchmark | Mean | Median | StdDev |
| :--- | :--- | :--- | :--- |
| `mp4_atoms/parse_raw_atoms/3s_180` | 83 ns | 71 ns | 32 ns |
| `mp4_atoms/parse_raw_atoms/15s_900` | 322 ns | 310 ns | 43 ns |
| `mp4_atoms/parse_raw_atoms/45s_2700` | 1.15 µs | 1.12 µs | 0.17 µs |
| `mp4_atoms/scale_deltas_compress/45s_2700` | 666.3 µs | 645.8 µs | 71.7 µs |
| `mp4_atoms/shift_moov_offsets/45s_2700` | 5.19 µs | 4.96 µs | 0.73 µs |
| `probe_direct_small_720p` | 90.1 µs | 87.3 µs | 15.2 µs |
| `evaluate_readiness_tiktok` | 8.33 µs | 8.15 µs | 1.01 µs |
| `direct_atom_small_720p` | 4.79 ms | 4.54 ms | 1.02 ms |
| `bxd_clean_small_720p` | 14.33 ms | 14.21 ms | 0.76 ms |

### F. Memory, CPU & Deployable Disk Footprint

| Metric | Python | Rust `--release` | Improvement |
| :--- | :--- | :--- | :--- |
| CLI Cold-Start Peak RAM (`fps-settings get`) | **24.54 MB** | **3.07 MB** | **8.00x** (-87.5%) |
| Heavy Patch Peak RAM (`zilem-mobile`, 46.7 MB MP4) | **120.81 MB** | **8.59 MB** | **14.06x** (-92.9%) |
| Heavy Patch Mean CPU Time (`zilem-mobile`, 46.7 MB MP4) | **0.504 s** | **0.087 s** | **5.83x** (-82.8%) |
| Heavy Patch Peak RAM (`bxd-clean`, 46.7 MB MP4) | **137.55 MB** | **101.43 MB** | **1.36x** (-26.3%) |
| UD Server Idle RAM / Peak RAM under load | **69.18 MB** / **81.66 MB** | **6.95 MB** / **10.04 MB** | **9.96x** / **8.14x** |
| UD Server Idle + Benchmark CPU Time | **0.547 s** idle / **1.469 s** load | **0.000 s** idle / **0.016 s** load | **~94x** lower CPU |
| Bundled Sidecar Footprint (`x1t-cli` + `ud-engine`) | **101.0 MB** (45.98 + 55.03 MB) | **11.9 MB** (`x1t-cli.exe` 7.54 MB + `x1t-ud.exe` 4.36 MB) | **8.49x** (-88.2%) |
| Desktop Tauri Binary (`x1t-hub.exe` integrated) | Requires external 101.0 MB sidecars | **20.02 MB** (`20,993,024 B`, all backends built-in) | Self-contained |
| **Installer & Packaging Footprint (NSIS `x64-setup.exe`)** | **92.93 MiB** (`97,439,020 B`, `release/X1T Hub_1.0.6_x64-setup.exe`) | **60.72 MiB** (`63,673,073 B`, `src-tauri/target/release/bundle/nsis/X1T Hub_1.0.6_x64-setup.exe`) | **34.7% smaller** (-32.21 MiB; still bundles shared `ffmpeg.exe`/`ffprobe.exe` + `x1t-overlay.exe`) |

---

## 4. Live TikTok Checker Smoke Test

Tested against `https://www.tiktok.com/@lucasvisual/photo/7508048429776407830 --json`:
- **Rust `x1t-cli.exe` (`reqwest` + `rustls`):** Exited `0`, returned complete `CheckerResult` JSON (`views: 6512394`, `likes: 1234802`, `region: "GB"`, `region_flag: "🇬🇧"`, `health: { score: 85, grade: "good", issues: ["no_hevc"] }`).
- **Python `x1t-cli.exe` (`curl_cffi` chrome136):** Exited `0`, returned identical values and JSON schema (only `fetched_at` timestamp differed).
- **TLS / WAF Observation:** No JA3/JA4 or WAF block occurred on this run. The `HttpTransport` trait in `crates/x1t-checker/src/transport.rs` keeps the TLS backend swappable if stricter IP/TLS fingerprinting is encountered later.

---

## 5. Engineering Analysis & Next Optimization Targets

1. **Where Rust Delivered the Biggest Gains:**
   - **Tauri IPC & CLI Control Paths (250x–1,590x in-process, 3x–5x CLI):** Eliminating PyInstaller bundle extraction/Python interpreter boot and moving `fps_get_settings`, `fps_history`, `fps_probe`, and `ud_bridge` in-process turned ~124–155 ms IPC calls into sub-millisecond memory/JSON operations.
   - **Concurrency & Memory Footprint (8x–14x RAM reduction, 13.9x SSE fan-out):** Axum + Tokio broadcast channels serve 16 concurrent SSE clients in 3.31 ms using 6.95 MB idle RAM vs. Uvicorn/FastAPI's 45.98 ms and 69.18 MB. `zilem-mobile` streaming I/O kept Rust peak RAM at 8.59 MB on a 46.7 MB video (vs. 120.81 MB in Python).
   - **Packaging Size (-88.2%):** Stripped `x1t-cli.exe` + `x1t-ud.exe` total 11.9 MB vs. 101.0 MB of PyInstaller directories, and the integrated `x1t-hub.exe` embeds everything in 20.0 MB.

2. **Remaining Bottlenecks (Why `fps patch` / `fps probe` Speedups Are 1.8x–2.6x Instead of 50x):**
   - **External `ffprobe.exe` Subprocess Spawns:** Both `probe_and_score` (~102–141 ms) and `patch()` (which runs `ffprobe` before and after patching when `verify_after = true`) spend ~90–120 ms per file spawning `ffprobe.exe`. Criterion proves the pure-Rust MP4 direct prober takes **87 µs** and `direct-atom` / `bxd-clean` atom transforms take **4.5–14.2 ms** in-memory.
   - **Full-File Copy Buffers in `bxd-clean` / `direct-atom`:** On the 46.7 MB fixture, `bxd-clean` and `direct-atom` peak around ~101 MB RAM because the MP4 buffer is read/assembled in memory rather than streaming `mdat` or using memory-mapped I/O.

3. **Concrete Next Optimization Targets:**
   - **Bypass `ffprobe.exe` on Standard MP4/MOV Verification:** Use `x1t_fps::prober::probe_direct` (already 87 µs) for post-patch timescale/atom verification instead of spawning `ffprobe.exe` a second time, cutting `fps patch` latency by another ~100 ms per file.
   - **Streaming `mdat` / `memmap2` Atom Rewriting:** Stream `mdat` chunk-by-chunk (like `zilem-mobile`) or map read-only input with `memmap2` in `bxd-*` and `direct-atom` to drop peak RAM from ~2x file size down to `< 10 MB`.
   - **`lto = "fat"` for Shipping Builds:** Switch `[profile.release]` from `lto = "thin"` to `lto = "fat"` for final release packaging.

---

## 6. v1.1 Optimization Results (Post-Consolidation)

All three targets above are implemented and verified against `benchmarks/parity-gate.ps1` (**20/20 pass**) and `cargo test --workspace` (**52/52 pass**).

| Metric | Baseline (Pre-Opt Rust) | v1.1 Optimized | Exit Target |
| :--- | :--- | :--- | :--- |
| `fps patch` 15s 1080p in-process (`bxd-clean` / `direct-atom` / `zilem-mobile`) | ~243–249 ms CLI | **40 ms / 40 ms / 30 ms** (`61.02–76.05 ms` CLI w/ ~30 ms process boot) | < 50 ms |
| `fps probe-and-score` 15s 1080p CLI | **140.05 ms** | **30.32 ms** | — |
| `ipc_bench` `fps_probe` (`small_720p_3s.mp4`) | **102.13 ms** | **0.177 ms** (P95 `0.299 ms`, 577x faster) | — |
| Peak RAM `bxd-clean` (46.7 MiB MP4) | **101.43 MB** | **7.60 MB** (-92.5%) | < 15 MB |
| Peak RAM `direct-atom` (46.7 MiB MP4) | ~101 MB | **7.10 MB** | < 15 MB |
| Peak RAM `zilem-mobile` (46.7 MiB MP4) | **8.59 MB** | **7.32 MB** | < 15 MB |
| `x1t-hub.exe` binary size | **20.02 MB** (`20,993,024 B`) | **8.18 MiB** (`8,581,120 B`) | — |
| **Release NSIS Installer (`X1T Hub_1.1.0_x64-setup.exe`)** | **60.72 MiB** (`1.0.6` Python: 92.93 MiB) | **58.37 MiB** (`61,207,559 B`) | <= 60 MiB |
