"""MP4 box / stco / co64 integrity and ffprobe metadata parity validator."""
from __future__ import annotations

import argparse
import json
import struct
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any


@dataclass
class Box:
    typ: str
    start: int
    size: int
    header_size: int

    @property
    def payload_start(self) -> int:
        return self.start + self.header_size

    @property
    def end(self) -> int:
        return self.start + self.size


PADDING_NAL = b"\x00\x00\x00\x04\x00\x00\x00\x00"


def iter_boxes(
    data: bytes, start: int, limit: int, allow_ghost_tail: bool = False
) -> tuple[list[Box], tuple[int, int] | None]:
    boxes: list[Box] = []
    pos = start
    ghost_range: tuple[int, int] | None = None
    while pos < limit:
        if allow_ghost_tail and data[pos:].startswith(PADDING_NAL):
            tail = data[pos:limit]
            if len(tail) % len(PADDING_NAL) == 0 and tail == PADDING_NAL * (
                len(tail) // len(PADDING_NAL)
            ):
                ghost_range = (pos, limit)
                pos = limit
                break
        if pos + 8 > limit:
            raise ValueError(f"Truncated box header at offset {pos}")
        size32, raw_typ = struct.unpack_from(">I4s", data, pos)
        header = 8
        if size32 == 1:
            if pos + 16 > limit:
                raise ValueError(f"Truncated extended box header at offset {pos}")
            size = struct.unpack_from(">Q", data, pos + 8)[0]
            header = 16
        elif size32 == 0:
            size = limit - pos
        else:
            size = size32
        if size < header or pos + size > limit:
            raise ValueError(f"Invalid box size {size} for {raw_typ!r} at {pos}")
        typ = raw_typ.decode("latin1")
        boxes.append(Box(typ=typ, start=pos, size=size, header_size=header))
        pos += size
    if pos != limit:
        raise ValueError(f"Box iteration ended at {pos}, expected {limit}")
    return boxes, ghost_range


def validate_iso_bmff(path: Path, allow_ghost_tail: bool = False) -> dict[str, Any]:
    data = path.read_bytes()
    top, ghost_range = iter_boxes(data, 0, len(data), allow_ghost_tail=allow_ghost_tail)
    top_types = [b.typ for b in top]
    if "ftyp" not in top_types:
        raise ValueError(f"{path.name}: missing ftyp box")
    moovs = [b for b in top if b.typ == "moov"]
    if len(moovs) != 1:
        raise ValueError(f"{path.name}: expected 1 moov box, found {len(moovs)}")
    mdats = [b for b in top if b.typ == "mdat"]
    if not mdats:
        raise ValueError(f"{path.name}: missing mdat box")

    mdat_ranges = [(m.payload_start, m.end) for m in mdats]
    if ghost_range is not None:
        mdat_ranges.append(ghost_range)
    moov = moovs[0]
    moov_children, _ = iter_boxes(data, moov.payload_start, moov.end)
    traks = [b for b in moov_children if b.typ == "trak"]
    if not traks:
        raise ValueError(f"{path.name}: moov has no trak boxes")

    tracks_checked = 0
    total_chunks = 0
    timescales: list[int] = []

    for idx, trak in enumerate(traks):
        trak_children, _ = iter_boxes(data, trak.payload_start, trak.end)
        mdia = next((b for b in trak_children if b.typ == "mdia"), None)
        if mdia is None:
            raise ValueError(f"{path.name}: trak[{idx}] missing mdia")
        mdia_children, _ = iter_boxes(data, mdia.payload_start, mdia.end)
        mdhd = next((b for b in mdia_children if b.typ == "mdhd"), None)
        if mdhd is None:
            raise ValueError(f"{path.name}: trak[{idx}] missing mdhd")
        version = data[mdhd.payload_start]
        if version == 0:
            ts = struct.unpack_from(">I", data, mdhd.payload_start + 12)[0]
        elif version == 1:
            ts = struct.unpack_from(">I", data, mdhd.payload_start + 20)[0]
        else:
            raise ValueError(f"{path.name}: trak[{idx}] unsupported mdhd version {version}")
        if ts == 0:
            raise ValueError(f"{path.name}: trak[{idx}] mdhd timescale is 0")
        timescales.append(ts)

        minf = next((b for b in mdia_children if b.typ == "minf"), None)
        if minf is None:
            raise ValueError(f"{path.name}: trak[{idx}] missing minf")
        minf_children, _ = iter_boxes(data, minf.payload_start, minf.end)
        stbl = next((b for b in minf_children if b.typ == "stbl"), None)
        if stbl is None:
            raise ValueError(f"{path.name}: trak[{idx}] missing stbl")
        stbl_children, _ = iter_boxes(data, stbl.payload_start, stbl.end)

        stco = next((b for b in stbl_children if b.typ == "stco"), None)
        co64 = next((b for b in stbl_children if b.typ == "co64"), None)
        if stco is None and co64 is None:
            raise ValueError(f"{path.name}: trak[{idx}] missing stco/co64")

        offsets: list[int] = []
        if stco is not None:
            count = struct.unpack_from(">I", data, stco.payload_start + 4)[0]
            if stco.payload_start + 8 + count * 4 != stco.end:
                raise ValueError(f"{path.name}: trak[{idx}] malformed stco length")
            for i in range(count):
                offsets.append(struct.unpack_from(">I", data, stco.payload_start + 8 + i * 4)[0])
        if co64 is not None:
            count = struct.unpack_from(">I", data, co64.payload_start + 4)[0]
            if co64.payload_start + 8 + count * 8 != co64.end:
                raise ValueError(f"{path.name}: trak[{idx}] malformed co64 length")
            for i in range(count):
                offsets.append(struct.unpack_from(">Q", data, co64.payload_start + 8 + i * 8)[0])

        if not offsets:
            raise ValueError(f"{path.name}: trak[{idx}] has 0 chunk offsets")

        for off_idx, off in enumerate(offsets):
            if not any(lo <= off < hi for lo, hi in mdat_ranges):
                raise ValueError(
                    f"{path.name}: trak[{idx}] chunk offset[{off_idx}]={off} outside mdat ranges {mdat_ranges}"
                )

        stsc = next((b for b in stbl_children if b.typ == "stsc"), None)
        stsz = next((b for b in stbl_children if b.typ == "stsz"), None)
        if stsc is None or stsz is None:
            raise ValueError(f"{path.name}: trak[{idx}] missing stsc or stsz")

        stsc_count = struct.unpack_from(">I", data, stsc.payload_start + 4)[0]
        if stsc_count == 0 or stsc.payload_start + 8 + stsc_count * 12 != stsc.end:
            raise ValueError(f"{path.name}: trak[{idx}] malformed stsc")

        tracks_checked += 1
        total_chunks += len(offsets)

    return {
        "top_boxes": top_types,
        "tracks": tracks_checked,
        "total_chunks": total_chunks,
        "timescales": timescales,
    }


def run_ffprobe(ffprobe_bin: str, path: Path) -> dict[str, Any]:
    proc = subprocess.run(
        [
            ffprobe_bin,
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            str(path),
        ],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise ValueError(f"ffprobe failed for {path}: {proc.stderr.strip()}")
    return json.loads(proc.stdout)


def summarize_probe(probe: dict[str, Any]) -> dict[str, Any]:
    fmt = probe.get("format", {})
    streams = probe.get("streams", [])
    video = next((s for s in streams if s.get("codec_type") == "video"), None)
    audio = [s for s in streams if s.get("codec_type") == "audio"]
    if video is None:
        raise ValueError("Missing video stream in ffprobe output")
    return {
        "format_name": fmt.get("format_name"),
        "nb_streams": len(streams),
        "video_codec": video.get("codec_name"),
        "width": video.get("width"),
        "height": video.get("height"),
        "r_frame_rate": video.get("r_frame_rate"),
        "avg_frame_rate": video.get("avg_frame_rate"),
        "time_base": video.get("time_base"),
        "audio_count": len(audio),
        "audio_codecs": [a.get("codec_name") for a in audio],
        "audio_sample_rates": [a.get("sample_rate") for a in audio],
        "audio_channels": [a.get("channels") for a in audio],
        "duration": float(fmt.get("duration") or 0.0),
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--ffprobe", required=True)
    parser.add_argument("--strategy", required=True)
    parser.add_argument("--python-out", required=True, type=Path)
    parser.add_argument("--rust-out", type=Path, default=None)
    args = parser.parse_args()

    is_mpegts = args.strategy in {"tiktok-ts", "tiktok-ts-1080", "tiktok-ts-remux"}
    allow_ghost_tail = args.strategy in {"bxd-pc", "bxd-experimental"}

    py_probe = summarize_probe(run_ffprobe(args.ffprobe, args.python_out))
    py_atom = None if is_mpegts else validate_iso_bmff(args.python_out, allow_ghost_tail=allow_ghost_tail)

    result: dict[str, Any] = {
        "strategy": args.strategy,
        "python_probe": py_probe,
        "python_atom": py_atom,
    }

    if args.rust_out is not None:
        rs_probe = summarize_probe(run_ffprobe(args.ffprobe, args.rust_out))
        rs_atom = None if is_mpegts else validate_iso_bmff(args.rust_out, allow_ghost_tail=allow_ghost_tail)
        diffs: list[str] = []
        for key in (
            "format_name",
            "nb_streams",
            "video_codec",
            "width",
            "height",
            "time_base",
            "audio_count",
            "audio_codecs",
            "audio_sample_rates",
            "audio_channels",
        ):
            if py_probe[key] != rs_probe[key]:
                diffs.append(f"{key}: python={py_probe[key]!r} rust={rs_probe[key]!r}")
        if abs(py_probe["duration"] - rs_probe["duration"]) > 0.25:
            diffs.append(
                f"duration: python={py_probe['duration']} rust={rs_probe['duration']}"
            )
        if py_atom is not None and rs_atom is not None:
            if py_atom["timescales"] != rs_atom["timescales"]:
                diffs.append(
                    f"timescales: python={py_atom['timescales']} rust={rs_atom['timescales']}"
                )
        result["rust_probe"] = rs_probe
        result["rust_atom"] = rs_atom
        result["diffs"] = diffs
        if diffs:
            print(json.dumps(result, indent=2))
            return 1

    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as exc:
        print(f"VALIDATION ERROR: {exc}", file=sys.stderr)
        raise SystemExit(1)
