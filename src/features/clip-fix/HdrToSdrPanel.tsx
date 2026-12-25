"use client";

import { useEffect, useState } from "react";
import { AlertTriangle, RefreshCw, Sparkles } from "lucide-react";
import type { Lang } from "@/lib/theme";
import {
  enqueueHdrToSdr,
  generateHdrPreviewPair,
  type HardwareProfile,
  type HdrMode,
  type HdrPreviewPair,
  type ToneMapAlgo,
  type VideoColorInfo,
  type VideoEncoderChoice,
} from "./types";

interface HdrToSdrPanelProps {
  lang: Lang;
  inputPath: string | null;
  info: VideoColorInfo | null;
  hw: HardwareProfile | null;
  onEnqueued?: (count: number) => void;
  onError: (msg: string | null) => void;
}

const COPY = {
  en: {
    hdrMode: "HDR Detection",
    algo: "Tone Mapping",
    encoder: "Encoder",
    cpuFallback: "Prefer CPU fallback (zscale + tonemap)",
    previewTime: "Preview Timestamp",
    genPreview: "Generate Before / After",
    generating: "Generating…",
    queueBtn: "Queue HDR to SDR",
    placeboOn: "Primary: libplacebo (with automatic CPU fallback)",
    placeboOff: "FFmpeg lacks libplacebo — using CPU zscale + tonemap",
    emptyPreview: "Select a video and click Generate Before / After to inspect tone mapping.",
    split: "Compare Split",
    hdrWarn: "Auto detected SDR (BT.709). Choose Force HDR10 (PQ) or Force HLG if tags are missing.",
    noFile: "Pick or drop a video clip first.",
  },
  th: {
    hdrMode: "โหมดตรวจจับ HDR",
    algo: "อัลกอริทึม Tone Mapping",
    encoder: "เอนโค้ดเดอร์",
    cpuFallback: "บังคับใช้ CPU fallback (zscale + tonemap)",
    previewTime: "เวลาตัวอย่าง",
    genPreview: "สร้างภาพเปรียบเทียบ ก่อน/หลัง",
    generating: "กำลังสร้าง…",
    queueBtn: "ส่งคิว HDR เป็น SDR",
    placeboOn: "ตัวหลัก: libplacebo (fallback เป็น CPU อัตโนมัติหากล้มเหลว)",
    placeboOff: "FFmpeg ไม่มี libplacebo — ใช้ CPU zscale + tonemap แทน",
    emptyPreview: "เลือกวิดีโอแล้วกดสร้างภาพเปรียบเทียบเพื่อเช็กสีก่อนเรนเดอร์จริง",
    split: "แถบเปรียบเทียบ",
    hdrWarn: "Auto ตรวจพบว่าเป็น SDR (BT.709) หากไฟล์ขาด tag ให้เลือก Force HDR10 (PQ) หรือ Force HLG",
    noFile: "กรุณาเลือกหรือลากไฟล์วิดีโอก่อน",
  },
} as const;

export function HdrToSdrPanel({
  lang,
  inputPath,
  info,
  hw,
  onEnqueued,
  onError,
}: HdrToSdrPanelProps) {
  const t = COPY[lang];
  const [hdrMode, setHdrMode] = useState<HdrMode>("auto");
  const [algo, setAlgo] = useState<ToneMapAlgo>("bt2446a");
  const [preferCpu, setPreferCpu] = useState(false);
  const [encoder, setEncoder] = useState<VideoEncoderChoice>("auto");
  const [timestamp, setTimestamp] = useState(() =>
    info && info.durationS > 0 ? Number((info.durationS * 0.25).toFixed(2)) : 0
  );
  const [split, setSplit] = useState(50);
  const [preview, setPreview] = useState<HdrPreviewPair | null>(null);
  const [busyPreview, setBusyPreview] = useState(false);
  const [busyQueue, setBusyQueue] = useState(false);

  useEffect(() => {
    setPreview(null);
    setTimestamp(info && info.durationS > 0 ? Number((info.durationS * 0.25).toFixed(2)) : 0);
  }, [inputPath, info?.durationS]);

  const hasPlacebo = Boolean(hw?.ffmpeg.filters.libplacebo);
  const duration = info?.durationS ?? 0;
  const clampedTs = duration > 0 ? Math.min(timestamp, Math.max(0, duration - 0.05)) : 0;

  const handlePreview = async () => {
    if (!inputPath) {
      onError(t.noFile);
      return;
    }
    onError(null);
    setBusyPreview(true);
    try {
      const pair = await generateHdrPreviewPair({
        path: inputPath,
        timestampSec: clampedTs,
        hdrMode,
        tonemapAlgo: algo,
        preferCpuFallback: preferCpu,
      });
      setPreview(pair);
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyPreview(false);
    }
  };

  const handleQueue = async () => {
    if (!inputPath) {
      onError(t.noFile);
      return;
    }
    onError(null);
    setBusyQueue(true);
    try {
      await enqueueHdrToSdr({
        inputPath,
        outputPath: null,
        hdrMode,
        tonemapAlgo: algo,
        preferCpuFallback: preferCpu,
        encoder,
      });
      onEnqueued?.(1);
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyQueue(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.hdrMode}</span>
          <select
            value={hdrMode}
            onChange={(e) => setHdrMode(e.target.value as HdrMode)}
            className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#ee455c]"
          >
            <option value="auto">Auto</option>
            <option value="forcePq">Force HDR10 (PQ)</option>
            <option value="forceHlg">Force HLG</option>
            <option value="off">Off</option>
          </select>
        </label>

        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.algo}</span>
          <select
            value={algo}
            onChange={(e) => setAlgo(e.target.value as ToneMapAlgo)}
            className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#ee455c]"
          >
            <option value="bt2446a">bt.2446a (Natural Gaming)</option>
            <option value="spline">spline</option>
            <option value="reinhard">reinhard</option>
            <option value="mobius">mobius</option>
          </select>
        </label>

        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.encoder}</span>
          <select
            value={encoder}
            onChange={(e) => setEncoder(e.target.value as VideoEncoderChoice)}
            className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#ee455c]"
          >
            <option value="auto">Auto (GPU → x264)</option>
            <option value="nvenc" disabled={!hw?.ffmpeg.encoders.h264_nvenc}>
              NVENC (H.264)
            </option>
            <option value="qsv" disabled={!hw?.ffmpeg.encoders.h264_qsv}>
              QuickSync (H.264)
            </option>
            <option value="amf" disabled={!hw?.ffmpeg.encoders.h264_amf}>
              AMD AMF (H.264)
            </option>
            <option value="libx264">libx264 (CPU)</option>
          </select>
        </label>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3 rounded-[10px] border border-[var(--border)] bg-[var(--raised)]/60 px-3.5 py-2.5">
        <label className="flex cursor-pointer items-center gap-2 text-[12.5px] text-[var(--text)]">
          <input
            type="checkbox"
            checked={preferCpu}
            onChange={(e) => setPreferCpu(e.target.checked)}
            className="accent-[#ee455c]"
          />
          <span>{t.cpuFallback}</span>
        </label>
        <span
          className={`rounded-full border px-2.5 py-0.5 text-[11px] font-medium ${
            hasPlacebo && !preferCpu
              ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-300"
              : "border-amber-500/35 bg-amber-500/10 text-amber-300"
          }`}
        >
          {hasPlacebo ? t.placeboOn : t.placeboOff}
        </span>
      </div>

      {info && !info.isHdr && hdrMode === "auto" && (
        <div className="flex items-start gap-2 rounded-[9px] border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[12px] text-amber-200">
          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
          <span>{t.hdrWarn}</span>
        </div>
      )}

      {/* Before / After Slider Comparison */}
      <div className="space-y-2.5 rounded-[12px] border border-[var(--border)] bg-black/50 p-3">
        <div className="relative flex min-h-[220px] max-h-[420px] items-center justify-center overflow-hidden rounded-[8px] border border-[var(--border)] bg-black">
          {preview ? (
            <div className="relative flex h-full w-full items-center justify-center">
              <img
                src={preview.afterDataUrl}
                alt="Tone-mapped SDR preview"
                className="max-h-[420px] w-full select-none object-contain"
              />
              <img
                src={preview.beforeDataUrl}
                alt="Raw source preview"
                style={{ clipPath: `inset(0 ${100 - split}% 0 0)` }}
                className="pointer-events-none absolute inset-0 m-auto max-h-[420px] w-full select-none object-contain"
              />
              <div
                style={{ left: `${split}%` }}
                className="pointer-events-none absolute inset-y-0 w-0.5 bg-white/90 shadow-[0_0_8px_rgba(0,0,0,0.85)]"
              />
              <span className="pointer-events-none absolute left-2 top-2 rounded-[5px] bg-black/75 px-1.5 py-0.5 text-[10px] font-semibold uppercase text-white">
                Before
              </span>
              <span className="pointer-events-none absolute right-2 top-2 rounded-[5px] bg-black/75 px-1.5 py-0.5 text-[10px] font-semibold uppercase text-[#ee455c]">
                After ({preview.usedFilter})
              </span>
            </div>
          ) : (
            <p className="px-4 text-center text-[12px] text-[var(--muted)]">{t.emptyPreview}</p>
          )}
        </div>

        {preview?.fallbackWarning && (
          <p className="text-[11.5px] text-amber-300">{preview.fallbackWarning}</p>
        )}

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <label className="flex items-center gap-2 text-[12px]">
            <span className="w-28 shrink-0 text-[var(--text2)]">{t.previewTime}</span>
            <input
              type="range"
              min={0}
              max={Math.max(duration, 0.1)}
              step={0.1}
              value={clampedTs}
              disabled={!info}
              onChange={(e) => setTimestamp(Number(e.target.value))}
              className="flex-1 accent-[#ee455c]"
            />
            <span className="x1t-num w-14 text-right text-[var(--muted)]">
              {clampedTs.toFixed(1)}s
            </span>
          </label>

          <label className="flex items-center gap-2 text-[12px]">
            <span className="w-24 shrink-0 text-[var(--text2)]">{t.split}</span>
            <input
              type="range"
              min={0}
              max={100}
              value={split}
              disabled={!preview}
              onChange={(e) => setSplit(Number(e.target.value))}
              className="flex-1 accent-[#ee455c]"
            />
            <span className="x1t-num w-10 text-right text-[var(--muted)]">{split}%</span>
          </label>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2.5">
        <button
          type="button"
          disabled={!inputPath || busyPreview}
          onClick={() => void handlePreview()}
          className="x1t-t-surface x1t-press inline-flex min-h-[38px] items-center gap-2 rounded-[9px] border border-[var(--border)] bg-[var(--raised)] px-4 text-[12.5px] font-medium text-[var(--text)] hover:border-[#ee455c]/55 disabled:opacity-50"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${busyPreview ? "animate-spin" : ""}`} />
          <span>{busyPreview ? t.generating : t.genPreview}</span>
        </button>

        <button
          type="button"
          disabled={!inputPath || busyQueue || hdrMode === "off"}
          onClick={() => void handleQueue()}
          className="x1t-t-surface x1t-press x1t-cta inline-flex min-h-[38px] items-center gap-2 rounded-[9px] bg-[#ee455c] px-4 text-[13px] font-semibold text-white hover:bg-[#e5384f] disabled:opacity-50"
        >
          <Sparkles className="h-4 w-4" />
          <span>{t.queueBtn}</span>
        </button>
      </div>
    </div>
  );
}
