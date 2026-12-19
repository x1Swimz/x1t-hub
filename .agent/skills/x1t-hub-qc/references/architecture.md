# X1T Hub Architecture Reference

## ภาพรวมโครงสร้าง Workspace

โปรเจกต์ `x1t-hub` เป็น Desktop App บน Windows (รองรับ Android/cross-platform บางส่วนด้วย `cfg`) ใช้ **Tauri v2** + **Next.js 14 (`output: "export"`)** + **Rust Workspace (6 crates)**

> ข้อสำคัญ: Root `Cargo.toml` (`e:\Project\x1t-hub\Cargo.toml:11`) ตั้ง `exclude = ["src-tauri"]` ดังนั้นคำสั่ง `cargo` ที่ root จะไม่ตรวจ `src-tauri` ต้องรัน `--manifest-path src-tauri/Cargo.toml` แยกต่างหาก

---

## 1. Rust Workspace (`crates/*`)

| Crate | หน้าที่หลัก | ไฟล์สำคัญ |
| :--- | :--- | :--- |
| `x1t-core` | Shared types, settings, history, error codes, Windows Job Object | `lib.rs`, `settings.rs`, `history.rs`, `fps_types.rs`, `ud_types.rs`, `checker_types.rs`, `win_job.rs` (`ChildJob`) |
| `x1t-fps` | Pure-Rust ISO-BMFF/MP4 patcher (`bxd-*`, `x1t-bxd`, `v4`, `zilem`), FFmpeg/FFprobe locator, readiness scorer | `patcher.rs`, `bxd.rs`, `mp4.rs`, `v4.rs`, `zilem.rs`, `ffmpeg.rs`, `prober.rs`, `preflight.rs`, `verifier.rs` |
| `x1t-blur` | Native motion blur & RIFE frame interpolation engine (ONNX Runtime `ort` + FFmpeg rawvideo pipe) | `pipeline.rs`, `rife.rs` (`OrtRifeInterpolator`, `native-ort` feature), `pipe_io.rs` (`FfmpegPipeSource`, `FfmpegPipeSink`), `accumulator.rs`, `scdet.rs` |
| `x1t-checker` | TikTok link resolver, metadata/stream inspector, CDN downloader, best-times analyzer | `inspector.rs`, `transport.rs`, `downloader.rs`, `cookies.rs`, `best_times.rs` |
| `x1t-ud` | In-process Axum HTTP/SSE backend (`127.0.0.1:<ephemeral>`) สำหรับ Universal Downloader + `yt-dlp` manager | `routes.rs`, `queue.rs` (`QueueManager`), `extractor.rs`, `yt_dlp_manager.rs`, `mediaops.rs` |
| `x1t-cli` | Unified CLI สำหรับเรียก `fps`, `fps-settings`, `checker`, `best-times`, `download` | `main.rs` |

---

## 2. Tauri v2 Backend (`src-tauri/src/*`)

`src-tauri/Cargo.toml` เปิด `x1t-blur` แบบ `default-features = false` ใน `[dependencies]` และเปิด `features = ["native-ort"]` เฉพาะ desktop (`cfg(not(any(target_os = "android", target_os = "ios")))`, `src-tauri/Cargo.toml:30-31`)

| Module | หน้าที่หลัก |
| :--- | :--- |
| `lib.rs` | Bootstrap Tauri plugins (`single_instance`, `updater`, `process`, `dialog`, `opener`), manage state (`AppState`, `WatcherManager`, `BlurJobManager`, `BatchQueueManager`, `WorkflowWatcherManager`, `CreditService`), spawn `x1t-ud` backend, register `invoke_handler` |
| `commands.rs` | Tauri `#[tauri::command]` endpoints สำหรับ Checker, FPS Patcher, Blur, Batch Queue, Whisper/SRT, Compare Frames, Dialogs, Credits |
| `blur_tools.rs` | จัดการ blur runtime (`native`, `vapoursynth`, `svfi`, `ffmpeg`), `BlurJobManager`, `render_video`, download/install `vs-mlrt` & native ORT |
| `batch_queue.rs` | `BatchQueueManager` worker thread (รันทีละ 1 job), `TempTracker` cleanup, `poll_gpu_stats` (`nvidia-smi`), emit `batch-queue-update` / `batch-gpu-stats` |
| `fps_tools.rs` | Wrapper เรียก `x1t-fps`, folder watcher, Windows Explorer context menu, CLI `--quick-patch` |
| `video_tools.rs` | งาน FFmpeg เสริม (`Loudness`, `Trim`/split, `Reframe` 9:16 + facecam crop) |
| `workflow.rs` | Chained pipeline (`WorkflowStep`: Blur → Patch → Loudnorm → Trim → Reframe), folder watcher, `extract_compare_frames` (PNG base64 data URL) |
| `subtitles.rs` | Whisper (`whisper-cli`) transcription & burn-in `.srt` ผ่าน FFmpeg |
| `ud.rs` | Lifecycle ของ in-process `x1t-ud` Axum server และ sidecar PATH resolution (`FFMPEG_PATH`, `sidecars/bin`) |
| `overlay_profiles.rs`, `credits.rs`, `updates.rs`, `platform.rs` | Overlay `.ini` profiles, local credit redemption, GitHub/Tauri updater, tray & window prefs |

---

## 3. Next.js Frontend (`src/*`)

`next.config.mjs` ใช้ `output: "export"`, `trailingSlash: true`, `images: { unoptimized: true }` (Static HTML/JS output ไปที่ `out/` สำหรับ Tauri `frontendDist`).

| Path | หน้าที่หลัก |
| :--- | :--- |
| `src/app/layout.tsx` | Root HTML, inline theme/accent/scale/font script (`init`), โหลด `InterVariable.woff2` |
| `src/app/page.tsx` | `HubPage` shell หลัก: navigation tabs, dynamic import (`ssr: false`) ของ `CheckerTab`, `FpsTab`, `OverlayTab`, `BlurTab`, window controls, `BatchQueueDrawer` |
| `src/lib/tauri.ts` | Thin wrapper รอบ `window.__TAURI__` (`invoke`, `listen`, `getCurrentWindow`) |
| `src/features/downloader/*` | `DownloaderApp.tsx`, `BridgeGate.tsx`, `api.ts`, `bridge.ts` — สื่อสารกับ `x1t-ud` HTTP/SSE server ผ่าน `ud_bridge` port+token |
| `src/features/blur/BlurTab.tsx` | UI ปรับแต่ง/เรนเดอร์ Motion Blur + RIFE (ขนาด ~2,659 บรรทัด) |
| `src/features/fps/FpsTab.tsx`, `credits/*` | UI FPS Patcher, readiness score, credits |
| `src/features/checker/CheckerTab.tsx` | UI TikTok Checker & CDN Downloader |
| `src/features/overlay/*` | UI X1T Overlay + profile manager |
| `src/features/hub/*` | `BatchQueueDrawer.tsx`, `FrameCompareModal.tsx`, `autoQueue.ts`, `handoff.ts`, `feedbackLoop.ts` |

---

## 4. Sidecars (`sidecars/`)

- `sidecars/bin/`: `ffmpeg`, `ffprobe` (bundled ใน NSIS installer ตาม `src-tauri/tauri.conf.json:35`)
- `sidecars/overlay/`, `sidecars/blur/`: assets/scripts ของ overlay และ blur
- Runtime เพิ่มเติมที่ผู้ใช้ติดตั้งทีหลังเก็บไว้ที่ `~/.x1t-hub/runtime/blur`, `~/.x1t-hub/vs-plugins`, `~/.x1t-hub/whisper`
