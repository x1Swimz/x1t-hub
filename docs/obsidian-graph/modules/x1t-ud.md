---
tags: [type/module, layer/backend]
---

# x1t-ud

Universal Downloader backend crate (`crates/x1t-ud`) providing `yt-dlp` extraction, progress parsing, music metadata lookup, SSRF guards, and local HTTP/SSE bridge server.

## Responsibilities

- Resolves and manages `yt-dlp` execution, checksum verification, and single-flight updates (`yt_dlp_manager.rs`).
- Parses download progress templates and sanitizes playlist folder names for Windows (`extractor.rs`).
- Enforces SSRF protection, token middleware, and CORS/Host header checks on local HTTP/SSE routes.

## Dependencies & Connections

- Embedded by the desktop host (`src-tauri/src/ud.rs`) and rendered inside [[X1tShell]] via `DownloaderApp` (`BridgeGate`).

## Changelog

- [[2026-12-23-proptest-pool-vram-cache-and-cq-fix]] — Added `proptest` invariants (`crates/x1t-ud/tests/property_invariants.rs`: SSRF private/loopback/CGNAT blocking and Windows-safe playlist folder sanitization) plus 2 progress parser property tests in `crates/x1t-ud/src/extractor.rs`.
