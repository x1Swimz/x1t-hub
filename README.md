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

## FPS credits

Credits apply only to FPS Patcher.

| Action | Cost |
| --- | --- |
| Manual patch | 1 credit |
| Watch-folder auto-patch | 10 credits |

Each Windows user gets 30 free credits per day. They reset at local midnight. Daily credits are spent before purchased credits, and purchased credits do not expire. A failed patch refunds its cost.

When the balance reaches zero, the patch button opens the Top-Up dialog instead of starting `x1t-cli`.

Set a different daily allowance with `X1T_FPS_DAILY_CREDITS` before launching the app.

### Redeeming a key

The Top-Up dialog lists the available packages and accepts a license key of the form `X1T1.<payload>.<signature>`. Keys are Ed25519-signed and tied to the vendor public key in `src-tauri/src/credits.rs`. A key can be redeemed once per machine; the redeemed ID is stored locally.

Online checkout is not connected in this build. Keys are issued separately.

For development, generate an Ed25519 keypair outside the repository, embed its public key in `VENDOR_PUBLIC_KEY`, and mint keys with the matching private seed:

```
X1T_CREDIT_SIGNING_KEY=<64 hex chars> node scripts/mint-credit-code.mjs [credits] [id]
```

Never commit private signing seeds. Unit tests in `src-tauri/src/credits.rs` use an ephemeral keypair generated at test runtime.

Credits live in `%APPDATA%\com.x1t.hub\fps-credits.json`. The file is MAC-protected with the Windows `MachineGuid`, so copying it to another PC or reinstalling Windows resets purchased credits.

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

Rust tests cover credit reset, spending order, refunds, signed-key redemption, and store tamper detection.

## Layout

```
src/                 Next.js UI and feature tabs
src-tauri/src/       Rust commands, watcher, credit store
engine/              Python wrapper that dispatches to the tool CLIs
scripts/             Sidecar assembly, key minting
sidecars/            Bundled executables (ignored by git)
release/             Built installers
```

## Notes

- The watch-folder feature patches new files automatically and uses the same settings as manual runs.
- Undo restores the previous file from the patch history.
- FPS Patcher requires H.264 input for the lossless presets. Pre-flight can convert AV1, HEVC, and VP9 first.

## License

MIT — see [LICENSE](LICENSE).
