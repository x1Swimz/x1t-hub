"use client";

import { useEffect, useState } from "react";
import { AlertTriangle, Check, Copy, Film, FolderOpen } from "lucide-react";
import { formatMb, queueBaseName, type BatchJob } from "@/features/hub/batchQueue";
import { copyFileToClipboard, revealFileInExplorer } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";
import {
  enqueueLoopExport,
  type HardwareProfile,
  type HdrMode,
  type LoopFormat,
  type ToneMapAlgo,
  type VideoColorInfo,
} from "./types";

const DISCORD_FREE_BYTES = 10 * 1_048_576;

type PresetId =
  | "discord_loop"
  | "discord_sticker"
  | "hq_webp"
  | "compact_avif"
  | "custom";

interface LoopStudioPanelProps {
  lang: Lang;
  inputPath: string | null;
  info: VideoColorInfo | null;
  hw: HardwareProfile | null;
  jobs: BatchJob[];
  onEnqueued?: (count: number) => void;
  onError: (msg: string | null) => void;
}

const COPY = {
  en: {
    preset: "Preset",
    format: "Output Format",
    startSec: "Start (s)",
    endSec: "End (s, blank = end)",
    fps: "FPS",
    width: "Max Width",
    origWidth: "Original width",
    quality: "Quality",
    loop: "Loop (0 = infinite)",
    hdrPre: "Apply HDR-to-SDR pre-filter",
    copyClip: "Copy file to clipboard when done",
    queueBtn: "Queue Export",
    gifWarn: (sec: number) =>
      `GIF duration is ${sec.toFixed(1)}s (>15s). Consider trimming or switching to WebP/AVIF to avoid huge files.`,
    gifskiMissing: "Set gifski.exe path in Settings > Updates & Diagnostics or add it to PATH.",
    avifMissing: "Current FFmpeg build lacks AVIF muxer or AV1 encoder (libsvtav1 / libaom-av1).",
    webpMissing: "Current FFmpeg build lacks libwebp encoder.",
    recentTitle: "Latest Loop Output",
    openFolder: "Open Folder",
    copyFile: "Copy File",
    copied: "Copied",
    discordOk: "Discord OK (<= 10 MB)",
    discordOver: "Over 10 MB Discord Free",
    noFile: "Pick or drop a video clip first.",
  },
  th: {
    preset: "พรีเซต",
    format: "รูปแบบไฟล์",
    startSec: "เริ่ม (วินาที)",
    endSec: "สิ้นสุด (ว่าง = จบคลิป)",
    fps: "FPS",
    width: "ความกว้างสูงสุด",
    origWidth: "ความกว้างต้นฉบับ",
    quality: "คุณภาพ",
    loop: "วนซ้ำ (0 = ไม่จำกัด)",
    hdrPre: "แปลง HDR เป็น SDR ก่อนส่งออก",
    copyClip: "คัดลอกไฟล์ลงคลิปบอร์ดเมื่อเสร็จ",
    queueBtn: "ส่งคิวส่งออก",
    gifWarn: (sec: number) =>
      `ช่วงเวลา GIF ยาว ${sec.toFixed(1)} วิ (>15 วิ) แนะนำให้ตัดให้สั้นลงหรือใช้ WebP/AVIF แทน`,
    gifskiMissing: "ตั้งค่า path ของ gifski.exe ใน Settings > อัปเดตและวินิจฉัย หรือเพิ่มใน PATH",
    avifMissing: "FFmpeg บนเครื่องนี้ไม่มี AVIF muxer หรือ AV1 encoder (libsvtav1 / libaom-av1)",
    webpMissing: "FFmpeg บนเครื่องนี้ไม่มี libwebp encoder",
    recentTitle: "ผลลัพธ์ล่าสุด",
    openFolder: "เปิดโฟลเดอร์",
    copyFile: "คัดลอกไฟล์",
    copied: "คัดลอกแล้ว",
    discordOk: "ขนาดผ่าน Discord (<= 10 MB)",
    discordOver: "เกิน 10 MB (Discord ฟรี)",
    noFile: "กรุณาเลือกหรือลากไฟล์วิดีโอก่อน",
  },
} as const;

export function LoopStudioPanel({
  lang,
  inputPath,
  info,
  hw,
  jobs,
  onEnqueued,
  onError,
}: LoopStudioPanelProps) {
  const t = COPY[lang];
  const hasGifski = Boolean(hw?.gifski_path);
  const hasWebp = Boolean(hw?.ffmpeg.encoders.libwebp);
  const hasAvif = Boolean(
    hw?.ffmpeg.muxers.avif &&
      (hw?.ffmpeg.encoders.libsvtav1 || hw?.ffmpeg.encoders.libaom_av1)
  );

  const [preset, setPreset] = useState<PresetId>("discord_loop");
  const [format, setFormat] = useState<LoopFormat>("gifPalette");
  const [startSec, setStartSec] = useState("0");
  const [endSec, setEndSec] = useState("");
  const [fps, setFps] = useState(15);
  const [maxWidth, setMaxWidth] = useState(480);
  const [useOrigWidth, setUseOrigWidth] = useState(false);
  const [squareSize, setSquareSize] = useState<number | null>(null);
  const [quality, setQuality] = useState(80);
  const [loopCount, setLoopCount] = useState(0);
  const [applyHdr, setApplyHdr] = useState(Boolean(info?.isHdr));
  const [hdrMode] = useState<HdrMode>("auto");
  const [algo] = useState<ToneMapAlgo>("bt2446a");
  const [copyDone, setCopyDone] = useState(true);
  const [busy, setBusy] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  useEffect(() => {
    setApplyHdr(Boolean(info?.isHdr));
  }, [inputPath, info?.isHdr]);

  const maxFps = format === "webp" || format === "avif" ? 50 : 30;
  const parsedStart = Number.parseFloat(startSec);
  const parsedEnd = endSec.trim() === "" ? null : Number.parseFloat(endSec);
  const effStart = Number.isFinite(parsedStart) && parsedStart >= 0 ? parsedStart : 0;
  const effEnd = parsedEnd !== null && Number.isFinite(parsedEnd) && parsedEnd > 0 ? parsedEnd : null;
  const effDur =
    effEnd !== null ? Math.max(0, effEnd - effStart) : Math.max(0, (info?.durationS ?? 0) - effStart);
  const isGif = format === "gifPalette" || format === "gifski";

  const applyPreset = (id: PresetId) => {
    setPreset(id);
    if (id === "discord_loop") {
      setFormat("gifPalette");
      setFps(15);
      setMaxWidth(480);
      setUseOrigWidth(false);
      setSquareSize(null);
      setQuality(80);
      setLoopCount(0);
    } else if (id === "discord_sticker") {
      setFormat("gifPalette");
      setFps(20);
      setMaxWidth(320);
      setUseOrigWidth(false);
      setSquareSize(320);
      setQuality(80);
      setLoopCount(0);
    } else if (id === "hq_webp") {
      setFormat("webp");
      setFps(24);
      setMaxWidth(720);
      setUseOrigWidth(false);
      setSquareSize(null);
      setQuality(82);
      setLoopCount(0);
    } else if (id === "compact_avif" && hasAvif) {
      setFormat("avif");
      setFps(24);
      setMaxWidth(720);
      setUseOrigWidth(false);
      setSquareSize(null);
      setQuality(68);
      setLoopCount(0);
    }
  };

  const handleQueue = async () => {
    if (!inputPath) {
      onError(t.noFile);
      return;
    }
    onError(null);
    setBusy(true);
    try {
      await enqueueLoopExport({
        inputPath,
        outputPath: null,
        format,
        startSec: effStart > 0 ? effStart : null,
        endSec: effEnd,
        fps: Math.min(fps, maxFps),
        maxWidth: squareSize !== null || useOrigWidth ? null : maxWidth,
        squareSize,
        quality,
        loopCount,
        applyHdrToSdr: applyHdr,
        hdrMode,
        tonemapAlgo: algo,
        preferCpuFallback: false,
        copyToClipboard: copyDone,
      });
      onEnqueued?.(1);
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const latestLoopJob = [...jobs]
    .reverse()
    .find((j) => j.kind?.kind === "loop_export" && j.status === "done" && j.output);

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.preset}</span>
          <select
            value={preset}
            onChange={(e) => applyPreset(e.target.value as PresetId)}
            className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#ee455c]"
          >
            <option value="discord_loop">Discord Loop (480p / 15fps)</option>
            <option value="discord_sticker">Discord Sticker (320×320 / 20fps)</option>
            <option value="hq_webp" disabled={!hasWebp}>
              High-Quality WebP (720p / 24fps)
            </option>
            <option
              value="compact_avif"
              disabled={!hasAvif}
              title={!hasAvif ? t.avifMissing : undefined}
            >
              Compact AVIF (720p / 24fps){!hasAvif ? " (Unavailable)" : ""}
            </option>
            <option value="custom">Custom</option>
          </select>
        </label>

        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.format}</span>
          <select
            value={format}
            onChange={(e) => {
              const next = e.target.value as LoopFormat;
              setFormat(next);
              setPreset("custom");
              if ((next === "gifPalette" || next === "gifski") && fps > 30) setFps(30);
            }}
            className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#ee455c]"
          >
            <option value="gifPalette">GIF (FFmpeg 2-Pass Palette)</option>
            <option
              value="gifski"
              disabled={!hasGifski}
              title={!hasGifski ? t.gifskiMissing : undefined}
            >
              GIF (gifski external){!hasGifski ? " — Not found" : ""}
            </option>
            <option
              value="webp"
              disabled={!hasWebp}
              title={!hasWebp ? t.webpMissing : undefined}
            >
              Animated WebP
            </option>
            <option
              value="avif"
              disabled={!hasAvif}
              title={!hasAvif ? t.avifMissing : undefined}
            >
              Animated AVIF{!hasAvif ? " — Missing FFmpeg AVIF" : ""}
            </option>
          </select>
        </label>
      </div>

      {(!hasGifski || !hasAvif) && (
        <div className="flex flex-wrap gap-2 text-[11px] text-[var(--muted)]">
          {!hasGifski && <span>gifski: {t.gifskiMissing}</span>}
          {!hasAvif && <span>AVIF: {t.avifMissing}</span>}
        </div>
      )}

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.startSec}</span>
          <input
            type="number"
            min={0}
            step={0.1}
            value={startSec}
            onChange={(e) => setStartSec(e.target.value)}
            className="x1t-num min-h-[36px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[12.5px] outline-none focus:border-[#ee455c]"
          />
        </label>
        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.endSec}</span>
          <input
            type="number"
            min={0}
            step={0.1}
            placeholder={info && info.durationS > 0 ? info.durationS.toFixed(1) : "End"}
            value={endSec}
            onChange={(e) => setEndSec(e.target.value)}
            className="x1t-num min-h-[36px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[12.5px] outline-none focus:border-[#ee455c]"
          />
        </label>
        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.loop}</span>
          <input
            type="number"
            min={0}
            max={100}
            value={loopCount}
            onChange={(e) =>
              setLoopCount(Math.max(0, Number.parseInt(e.target.value || "0", 10) || 0))
            }
            className="x1t-num min-h-[36px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[12.5px] outline-none focus:border-[#ee455c]"
          />
        </label>
      </div>

      {isGif && effDur > 15 && (
        <div className="flex items-start gap-2 rounded-[9px] border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[12px] text-amber-200">
          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
          <span>{t.gifWarn(effDur)}</span>
        </div>
      )}

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3 rounded-[10px] border border-[var(--border)] bg-[var(--raised)]/55 p-3.5 text-[12px]">
        <label className="space-y-1.5">
          <div className="flex justify-between">
            <span className="text-[var(--text2)]">{t.fps}</span>
            <span className="x1t-num font-medium text-[var(--text)]">{Math.min(fps, maxFps)}</span>
          </div>
          <input
            type="range"
            min={10}
            max={maxFps}
            value={Math.min(fps, maxFps)}
            onChange={(e) => {
              setFps(Number(e.target.value));
              setPreset("custom");
            }}
            className="w-full accent-[#ee455c]"
          />
        </label>

        <label className="space-y-1.5">
          <div className="flex justify-between">
            <span className="text-[var(--text2)]">{t.width}</span>
            <span className="x1t-num font-medium text-[var(--text)]">
              {squareSize !== null
                ? `${squareSize}×${squareSize}`
                : useOrigWidth
                  ? "Orig"
                  : `${maxWidth}px`}
            </span>
          </div>
          <input
            type="range"
            min={240}
            max={1080}
            step={2}
            disabled={useOrigWidth || squareSize !== null}
            value={maxWidth}
            onChange={(e) => {
              setMaxWidth(Number(e.target.value));
              setPreset("custom");
            }}
            className="w-full accent-[#ee455c] disabled:opacity-45"
          />
          <label className="flex cursor-pointer items-center gap-1.5 text-[11px] text-[var(--muted)]">
            <input
              type="checkbox"
              checked={useOrigWidth}
              onChange={(e) => {
                setUseOrigWidth(e.target.checked);
                if (e.target.checked) setSquareSize(null);
                setPreset("custom");
              }}
              className="accent-[#ee455c]"
            />
            <span>{t.origWidth}</span>
          </label>
        </label>

        <label className="space-y-1.5">
          <div className="flex justify-between">
            <span className="text-[var(--text2)]">{t.quality}</span>
            <span className="x1t-num font-medium text-[var(--text)]">{quality}</span>
          </div>
          <input
            type="range"
            min={1}
            max={100}
            value={quality}
            onChange={(e) => {
              setQuality(Number(e.target.value));
              setPreset("custom");
            }}
            className="w-full accent-[#ee455c]"
          />
        </label>
      </div>

      <div className="flex flex-wrap items-center gap-5 text-[12.5px]">
        <label className="flex cursor-pointer items-center gap-2 text-[var(--text)]">
          <input
            type="checkbox"
            checked={applyHdr}
            onChange={(e) => setApplyHdr(e.target.checked)}
            className="accent-[#ee455c]"
          />
          <span>{t.hdrPre}</span>
        </label>

        <label className="flex cursor-pointer items-center gap-2 text-[var(--text)]">
          <input
            type="checkbox"
            checked={copyDone}
            onChange={(e) => setCopyDone(e.target.checked)}
            className="accent-[#ee455c]"
          />
          <span>{t.copyClip}</span>
        </label>
      </div>

      <button
        type="button"
        disabled={!inputPath || busy}
        onClick={() => void handleQueue()}
        className="x1t-t-surface x1t-press x1t-cta inline-flex min-h-[38px] items-center gap-2 rounded-[9px] bg-[#ee455c] px-4 text-[13px] font-semibold text-white hover:bg-[#e5384f] disabled:opacity-50"
      >
        <Film className="h-4 w-4" />
        <span>{t.queueBtn}</span>
      </button>

      {latestLoopJob && latestLoopJob.output && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-[10px] border border-[var(--border)] bg-[var(--raised)]/65 p-3">
          <div className="min-w-0 space-y-1">
            <div className="text-[11px] font-medium text-[var(--muted)]">{t.recentTitle}</div>
            <div className="flex flex-wrap items-center gap-2">
              <span className="truncate text-[12.5px] font-medium text-[var(--text)]">
                {queueBaseName(latestLoopJob.output)}
              </span>
              {latestLoopJob.output_size_bytes != null && (
                <span
                  className={`x1t-num rounded-full border px-2 py-0.5 text-[10.5px] font-semibold ${
                    latestLoopJob.output_size_bytes <= DISCORD_FREE_BYTES
                      ? "border-emerald-500/35 bg-emerald-500/12 text-emerald-300"
                      : "border-amber-500/35 bg-amber-500/12 text-amber-300"
                  }`}
                >
                  {formatMb(latestLoopJob.output_size_bytes)} ·{" "}
                  {latestLoopJob.output_size_bytes <= DISCORD_FREE_BYTES
                    ? t.discordOk
                    : t.discordOver}
                </span>
              )}
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            <button
              type="button"
              onClick={() => void revealFileInExplorer(latestLoopJob.output!)}
              className="x1t-t-surface x1t-press inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--border)] bg-[var(--panel)] px-2.5 text-[11.5px] font-medium text-[var(--text)] hover:border-[#ee455c]/50"
            >
              <FolderOpen className="h-3.5 w-3.5 text-[#ee455c]" />
              <span>{t.openFolder}</span>
            </button>
            <button
              type="button"
              onClick={() => {
                void copyFileToClipboard(latestLoopJob.output!)
                  .then(() => {
                    setCopiedId(latestLoopJob.id);
                    window.setTimeout(() => setCopiedId(null), 1500);
                  })
                  .catch((err) => onError(err instanceof Error ? err.message : String(err)));
              }}
              className="x1t-t-surface x1t-press inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--border)] bg-[var(--panel)] px-2.5 text-[11.5px] font-medium text-[var(--text2)] hover:text-[var(--text)]"
            >
              {copiedId === latestLoopJob.id ? (
                <Check className="h-3.5 w-3.5 text-emerald-300" />
              ) : (
                <Copy className="h-3.5 w-3.5" />
              )}
              <span>{copiedId === latestLoopJob.id ? t.copied : t.copyFile}</span>
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
