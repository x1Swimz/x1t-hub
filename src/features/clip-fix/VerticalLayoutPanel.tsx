"use client";

import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { Layers, RefreshCw } from "lucide-react";
import type { Lang } from "@/lib/theme";
import safeZonesRaw from "./safeZones.json";
import {
  enqueueVerticalLayout,
  generateLayoutPreviewFrame,
  type HardwareProfile,
  type HdrMode,
  type NormalizedRect,
  type SafeZoneDef,
  type ToneMapAlgo,
  type VerticalMode,
  type VerticalResolution,
  type VideoColorInfo,
  type VideoEncoderChoice,
} from "./types";

const SAFE_ZONES = safeZonesRaw as Record<string, SafeZoneDef>;

interface VerticalLayoutPanelProps {
  lang: Lang;
  inputPath: string | null;
  info: VideoColorInfo | null;
  initialPreviewUrl: string | null;
  hw: HardwareProfile | null;
  onEnqueued?: (count: number) => void;
  onError: (msg: string | null) => void;
}

type DragTarget = "facecam" | "gameplay";
type DragKind = "move" | "resize";

interface DragState {
  target: DragTarget;
  kind: DragKind;
  startX: number;
  startY: number;
  origin: NormalizedRect;
}

function clampRect(r: NormalizedRect): NormalizedRect {
  const w = Math.max(0.08, Math.min(1, r.w));
  const h = Math.max(0.08, Math.min(1, r.h));
  const x = Math.max(0, Math.min(1 - w, r.x));
  const y = Math.max(0, Math.min(1 - h, r.y));
  return { x, y, w, h };
}

function drawCover(
  ctx: CanvasRenderingContext2D,
  img: HTMLImageElement,
  sx: number,
  sy: number,
  sw: number,
  sh: number,
  dx: number,
  dy: number,
  dw: number,
  dh: number
) {
  const srcRatio = sw / Math.max(1, sh);
  const dstRatio = dw / Math.max(1, dh);
  let cx = sx;
  let cy = sy;
  let cw = sw;
  let ch = sh;
  if (srcRatio > dstRatio) {
    cw = sh * dstRatio;
    cx = sx + (sw - cw) / 2;
  } else {
    ch = sw / dstRatio;
    cy = sy + (sh - ch) / 2;
  }
  ctx.drawImage(img, cx, cy, cw, ch, dx, dy, dw, dh);
}

const COPY = {
  en: {
    mode: "Layout Mode",
    res: "Target Resolution",
    encoder: "Encoder",
    topRatio: "Facecam Ratio",
    divider: "2px Crimson Divider",
    hdrChain: "Apply HDR-to-SDR in same pass",
    safeZone: "Safe-Zone Guide",
    safeNote: "Visual guide only — never burned into output.",
    refreshFrame: "Refresh Frame",
    queueBtn: "Queue 9:16 Layout",
    srcLabel: "Source 16:9 (drag or resize boxes)",
    outLabel: "Live 9:16 Preview",
    noFile: "Pick or drop a video clip first.",
  },
  th: {
    mode: "รูปแบบเลย์เอาต์",
    res: "ความละเอียดปลายทาง",
    encoder: "เอนโค้ดเดอร์",
    topRatio: "สัดส่วน Facecam",
    divider: "เส้นแบ่ง 2px",
    hdrChain: "แปลง HDR เป็น SDR ใน pass เดียว",
    safeZone: "เส้น Safe-Zone",
    safeNote: "ใช้ดูแนวทางบนหน้าจอเท่านั้น ไม่ถูกฝังลงวิดีโอ",
    refreshFrame: "อัปเดตเฟรม",
    queueBtn: "ส่งคิวเลย์เอาต์ 9:16",
    srcLabel: "ต้นฉบับ 16:9 (ลากและย่อ/ขยายกรอบได้)",
    outLabel: "ตัวอย่าง 9:16 แบบสด",
    noFile: "กรุณาเลือกหรือลากไฟล์วิดีโอก่อน",
  },
} as const;

export function VerticalLayoutPanel({
  lang,
  inputPath,
  info,
  initialPreviewUrl,
  hw,
  onEnqueued,
  onError,
}: VerticalLayoutPanelProps) {
  const t = COPY[lang];
  const [mode, setMode] = useState<VerticalMode>("splitFacecam");
  const [resolution, setResolution] = useState<VerticalResolution>("r1080x1920");
  const [topRatio, setTopRatio] = useState(0.32);
  const [useDivider, setUseDivider] = useState(true);
  const [encoder, setEncoder] = useState<VideoEncoderChoice>("auto");
  const [applyHdr, setApplyHdr] = useState(Boolean(info?.isHdr));
  const [hdrMode, setHdrMode] = useState<HdrMode>("auto");
  const [algo, setAlgo] = useState<ToneMapAlgo>("bt2446a");
  const [safeZoneId, setSafeZoneId] = useState("tiktok");

  const [facecam, setFacecam] = useState<NormalizedRect>({ x: 0.72, y: 0.04, w: 0.24, h: 0.3 });
  const [gameplay, setGameplay] = useState<NormalizedRect>({ x: 0.18, y: 0.0, w: 0.64, h: 1.0 });

  const [frameUrl, setFrameUrl] = useState<string | null>(initialPreviewUrl);
  const [timestamp, setTimestamp] = useState(() =>
    info && info.durationS > 0 ? Number((info.durationS * 0.25).toFixed(2)) : 0
  );
  const [busyFrame, setBusyFrame] = useState(false);
  const [busyQueue, setBusyQueue] = useState(false);

  const stageRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const dragRef = useRef<DragState | null>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);

  useEffect(() => {
    setFrameUrl(initialPreviewUrl);
    setTimestamp(info && info.durationS > 0 ? Number((info.durationS * 0.25).toFixed(2)) : 0);
  }, [initialPreviewUrl, inputPath, info?.durationS]);

  useEffect(() => {
    if (info?.isHdr) setApplyHdr(true);
  }, [info?.isHdr]);

  useEffect(() => {
    if (!frameUrl) {
      imgRef.current = null;
      return;
    }
    const img = new Image();
    img.onload = () => {
      imgRef.current = img;
      renderCanvas(img);
    };
    img.src = frameUrl;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [frameUrl]);

  const renderCanvas = (overrideImg?: HTMLImageElement) => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const cw = canvas.width;
    const ch = canvas.height;
    ctx.fillStyle = "#0b0b0d";
    ctx.fillRect(0, 0, cw, ch);

    const img = overrideImg ?? imgRef.current;
    if (img && img.naturalWidth > 0 && img.naturalHeight > 0) {
      const iw = img.naturalWidth;
      const ih = img.naturalHeight;
      const gx = gameplay.x * iw;
      const gy = gameplay.y * ih;
      const gw = gameplay.w * iw;
      const gh = gameplay.h * ih;

      if (mode === "splitFacecam") {
        const topH = Math.round(ch * topRatio);
        const botH = ch - topH;
        drawCover(
          ctx,
          img,
          facecam.x * iw,
          facecam.y * ih,
          facecam.w * iw,
          facecam.h * ih,
          0,
          0,
          cw,
          topH
        );
        drawCover(ctx, img, gx, gy, gw, gh, 0, topH, cw, botH);
        if (useDivider) {
          ctx.fillStyle = "#ee455c";
          ctx.fillRect(0, topH - 1, cw, 2);
        }
      } else if (mode === "fullscreenCrop") {
        drawCover(ctx, img, gx, gy, gw, gh, 0, 0, cw, ch);
      } else {
        ctx.save();
        ctx.filter = "blur(14px)";
        drawCover(ctx, img, 0, 0, iw, ih, -16, -16, cw + 32, ch + 32);
        ctx.restore();

        const fgRatio = gw / Math.max(1, gh);
        let dw = cw;
        let dh = cw / fgRatio;
        if (dh > ch) {
          dh = ch;
          dw = ch * fgRatio;
        }
        ctx.drawImage(img, gx, gy, gw, gh, (cw - dw) / 2, (ch - dh) / 2, dw, dh);
      }
    }

    const sz = SAFE_ZONES[safeZoneId];
    if (sz && sz.id !== "none") {
      ctx.save();
      ctx.fillStyle = "rgba(238, 69, 92, 0.16)";
      if (sz.top > 0) ctx.fillRect(0, 0, cw, ch * sz.top);
      if (sz.bottom > 0) ctx.fillRect(0, ch * (1 - sz.bottom), cw, ch * sz.bottom);
      if (sz.actionRail) {
        const ar = sz.actionRail;
        ctx.fillStyle = "rgba(255, 255, 255, 0.14)";
        ctx.fillRect(ar.x * cw, ar.y * ch, ar.w * cw, ar.h * ch);
        ctx.strokeStyle = "rgba(255, 255, 255, 0.48)";
        ctx.setLineDash([4, 3]);
        ctx.strokeRect(ar.x * cw, ar.y * ch, ar.w * cw, ar.h * ch);
      }
      ctx.strokeStyle = "rgba(238, 69, 92, 0.72)";
      ctx.setLineDash([5, 4]);
      ctx.lineWidth = 1.5;
      ctx.strokeRect(
        sz.left * cw,
        sz.top * ch,
        (1 - sz.left - sz.right) * cw,
        (1 - sz.top - sz.bottom) * ch
      );
      ctx.restore();
    }
  };

  useEffect(() => {
    renderCanvas();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, topRatio, useDivider, facecam, gameplay, safeZoneId, frameUrl]);

  const startDrag = (
    target: DragTarget,
    kind: DragKind,
    ev: ReactPointerEvent<HTMLElement>
  ) => {
    ev.stopPropagation();
    ev.currentTarget.setPointerCapture(ev.pointerId);
    dragRef.current = {
      target,
      kind,
      startX: ev.clientX,
      startY: ev.clientY,
      origin: target === "facecam" ? { ...facecam } : { ...gameplay },
    };
  };

  const onMoveDrag = (ev: ReactPointerEvent<HTMLElement>) => {
    const drag = dragRef.current;
    const stage = stageRef.current;
    if (!drag || !stage) return;
    const bounds = stage.getBoundingClientRect();
    if (bounds.width <= 0 || bounds.height <= 0) return;

    const dx = (ev.clientX - drag.startX) / bounds.width;
    const dy = (ev.clientY - drag.startY) / bounds.height;
    const next =
      drag.kind === "move"
        ? clampRect({ ...drag.origin, x: drag.origin.x + dx, y: drag.origin.y + dy })
        : clampRect({ ...drag.origin, w: drag.origin.w + dx, h: drag.origin.h + dy });

    if (drag.target === "facecam") setFacecam(next);
    else setGameplay(next);
  };

  const endDrag = () => {
    dragRef.current = null;
  };

  const handleRefreshFrame = async () => {
    if (!inputPath) {
      onError(t.noFile);
      return;
    }
    onError(null);
    setBusyFrame(true);
    try {
      const url = await generateLayoutPreviewFrame(inputPath, timestamp);
      setFrameUrl(url);
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyFrame(false);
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
      await enqueueVerticalLayout({
        inputPath,
        outputPath: null,
        mode,
        resolution,
        topRatio,
        dividerPx: useDivider ? 2 : 0,
        dividerColor: "#ee455c",
        facecamRect: facecam,
        gameplayRect: gameplay,
        encoder,
        applyHdrToSdr: applyHdr,
        hdrMode,
        tonemapAlgo: algo,
        preferCpuFallback: false,
      });
      onEnqueued?.(1);
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyQueue(false);
    }
  };

  const duration = info?.durationS ?? 0;

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.mode}</span>
          <select
            value={mode}
            onChange={(e) => setMode(e.target.value as VerticalMode)}
            className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[12.5px] text-[var(--text)] outline-none focus:border-[#ee455c]"
          >
            <option value="splitFacecam">Split Facecam + Gameplay</option>
            <option value="fullscreenCrop">Fullscreen Vertical Crop</option>
            <option value="blurredFill">Blurred Background Fill</option>
          </select>
        </label>

        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.res}</span>
          <select
            value={resolution}
            onChange={(e) => setResolution(e.target.value as VerticalResolution)}
            className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[12.5px] text-[var(--text)] outline-none focus:border-[#ee455c]"
          >
            <option value="r1080x1920">1080 × 1920 (9:16)</option>
            <option value="r720x1280">720 × 1280 (9:16)</option>
          </select>
        </label>

        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.safeZone}</span>
          <select
            value={safeZoneId}
            onChange={(e) => setSafeZoneId(e.target.value)}
            className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[12.5px] text-[var(--text)] outline-none focus:border-[#ee455c]"
          >
            {Object.values(SAFE_ZONES).map((sz) => (
              <option key={sz.id} value={sz.id}>
                {sz.label}
              </option>
            ))}
          </select>
        </label>

        <label className="space-y-1">
          <span className="block text-[11.5px] font-medium text-[var(--muted)]">{t.encoder}</span>
          <select
            value={encoder}
            onChange={(e) => setEncoder(e.target.value as VideoEncoderChoice)}
            className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[12.5px] text-[var(--text)] outline-none focus:border-[#ee455c]"
          >
            <option value="auto">Auto (GPU → x264)</option>
            <option value="nvenc" disabled={!hw?.ffmpeg.encoders.h264_nvenc}>
              NVENC
            </option>
            <option value="qsv" disabled={!hw?.ffmpeg.encoders.h264_qsv}>
              QSV
            </option>
            <option value="amf" disabled={!hw?.ffmpeg.encoders.h264_amf}>
              AMF
            </option>
            <option value="libx264">libx264</option>
          </select>
        </label>
      </div>

      <div className="flex flex-wrap items-center gap-4 rounded-[10px] border border-[var(--border)] bg-[var(--raised)]/60 px-3.5 py-2.5 text-[12px]">
        {mode === "splitFacecam" && (
          <>
            <label className="flex min-w-[200px] items-center gap-2">
              <span className="shrink-0 text-[var(--text2)]">{t.topRatio}</span>
              <input
                type="range"
                min={0.2}
                max={0.5}
                step={0.01}
                value={topRatio}
                onChange={(e) => setTopRatio(Number(e.target.value))}
                className="flex-1 accent-[#ee455c]"
              />
              <span className="x1t-num w-9 text-right text-[var(--muted)]">
                {Math.round(topRatio * 100)}%
              </span>
            </label>
            <label className="flex cursor-pointer items-center gap-1.5 text-[var(--text)]">
              <input
                type="checkbox"
                checked={useDivider}
                onChange={(e) => setUseDivider(e.target.checked)}
                className="accent-[#ee455c]"
              />
              <span>{t.divider}</span>
            </label>
          </>
        )}

        <label className="flex cursor-pointer items-center gap-1.5 text-[var(--text)]">
          <input
            type="checkbox"
            checked={applyHdr}
            onChange={(e) => setApplyHdr(e.target.checked)}
            className="accent-[#ee455c]"
          />
          <span>{t.hdrChain}</span>
        </label>

        {applyHdr && (
          <div className="flex items-center gap-2">
            <select
              value={hdrMode}
              onChange={(e) => setHdrMode(e.target.value as HdrMode)}
              className="rounded-[6px] border border-[var(--border)] bg-[var(--panel)] px-2 py-1 text-[11.5px]"
            >
              <option value="auto">Auto</option>
              <option value="forcePq">Force PQ</option>
              <option value="forceHlg">Force HLG</option>
            </select>
            <select
              value={algo}
              onChange={(e) => setAlgo(e.target.value as ToneMapAlgo)}
              className="rounded-[6px] border border-[var(--border)] bg-[var(--panel)] px-2 py-1 text-[11.5px]"
            >
              <option value="bt2446a">bt.2446a</option>
              <option value="spline">spline</option>
              <option value="reinhard">reinhard</option>
              <option value="mobius">mobius</option>
            </select>
          </div>
        )}
      </div>

      {/* Dual Pane: Source 16:9 Interactive Crop Editor + Live 9:16 Safe-Zone Canvas */}
      <div className="grid min-w-0 grid-cols-1 gap-4 lg:grid-cols-[minmax(0,1.5fr)_minmax(190px,0.7fr)]">
        <div className="min-w-0 space-y-2">
          <div className="flex items-center justify-between gap-2 text-[11.5px] text-[var(--muted)]">
            <span>{t.srcLabel}</span>
            <div className="flex items-center gap-2">
              <input
                type="range"
                min={0}
                max={Math.max(duration, 0.1)}
                step={0.1}
                value={Math.min(timestamp, Math.max(0, duration - 0.05))}
                disabled={!info}
                onChange={(e) => setTimestamp(Number(e.target.value))}
                className="w-24 accent-[#ee455c]"
              />
              <span className="x1t-num w-10 text-right">{timestamp.toFixed(1)}s</span>
              <button
                type="button"
                disabled={!inputPath || busyFrame}
                onClick={() => void handleRefreshFrame()}
                className="inline-flex h-6 items-center gap-1 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 text-[11px] text-[var(--text2)] hover:text-[var(--text)] disabled:opacity-45"
              >
                <RefreshCw className={`h-3 w-3 ${busyFrame ? "animate-spin" : ""}`} />
                <span>{t.refreshFrame}</span>
              </button>
            </div>
          </div>

          <div
            ref={stageRef}
            onPointerMove={onMoveDrag}
            onPointerUp={endDrag}
            onPointerCancel={endDrag}
            className="relative aspect-video w-full select-none overflow-hidden rounded-[10px] border border-[var(--border)] bg-black touch-none"
          >
            {frameUrl ? (
              <img
                src={frameUrl}
                alt="Source frame for crop editing"
                draggable={false}
                className="h-full w-full object-fill pointer-events-none"
              />
            ) : (
              <div className="flex h-full w-full items-center justify-center text-[12px] text-[var(--muted)]">
                16:9 preview
              </div>
            )}

            {/* Gameplay Box (Cyan Dashed) */}
            <div
              style={{
                left: `${gameplay.x * 100}%`,
                top: `${gameplay.y * 100}%`,
                width: `${gameplay.w * 100}%`,
                height: `${gameplay.h * 100}%`,
              }}
              onPointerDown={(e) => startDrag("gameplay", "move", e)}
              className="absolute cursor-move border-2 border-dashed border-cyan-300/90 bg-cyan-300/10"
            >
              <span className="pointer-events-none absolute left-1 top-1 rounded bg-black/75 px-1.5 py-0.5 text-[9.5px] font-semibold uppercase text-cyan-200">
                Gameplay
              </span>
              <span
                onPointerDown={(e) => startDrag("gameplay", "resize", e)}
                title="Resize gameplay box"
                className="absolute bottom-0 right-0 h-3.5 w-3.5 cursor-se-resize rounded-tl bg-cyan-300"
              />
            </div>

            {/* Facecam Box (Crimson Solid) */}
            {mode === "splitFacecam" && (
              <div
                style={{
                  left: `${facecam.x * 100}%`,
                  top: `${facecam.y * 100}%`,
                  width: `${facecam.w * 100}%`,
                  height: `${facecam.h * 100}%`,
                }}
                onPointerDown={(e) => startDrag("facecam", "move", e)}
                className="absolute cursor-move border-2 border-[#ee455c] bg-[#ee455c]/15"
              >
                <span className="pointer-events-none absolute left-1 top-1 rounded bg-black/80 px-1.5 py-0.5 text-[9.5px] font-semibold uppercase text-[#ee455c]">
                  Facecam
                </span>
                <span
                  onPointerDown={(e) => startDrag("facecam", "resize", e)}
                  title="Resize facecam box"
                  className="absolute bottom-0 right-0 h-3.5 w-3.5 cursor-se-resize rounded-tl bg-[#ee455c]"
                />
              </div>
            )}
          </div>
        </div>

        <div className="flex min-w-0 flex-col items-center space-y-2">
          <span className="w-full text-[11.5px] text-[var(--muted)]">{t.outLabel}</span>
          <canvas
            ref={canvasRef}
            width={270}
            height={480}
            className="w-full max-w-[230px] rounded-[10px] border border-[var(--border)] bg-black"
          />
          <p className="text-center text-[10.5px] text-[var(--muted)]">{t.safeNote}</p>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-3">
        <button
          type="button"
          disabled={!inputPath || busyQueue}
          onClick={() => void handleQueue()}
          className="x1t-t-surface x1t-press x1t-cta inline-flex min-h-[38px] items-center gap-2 rounded-[9px] bg-[#ee455c] px-4 text-[13px] font-semibold text-white hover:bg-[#e5384f] disabled:opacity-50"
        >
          <Layers className="h-4 w-4" />
          <span>{t.queueBtn}</span>
        </button>
      </div>
    </div>
  );
}
