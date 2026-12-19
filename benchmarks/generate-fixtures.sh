#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FIXTURES_DIR="$SCRIPT_DIR/fixtures"
FORCE=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --force|-f) FORCE=1; shift ;;
    --ffmpeg) FFMPEG_BIN="${2:-}"; shift 2 ;;
    *) echo "Usage: $0 [--force] [--ffmpeg <path>]" >&2; exit 2 ;;
  esac
done

resolve_ffmpeg() {
  if [[ -n "${FFMPEG_BIN:-}" && -x "$FFMPEG_BIN" ]]; then
    echo "$FFMPEG_BIN"
    return
  fi
  for cand in \
    "$SCRIPT_DIR/../sidecars/bin/ffmpeg" \
    "$SCRIPT_DIR/../sidecars/bin/ffmpeg.exe" \
    "/e/Project/x1t-hub/sidecars/bin/ffmpeg.exe"; do
    if [[ -x "$cand" ]]; then
      echo "$cand"
      return
    fi
  done
  if command -v ffmpeg >/dev/null 2>&1; then
    command -v ffmpeg
    return
  fi
  echo "error: ffmpeg not found. Set FFMPEG_BIN or install ffmpeg on PATH." >&2
  exit 1
}

FFMPEG="$(resolve_ffmpeg)"
mkdir -p "$FIXTURES_DIR"

echo "Using ffmpeg: $FFMPEG"
echo "Output dir:   $FIXTURES_DIR"

generate_mp4() {
  local name="$1"
  local width="$2"
  local height="$3"
  local duration="$4"
  local out="$FIXTURES_DIR/$name"
  local tmp="$FIXTURES_DIR/${name}.tmp.mp4"

  if [[ "$FORCE" -eq 0 && -s "$out" ]]; then
    echo "[skip] $name already exists"
    return
  fi

  rm -f "$tmp"
  echo "[gen]  $name (${width}x${height}, ${duration}s, 60fps H.264 + AAC 48kHz stereo)..."
  "$FFMPEG" -hide_banner -loglevel error -y \
    -f lavfi -i "testsrc2=size=${width}x${height}:rate=60:duration=${duration}" \
    -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=${duration}" \
    -ac 2 \
    -c:v libx264 -pix_fmt yuv420p -r 60 \
    -preset fast -crf 23 -threads 1 \
    -c:a aac -ar 48000 -ac 2 -b:a 128k \
    -map_metadata -1 \
    -fflags +bitexact -flags +bitexact \
    -movflags +faststart \
    "$tmp"
  mv -f "$tmp" "$out"
  echo "[ok]   $name ($(wc -c < "$out") bytes)"
}

generate_mp4 "small_720p_3s.mp4"    1280 720  3
generate_mp4 "medium_1080p_15s.mp4" 1920 1080 15
generate_mp4 "large_1080p_45s.mp4"  1920 1080 45

BIN_PATH="$FIXTURES_DIR/payload_10mb.bin"
EXPECTED_BYTES=10485760
if [[ "$FORCE" -eq 0 && -f "$BIN_PATH" && "$(wc -c < "$BIN_PATH")" -eq "$EXPECTED_BYTES" ]]; then
  echo "[skip] payload_10mb.bin already exists"
else
  echo "[gen]  payload_10mb.bin ($EXPECTED_BYTES bytes)..."
  TMP_BIN="${BIN_PATH}.tmp"
  python3 -c '
import sys
block = bytes(((i * 131 + 17) & 0xFF) for i in range(4096))
with open(sys.argv[1], "wb") as f:
    for _ in range(2560):
        f.write(block)
' "$TMP_BIN" 2>/dev/null || python -c '
import sys
block = bytes(((i * 131 + 17) & 0xFF) for i in range(4096))
with open(sys.argv[1], "wb") as f:
    for _ in range(2560):
        f.write(block)
' "$TMP_BIN"
  mv -f "$TMP_BIN" "$BIN_PATH"
  echo "[ok]   payload_10mb.bin (10485760 bytes)"
fi

echo "Fixtures ready in $FIXTURES_DIR"
