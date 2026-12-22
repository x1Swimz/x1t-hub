# X1T Hub

Windows desktop app that bundles six X1T tools in one window:

- **Universal Downloader** — queues video, audio, and photo downloads from 15 sites (`crates/x1t-ud`).
- **TikTok Checker** — inspects and downloads TikTok media (`crates/x1t-checker`).
- **FPS Patcher Studio** — probes, repairs, and batch-patches frame timing and container metadata (`crates/x1t-fps`).
- **X1T Blur** — RIFE-based temporal motion blur with on-demand ONNX Runtime / GPU acceleration (`crates/x1t-blur`).
- **X1T Smooth Frame** — standalone frame-interpolation pipeline sharing the `x1t-blur` runtime (`crates/x1t-smooth`).
- **X1T Overlay** — performance overlay with PresentMon and named profiles (`src-tauri/src/overlay_profiles.rs`).

Built with Tauri 2 (Rust backend) and Next.js 14 (static export frontend). All work runs on the local machine; the app has no telemetry.

## Install

Download the Windows x64 installer from [GitHub Releases](https://github.com/x1Swimz/x1t-hub/releases) or Codeberg Releases. Build output is copied to `release/` locally and is not tracked by git.

In-app update checks currently point to Codeberg Releases (configured in `src-tauri/tauri.conf.json` and `src-tauri/src/updates.rs`) so existing installations continue updating smoothly.

Requirements: Windows 10 or 11, x64.

The installer is per-user NSIS. It does not need administrator rights.

## Development

Prerequisites:

- Node.js 18.17 or newer
- Rust stable with the MSVC toolchain
- Python 3.11 only if you rebuild `engine/`

```
npm install
npm run build
npx tauri dev
```

`tauri dev` serves the static export from `out/`; there is no dev server configured.

The app expects bundled tools in `sidecars/`. To refresh them from sibling checkouts:

```
npm run assemble
```

That script reads `../universal-downloader`, `../X1T Overlays`, `../fps-patcher-studio`, `../X1T Checker`, and the local `engine/dist` output. If those checkouts are missing, keep the existing `sidecars/` directory.

Rebuild the Python CLI:

```
npm run engine
```

## Build

```
npm run build
npx tauri build
```

The NSIS installer is written to `src-tauri/target/release/bundle/nsis/`.

## Tests

```
npm run typecheck
cargo test --manifest-path src-tauri/Cargo.toml
```

## Layout

```
src/                 Next.js UI and feature tabs
src-tauri/src/       Rust commands, watcher
engine/              Python wrapper that dispatches to the tool CLIs
scripts/             Sidecar assembly
sidecars/            Bundled executables (ignored by git)
release/             Built installers
```

## Notes

- The watch-folder feature patches new files automatically and uses the same settings as manual runs.
- Undo restores the previous file from the patch history.
- FPS Patcher requires H.264 input for the lossless presets. Pre-flight can convert AV1, HEVC, and VP9 first.

## License

MIT — see [LICENSE](LICENSE).
