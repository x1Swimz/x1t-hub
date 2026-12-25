"use client";

import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  FileVideo,
  Gauge,
  Minimize2,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import {
  enqueueTargetCompress,
  getTauri,
  invoke,
  previewCompressPlan,
  probeCompressFiles,
  type CompressFileSummary,
  type CompressFormat,
  type CompressPlan,
  type CompressPriority,
  type QualityMode,
  type TargetCompressRequest,
} from "@/lib/tauri";
import type { Lang } from "@/lib/theme";

const VIDEO_EXTS = /\.(mp4|mkv|mov|webm|m4v|avi|ts)$/i;

const TARGET_PRESETS: Array<{ mb: number; label: string; tipEn?: string; tipTh?: string }> = [
  { mb: 8, label: "8 MB" },
  { mb: 10, label: "10 MB", tipEn: "Discord Free", tipTh: "Discord ฟรี" },
  { mb: 25, label: "25 MB" },
  { mb: 50, label: "50 MB", tipEn: "Nitro Basic", tipTh: "Nitro Basic" },
  { mb: 100, label: "100 MB" },
];

const FORMAT_OPTIONS: Array<{ value: CompressFormat; label: string }> = [
  { value: "mp4Av1", label: "MP4 (AV1)" },
  { value: "mp4H264", label: "MP4 (H.264)" },
  { value: "webmAv1", label: "WebM (AV1)" },
  { value: "gif", label: "GIF" },
];

const COPY = {
  en: {
    title: "Target Size Compress",
    badge: "FFmpeg · Local",
    subtitle: "Compress videos under Discord or custom MB limits with NVENC or 2-Pass CPU.",
    inputTitle: "Input Videos",
    browse: "Browse",
    clearAll: "Clear All",
    dropTitle: "Drop videos here or click Browse",
    dropActive: "Release to add videos",
    dropHint: "MP4, MKV, MOV, WebM — single or batch files",
    probing: "Inspecting video metadata…",
    removeFile: "Remove",
    noAudio: "No audio",
    targetTitle: "Target Size",
    customMb: "Custom MB",
    customMbAria: "Custom target size in megabytes",
    errTargetMb: "Target size must be greater than 0.1 MB.",
    formatEngineTitle: "Format & Engine",
    formatLabel: "Output format",
    engineLabel: "Encoding engine",
    engineFast: "Fast (NVENC)",
    engine2Pass: "2-Pass CPU",
    engineHintFast: "NVENC = fastest hardware encode on RTX GPU.",
    engineHint2Pass: "2-Pass CPU = tightest target-size accuracy.",
    engineHintGif: "GIF always uses palette-based software encoding (max 480p, 12 FPS).",
    optionsTitle: "Advanced Options",
    priorityLabel: "Priority",
    priorityAuto: "Auto",
    prioritySmooth: "Smooth",
    prioritySharp: "Sharp",
    autoDownscale: "Auto-Downscale",
    muteAudio: "Mute Audio (-an)",
    copyDone: "Copy file to clipboard when done",
    skipFirst: "Skip first",
    skipLast: "Skip last",
    secUnit: "s",
    errSkip: "Trim skip values must be 0 or greater.",
    errDuration: (dur: number) =>
      `Remaining duration (${dur.toFixed(1)}s) must be at least 0.5s after trimming.`,
    planTitle: "Live Estimation",
    planEmpty: "Add a video to calculate resolution, bitrate, and estimated output size.",
    planLoading: "Calculating plan…",
    planPreviewing: "Previewing:",
    resFps: "Resolution & FPS",
    videoBitrate: "Video Bitrate",
    audioBitrate: "Audio Bitrate",
    encoder: "Encoder",
    estSize: "Estimated Output Size",
    effDur: "Trimmed Duration",
    srcLabel: "Source",
    ctaSingle: "Add to Render Queue",
    ctaBatch: (n: number) => `Add ${n} Videos to Queue`,
    ctaBusy: "Queueing…",
    enqueuedFeedback: (n: number) =>
      n === 1 ? "Added 1 video to Render Queue." : `Added ${n} videos to Render Queue.`,
    partialSkipFeedback: (skipped: number) =>
      `Skipped ${skipped} file(s) shorter than 0.5s after trim.`,
    dropIgnored: "Only video files (MP4, MKV, MOV, WebM) can be added.",
  },
  th: {
    title: "Target Size Compress",
    badge: "FFmpeg · Local",
    subtitle: "บีบอัดวิดีโอให้ไม่เกินขนาด Discord หรือ MB ที่กำหนด ด้วย NVENC หรือ 2-Pass CPU",
    inputTitle: "ไฟล์วิดีโอต้นฉบับ",
    browse: "เลือกไฟล์",
    clearAll: "ล้างทั้งหมด",
    dropTitle: "ลากวิดีโอมาวางที่นี่ หรือกดเลือกไฟล์",
    dropActive: "ปล่อยเพื่อเพิ่มไฟล์วิดีโอ",
    dropHint: "MP4, MKV, MOV, WebM — รองรับไฟล์เดียวและหลายไฟล์",
    probing: "กำลังอ่านข้อมูลวิดีโอ…",
    removeFile: "ลบ",
    noAudio: "ไม่มีเสียง",
    targetTitle: "ขนาดเป้าหมาย",
    customMb: "กำหนด MB",
    customMbAria: "กำหนดขนาดเป้าหมายเป็นเมกะไบต์",
    errTargetMb: "ขนาดเป้าหมายต้องมากกว่า 0.1 MB",
    formatEngineTitle: "รูปแบบไฟล์และเอนจิน",
    formatLabel: "รูปแบบไฟล์ออก",
    engineLabel: "เอนจินเข้ารหัส",
    engineFast: "Fast (NVENC)",
    engine2Pass: "2-Pass CPU",
    engineHintFast: "NVENC = เร็วที่สุดบนการ์ดจอ RTX",
    engineHint2Pass: "2-Pass CPU = คุมขนาดไฟล์เป้าหมายแม่นยำที่สุด",
    engineHintGif: "GIF ใช้การเข้ารหัสแบบ palette อัตโนมัติ (สูงสุด 480p, 12 FPS)",
    optionsTitle: "ตัวเลือกเพิ่มเติม",
    priorityLabel: "ลำดับความสำคัญ",
    priorityAuto: "Auto",
    prioritySmooth: "Smooth",
    prioritySharp: "Sharp",
    autoDownscale: "ลดความละเอียดอัตโนมัติ (Auto-Downscale)",
    muteAudio: "ปิดเสียง (-an)",
    copyDone: "คัดลอกไฟล์เข้าคลิปบอร์ดเมื่อเสร็จ",
    skipFirst: "ตัดหัว",
    skipLast: "ตัดท้าย",
    secUnit: "วิ",
    errSkip: "ค่าตัดหัว/ท้ายต้องมากกว่าหรือเท่ากับ 0",
    errDuration: (dur: number) =>
      `ความยาวที่เหลือ (${dur.toFixed(1)} วิ) ต้องไม่น้อยกว่า 0.5 วินาทีหลังตัดหัว/ท้าย`,
    planTitle: "ประมาณการผลลัพธ์",
    planEmpty: "เพิ่มไฟล์วิดีโอเพื่อคำนวณความละเอียด บิตเรต และขนาดไฟล์โดยประมาณ",
    planLoading: "กำลังคำนวณแผนการบีบอัด…",
    planPreviewing: "ตัวอย่างจาก:",
    resFps: "ความละเอียด & FPS",
    videoBitrate: "Video Bitrate",
    audioBitrate: "Audio Bitrate",
    encoder: "Encoder",
    estSize: "ขนาดไฟล์โดยประมาณ",
    effDur: "ความยาวหลังตัด",
    srcLabel: "ต้นฉบับ",
    ctaSingle: "Add to Render Queue",
    ctaBatch: (n: number) => `Add ${n} Videos to Queue`,
    ctaBusy: "กำลังเพิ่มเข้าคิว…",
    enqueuedFeedback: (n: number) =>
      n === 1 ? "เพิ่ม 1 วิดีโอเข้า Render Queue แล้ว" : `เพิ่ม ${n} วิดีโอเข้า Render Queue แล้ว`,
    partialSkipFeedback: (skipped: number) =>
      `ข้าม ${skipped} ไฟล์ที่ความยาวเหลือต่ำกว่า 0.5 วินาทีหลังตัด`,
    dropIgnored: "รองรับเฉพาะไฟล์วิดีโอ (MP4, MKV, MOV, WebM)",
  },
} as const;

function formatMb(bytes: number): string {
  const mb = bytes / 1_048_576;
  return mb >= 100 ? `${mb.toFixed(1)} MB` : `${mb.toFixed(2)} MB`;
}

function formatDurationShort(sec: number): string {
  if (!Number.isFinite(sec) || sec <= 0) return "0:00";
  const s = Math.round(sec);
  const m = Math.floor(s / 60);
  const rem = s % 60;
  return `${m}:${String(rem).padStart(2, "0")}`;
}

export interface CompressWorkspaceProps {
  lang: Lang;
  active?: boolean;
  onEnqueued?: (count: number) => void;
}

function CompressWorkspaceInner({ lang, active = true, onEnqueued }: CompressWorkspaceProps) {
  const t = COPY[lang];

  const [files, setFiles] = useState<CompressFileSummary[]>([]);
  const [probing, setProbing] = useState(false);
  const [dragActive, setDragActive] = useState(false);

  const [targetMb, setTargetMb] = useState<number>(10);
  const [customMb, setCustomMb] = useState<string>("");
  const [format, setFormat] = useState<CompressFormat>("mp4Av1");
  const [qualityMode, setQualityMode] = useState<QualityMode>("fastGpu");
  const [priority, setPriority] = useState<CompressPriority>("auto");
  const [autoDownscale, setAutoDownscale] = useState(true);
  const [muteAudio, setMuteAudio] = useState(false);
  const [copyToClipboard, setCopyToClipboard] = useState(false);
  const [skipStartText, setSkipStartText] = useState("0");
  const [skipEndText, setSkipEndText] = useState("0");
  const [optsOpen, setOptsOpen] = useState(true);

  const [plan, setPlan] = useState<CompressPlan | null>(null);
  const [planLoading, setPlanLoading] = useState(false);
  const [planError, setPlanError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<{ kind: "ok" | "err"; text: string } | null>(null);

  const activeRef = useRef(active);
  activeRef.current = active;

  const effectiveTargetMb = useMemo(() => {
    const trimmed = customMb.trim();
    if (trimmed === "") return targetMb;
    const parsed = Number.parseFloat(trimmed);
    return Number.isFinite(parsed) ? parsed : Number.NaN;
  }, [customMb, targetMb]);

  const parsedSkipStart = useMemo(() => {
    const trimmed = skipStartText.trim();
    if (trimmed === "") return 0;
    const val = Number.parseFloat(trimmed);
    return Number.isFinite(val) ? val : Number.NaN;
  }, [skipStartText]);

  const parsedSkipEnd = useMemo(() => {
    const trimmed = skipEndText.trim();
    if (trimmed === "") return 0;
    const val = Number.parseFloat(trimmed);
    return Number.isFinite(val) ? val : Number.NaN;
  }, [skipEndText]);

  const validationError = useMemo(() => {
    if (!Number.isFinite(effectiveTargetMb) || effectiveTargetMb <= 0.1) {
      return t.errTargetMb;
    }
    if (
      !Number.isFinite(parsedSkipStart) ||
      parsedSkipStart < 0 ||
      !Number.isFinite(parsedSkipEnd) ||
      parsedSkipEnd < 0
    ) {
      return t.errSkip;
    }
    if (files.length > 0 && files[0].durationSec > 0) {
      const remaining = files[0].durationSec - parsedSkipStart - parsedSkipEnd;
      if (remaining < 0.5) {
        return t.errDuration(remaining);
      }
    }
    return null;
  }, [effectiveTargetMb, parsedSkipStart, parsedSkipEnd, files, t]);

  const addPaths = useCallback(
    async (paths: string[]) => {
      const videoPaths = paths.filter((p) => VIDEO_EXTS.test(p));
      if (videoPaths.length === 0) {
        if (paths.length > 0) {
          setFeedback({ kind: "err", text: t.dropIgnored });
        }
        return;
      }
      if (!getTauri()) return;
      setProbing(true);
      setFeedback(null);
      try {
        const summaries = await probeCompressFiles(videoPaths);
        setFiles((prev) => {
          const seen = new Set(prev.map((f) => f.path));
          return [...prev, ...summaries.filter((s) => !seen.has(s.path))];
        });
      } catch (err) {
        setFeedback({ kind: "err", text: err instanceof Error ? err.message : String(err) });
      } finally {
        setProbing(false);
      }
    },
    [t.dropIgnored]
  );

  // Scoped Tauri drag-drop listener (only active while Compress tab is visible)
  useEffect(() => {
    const tauri = getTauri();
    if (!tauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    const handlePayload = (payload: { type: string; paths?: string[] }) => {
      if (!activeRef.current) return;
      if (payload.type === "over" || payload.type === "enter") {
        setDragActive(true);
      } else if (payload.type === "leave" || payload.type === "cancel") {
        setDragActive(false);
      } else if (payload.type === "drop") {
        setDragActive(false);
        if (payload.paths?.length) {
          void addPaths(payload.paths);
        }
      }
    };

    const setup = async () => {
      if (tauri.webview?.getCurrentWebview) {
        unlisten = await tauri.webview
          .getCurrentWebview()
          .onDragDropEvent((ev) => handlePayload(ev.payload));
      } else if (tauri.event?.listen) {
        unlisten = await tauri.event.listen<{ type: string; paths?: string[] }>(
          "tauri://drag-drop",
          (ev) => handlePayload(ev.payload)
        );
      }
      if (cancelled && unlisten) unlisten();
    };
    setup().catch(() => {});

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [addPaths]);

  // Clear drag highlight if tab becomes inactive mid-drag
  useEffect(() => {
    if (!active) setDragActive(false);
  }, [active]);

  // Debounced live plan estimation (250ms) with stale-response cancellation guard
  useEffect(() => {
    if (!active || files.length === 0 || validationError || !getTauri()) {
      setPlan(null);
      setPlanError(null);
      setPlanLoading(false);
      return;
    }
    const first = files[0];
    let cancelled = false;
    setPlanLoading(true);
    const timer = window.setTimeout(() => {
      const req: TargetCompressRequest = {
        inputPath: first.path,
        outputPath: null,
        targetSizeMb: effectiveTargetMb,
        format,
        qualityMode,
        priority,
        muteAudio,
        skipStartSec: parsedSkipStart > 0 ? parsedSkipStart : null,
        skipEndSec: parsedSkipEnd > 0 ? parsedSkipEnd : null,
        autoDownscale,
        copyToClipboard,
        maxRetries: 2,
      };
      previewCompressPlan(req)
        .then((nextPlan) => {
          if (cancelled) return;
          setPlan(nextPlan);
          setPlanError(null);
        })
        .catch((err) => {
          if (cancelled) return;
          setPlan(null);
          setPlanError(err instanceof Error ? err.message : String(err));
        })
        .finally(() => {
          if (!cancelled) setPlanLoading(false);
        });
    }, 250);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [
    active,
    files,
    validationError,
    effectiveTargetMb,
    format,
    qualityMode,
    priority,
    muteAudio,
    parsedSkipStart,
    parsedSkipEnd,
    autoDownscale,
    copyToClipboard,
  ]);

  const handleBrowse = useCallback(async () => {
    if (!getTauri()) return;
    try {
      const picked = await invoke<string[] | null>("pick_videos");
      if (picked && picked.length > 0) {
        await addPaths(picked);
      }
    } catch (err) {
      setFeedback({ kind: "err", text: err instanceof Error ? err.message : String(err) });
    }
  }, [addPaths]);

  const handleEnqueue = useCallback(async () => {
    if (files.length === 0 || validationError || busy) return;
    setBusy(true);
    setFeedback(null);

    const queuedPaths = new Set<string>();
    const skippedShort: string[] = [];
    let lastError: string | null = null;

    try {
      for (const file of files) {
        if (file.durationSec > 0 && file.durationSec - parsedSkipStart - parsedSkipEnd < 0.5) {
          skippedShort.push(file.name);
          continue;
        }
        try {
          await enqueueTargetCompress({
            inputPath: file.path,
            outputPath: null,
            targetSizeMb: effectiveTargetMb,
            format,
            qualityMode,
            priority,
            muteAudio,
            skipStartSec: parsedSkipStart > 0 ? parsedSkipStart : null,
            skipEndSec: parsedSkipEnd > 0 ? parsedSkipEnd : null,
            autoDownscale,
            copyToClipboard,
            maxRetries: 2,
          });
          queuedPaths.add(file.path);
        } catch (err) {
          lastError = err instanceof Error ? err.message : String(err);
        }
      }

      if (queuedPaths.size > 0) {
        setFiles((prev) => prev.filter((f) => !queuedPaths.has(f.path)));
        onEnqueued?.(queuedPaths.size);
        const parts = [t.enqueuedFeedback(queuedPaths.size)];
        if (skippedShort.length > 0) parts.push(t.partialSkipFeedback(skippedShort.length));
        if (lastError) parts.push(lastError);
        setFeedback({ kind: lastError ? "err" : "ok", text: parts.join(" ") });
      } else {
        setFeedback({
          kind: "err",
          text:
            lastError ??
            (skippedShort.length > 0 ? t.partialSkipFeedback(skippedShort.length) : t.errTargetMb),
        });
      }
    } finally {
      setBusy(false);
    }
  }, [
    files,
    validationError,
    busy,
    parsedSkipStart,
    parsedSkipEnd,
    effectiveTargetMb,
    format,
    qualityMode,
    priority,
    muteAudio,
    autoDownscale,
    copyToClipboard,
    onEnqueued,
    t,
  ]);

  const canEnqueue = files.length > 0 && !validationError && !busy && !probing;
  const firstFile = files[0] ?? null;

  return (
    <div className="mx-auto flex max-w-[1180px] flex-col gap-[var(--x1t-gap)] p-[var(--x1t-pad)] text-[var(--text)]">
      {/* Header Row */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border)] pb-4">
        <div className="flex items-center gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[#e5384f]">
            <Minimize2 className="h-4 w-4" strokeWidth={1.75} />
          </div>
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-xl font-semibold tracking-tight text-[var(--text)]">
                {t.title}
              </h1>
              <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text2)]">
                {t.badge}
              </span>
            </div>
            <p className="x1t-t-xs mt-0.5 text-[var(--muted)]">{t.subtitle}</p>
          </div>
        </div>
      </div>

      {/* Balanced 2-Column Workspace Grid (reuses .x1t-cq-smooth-grid container query) */}
      <div className="x1t-cq-smooth-grid">
        {/* Left / Primary Column */}
        <div className="x1t-cq-smooth-left flex min-w-0 flex-col gap-[var(--x1t-gap)]">
          {/* 1. Input Drop Zone & File List */}
          <section
            aria-label={t.inputTitle}
            className="rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-[var(--x1t-card-pad)]"
          >
            <div className="mb-3 flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <FileVideo className="h-4 w-4 text-[#e5384f]" strokeWidth={1.75} />
                <h2 className="x1t-t-sm font-semibold text-[var(--text)]">{t.inputTitle}</h2>
                {files.length > 0 && (
                  <span className="x1t-num rounded-full border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[11px] font-medium text-[var(--text2)]">
                    {files.length}
                  </span>
                )}
              </div>
              <div className="flex items-center gap-1.5">
                {files.length > 0 && (
                  <button
                    type="button"
                    onClick={() => {
                      setFiles([]);
                      setFeedback(null);
                    }}
                    className="x1t-t-surface x1t-press inline-flex h-7 items-center gap-1 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2 text-[11px] font-medium text-[var(--text2)] hover:border-rose-500/40 hover:text-rose-300"
                  >
                    <Trash2 className="h-3 w-3" />
                    <span>{t.clearAll}</span>
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => void handleBrowse()}
                  className="x1t-t-surface x1t-press inline-flex h-7 items-center gap-1 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[11px] font-medium text-[var(--text)] hover:border-[#e5384f]/50"
                >
                  <Upload className="h-3 w-3" />
                  <span>{t.browse}</span>
                </button>
              </div>
            </div>

            <button
              type="button"
              onClick={() => void handleBrowse()}
              className={`x1t-t-surface flex w-full flex-col items-center justify-center rounded-[10px] border border-dashed px-4 py-5 text-center ${
                dragActive
                  ? "border-[#e5384f] bg-[rgba(229,56,79,0.1)] text-[var(--text)]"
                  : "border-[var(--border-strong)] bg-[var(--raised)]/40 text-[var(--text2)] hover:border-[#e5384f]/55 hover:bg-[var(--raised)]/70"
              }`}
            >
              <Upload
                className={`h-5 w-5 ${dragActive ? "text-[#e5384f]" : "text-[var(--muted)]"}`}
                strokeWidth={1.75}
              />
              <span className="x1t-t-sm mt-2 font-medium text-[var(--text)]">
                {dragActive ? t.dropActive : t.dropTitle}
              </span>
              <span className="x1t-t-xs mt-0.5 text-[var(--muted)]">
                {probing ? t.probing : t.dropHint}
              </span>
            </button>

            {files.length > 0 && (
              <ul className="mt-3 space-y-1.5" role="list">
                {files.map((f) => (
                  <li
                    key={f.path}
                    className="flex items-center justify-between gap-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)]/70 px-3 py-2"
                  >
                    <div className="min-w-0 flex-1">
                      <div
                        title={f.path}
                        className="x1t-t-xs truncate font-medium text-[var(--text)]"
                      >
                        {f.name}
                      </div>
                      <div className="x1t-num mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--text2)]">
                        <span>{formatMb(f.sizeBytes)}</span>
                        <span aria-hidden="true">·</span>
                        <span>{formatDurationShort(f.durationSec)}</span>
                        <span aria-hidden="true">·</span>
                        <span>
                          {f.width}×{f.height} @ {Math.round(f.fps)} FPS
                        </span>
                        {!f.hasAudio && (
                          <>
                            <span aria-hidden="true">·</span>
                            <span className="text-[var(--muted)]">{t.noAudio}</span>
                          </>
                        )}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={() => setFiles((prev) => prev.filter((item) => item.path !== f.path))}
                      aria-label={`${t.removeFile} ${f.name}`}
                      className="x1t-t-surface inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-[6px] text-[var(--muted)] hover:bg-rose-500/15 hover:text-rose-300"
                    >
                      <X className="h-3.5 w-3.5" />
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </section>

          {/* 2. Target Size Card */}
          <section
            aria-label={t.targetTitle}
            className="rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-[var(--x1t-card-pad)]"
          >
            <h2 className="x1t-t-sm mb-3 font-semibold text-[var(--text)]">{t.targetTitle}</h2>
            <div className="flex flex-wrap items-center gap-2">
              {TARGET_PRESETS.map((preset) => {
                const activePreset = customMb.trim() === "" && targetMb === preset.mb;
                const tip = lang === "th" ? preset.tipTh : preset.tipEn;
                return (
                  <button
                    key={preset.mb}
                    type="button"
                    aria-pressed={activePreset}
                    onClick={() => {
                      setCustomMb("");
                      setTargetMb(preset.mb);
                    }}
                    className={`x1t-t-surface x1t-press x1t-num flex min-h-[var(--x1t-ctrl-h)] flex-col items-center justify-center rounded-[8px] border px-3 py-1.5 text-center ${
                      activePreset
                        ? "border-[#e5384f] bg-[#c8283f] text-white"
                        : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
                    }`}
                  >
                    <span className="x1t-t-xs font-semibold leading-tight">{preset.label}</span>
                    {tip && (
                      <span
                        className={`text-[10px] leading-tight ${
                          activePreset ? "text-white/85" : "text-[var(--muted)]"
                        }`}
                      >
                        {tip}
                      </span>
                    )}
                  </button>
                );
              })}

              <div className="flex min-h-[var(--x1t-ctrl-h)] items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 focus-within:border-[#e5384f]">
                <label htmlFor="compress-custom-mb" className="sr-only">
                  {t.customMbAria}
                </label>
                <input
                  id="compress-custom-mb"
                  type="number"
                  min={0.2}
                  step={0.5}
                  value={customMb}
                  onChange={(e) => setCustomMb(e.target.value)}
                  placeholder={t.customMb}
                  className="x1t-num x1t-t-xs w-[86px] bg-transparent text-[var(--text)] placeholder-[var(--muted)] outline-none"
                />
                <span className="text-[11px] font-medium text-[var(--muted)]">MB</span>
              </div>
            </div>
            {customMb.trim() !== "" && (!Number.isFinite(effectiveTargetMb) || effectiveTargetMb <= 0.1) && (
              <p role="alert" className="mt-2 text-[11px] text-rose-300">
                {t.errTargetMb}
              </p>
            )}
          </section>

          {/* 3. Format & Engine Card */}
          <section
            aria-label={t.formatEngineTitle}
            className="rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-[var(--x1t-card-pad)]"
          >
            <h2 className="x1t-t-sm mb-3 font-semibold text-[var(--text)]">
              {t.formatEngineTitle}
            </h2>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div>
                <label
                  htmlFor="compress-format"
                  className="mb-1.5 block text-[11px] font-medium text-[var(--muted)]"
                >
                  {t.formatLabel}
                </label>
                <select
                  id="compress-format"
                  value={format}
                  onChange={(e) => setFormat(e.target.value as CompressFormat)}
                  className="x1t-t-xs min-h-[var(--x1t-ctrl-h)] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[var(--text)] outline-none focus:border-[#e5384f]"
                >
                  {FORMAT_OPTIONS.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      {opt.label}
                    </option>
                  ))}
                </select>
              </div>

              <div>
                <span className="mb-1.5 block text-[11px] font-medium text-[var(--muted)]">
                  {t.engineLabel}
                </span>
                <div
                  role="group"
                  aria-label={t.engineLabel}
                  className="grid min-h-[var(--x1t-ctrl-h)] grid-cols-2 overflow-hidden rounded-[8px] border border-[var(--border)] bg-[var(--raised)]"
                >
                  {(
                    [
                      ["fastGpu", t.engineFast],
                      ["extraQuality2Pass", t.engine2Pass],
                    ] as const
                  ).map(([val, label]) => {
                    const selected = qualityMode === val;
                    return (
                      <button
                        key={val}
                        type="button"
                        aria-pressed={selected}
                        disabled={format === "gif"}
                        onClick={() => setQualityMode(val)}
                        className={`x1t-t-surface x1t-t-xs px-2 font-medium disabled:cursor-not-allowed disabled:opacity-45 ${
                          selected
                            ? "bg-[#c8283f] text-white"
                            : "text-[var(--text2)] hover:text-[var(--text)]"
                        }`}
                      >
                        {label}
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>
            <p className="mt-2.5 text-[11px] text-[var(--muted)]">
              {format === "gif"
                ? t.engineHintGif
                : qualityMode === "fastGpu"
                  ? t.engineHintFast
                  : t.engineHint2Pass}
            </p>
          </section>
        </div>

        {/* Right / Secondary Column */}
        <div className="x1t-cq-smooth-right flex min-w-0 flex-col gap-[var(--x1t-gap)]">
          {/* 1. Advanced Options Card */}
          <section
            aria-label={t.optionsTitle}
            className="rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-[var(--x1t-card-pad)]"
          >
            <button
              type="button"
              aria-expanded={optsOpen}
              onClick={() => setOptsOpen((prev) => !prev)}
              className="flex w-full items-center justify-between gap-2 text-left"
            >
              <span className="x1t-t-sm font-semibold text-[var(--text)]">{t.optionsTitle}</span>
              {optsOpen ? (
                <ChevronDown className="h-4 w-4 text-[var(--muted)]" />
              ) : (
                <ChevronRight className="h-4 w-4 text-[var(--muted)]" />
              )}
            </button>

            {optsOpen && (
              <div className="mt-3 space-y-3 border-t border-[var(--border)] pt-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="x1t-t-xs text-[var(--text2)]">{t.priorityLabel}</span>
                  <div
                    role="group"
                    aria-label={t.priorityLabel}
                    className="flex overflow-hidden rounded-[7px] border border-[var(--border)] bg-[var(--raised)]"
                  >
                    {(
                      [
                        ["auto", t.priorityAuto],
                        ["smoothMotion", t.prioritySmooth],
                        ["sharpPicture", t.prioritySharp],
                      ] as const
                    ).map(([val, label]) => (
                      <button
                        key={val}
                        type="button"
                        aria-pressed={priority === val}
                        onClick={() => setPriority(val)}
                        className={`x1t-t-surface px-2.5 py-1 text-[11px] font-medium ${
                          priority === val
                            ? "bg-[#c8283f] text-white"
                            : "text-[var(--text2)] hover:text-[var(--text)]"
                        }`}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="space-y-2 text-[12px] text-[var(--text2)]">
                  <label className="flex cursor-pointer items-center gap-2">
                    <input
                      type="checkbox"
                      checked={autoDownscale}
                      onChange={(e) => setAutoDownscale(e.target.checked)}
                      className="accent-[#c8283f]"
                    />
                    <span>{t.autoDownscale}</span>
                  </label>
                  <label className="flex cursor-pointer items-center gap-2">
                    <input
                      type="checkbox"
                      checked={muteAudio}
                      onChange={(e) => setMuteAudio(e.target.checked)}
                      className="accent-[#c8283f]"
                    />
                    <span>{t.muteAudio}</span>
                  </label>
                  <label className="flex cursor-pointer items-center gap-2">
                    <input
                      type="checkbox"
                      checked={copyToClipboard}
                      onChange={(e) => setCopyToClipboard(e.target.checked)}
                      className="accent-[#c8283f]"
                    />
                    <span>{t.copyDone}</span>
                  </label>
                </div>

                <div className="grid grid-cols-2 gap-2.5 pt-0.5">
                  <label className="flex items-center justify-between gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1.5 text-[11.5px] text-[var(--text2)] focus-within:border-[#e5384f]">
                    <span className="truncate">{t.skipFirst}</span>
                    <span className="flex shrink-0 items-center gap-1">
                      <input
                        type="number"
                        min={0}
                        step={0.5}
                        value={skipStartText}
                        onChange={(e) => setSkipStartText(e.target.value)}
                        className="x1t-num w-12 bg-transparent text-right text-[var(--text)] outline-none"
                      />
                      <span className="text-[var(--muted)]">{t.secUnit}</span>
                    </span>
                  </label>
                  <label className="flex items-center justify-between gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1.5 text-[11.5px] text-[var(--text2)] focus-within:border-[#e5384f]">
                    <span className="truncate">{t.skipLast}</span>
                    <span className="flex shrink-0 items-center gap-1">
                      <input
                        type="number"
                        min={0}
                        step={0.5}
                        value={skipEndText}
                        onChange={(e) => setSkipEndText(e.target.value)}
                        className="x1t-num w-12 bg-transparent text-right text-[var(--text)] outline-none"
                      />
                      <span className="text-[var(--muted)]">{t.secUnit}</span>
                    </span>
                  </label>
                </div>
              </div>
            )}
          </section>

          {/* 2. Live Estimation Card */}
          <section
            aria-label={t.planTitle}
            className="rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-[var(--x1t-card-pad)]"
          >
            <div className="mb-3 flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Gauge className="h-4 w-4 text-[#e5384f]" strokeWidth={1.75} />
                <h2 className="x1t-t-sm font-semibold text-[var(--text)]">{t.planTitle}</h2>
              </div>
              {planLoading && (
                <span className="text-[11px] text-[var(--muted)]" role="status">
                  {t.planLoading}
                </span>
              )}
            </div>

            {firstFile && files.length > 1 && (
              <p className="mb-2.5 truncate text-[11px] text-[var(--muted)]" title={firstFile.path}>
                {t.planPreviewing} {firstFile.name}
              </p>
            )}

            {validationError ? (
              <div
                role="alert"
                className="flex items-start gap-2 rounded-[8px] border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-[11.5px] text-rose-200"
              >
                <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
                <span>{validationError}</span>
              </div>
            ) : !firstFile ? (
              <p className="rounded-[8px] border border-dashed border-[var(--border)] bg-[var(--raised)]/40 px-3 py-5 text-center text-[11.5px] text-[var(--muted)]">
                {t.planEmpty}
              </p>
            ) : planError ? (
              <div
                role="alert"
                className="rounded-[8px] border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-[11.5px] text-rose-200"
              >
                {planError}
              </div>
            ) : plan ? (
              <div className="space-y-2.5">
                <div className="flex items-baseline justify-between rounded-[9px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-3 py-2.5">
                  <span className="x1t-t-xs font-medium text-[var(--text2)]">{t.estSize}</span>
                  <span className="x1t-num x1t-t-lg font-semibold text-[var(--text)]">
                    ~{plan.estimatedSizeMb.toFixed(1)} MB
                  </span>
                </div>

                <dl className="x1t-num grid grid-cols-2 gap-2 text-[11.5px]">
                  <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)]/60 px-2.5 py-2">
                    <dt className="text-[10.5px] text-[var(--muted)]">{t.resFps}</dt>
                    <dd className="mt-0.5 font-medium text-[var(--text)]">
                      {plan.targetHeight ? `${plan.targetHeight}p` : t.srcLabel}
                      {plan.targetFps ? ` · ${plan.targetFps} FPS` : ""}
                    </dd>
                  </div>
                  <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)]/60 px-2.5 py-2">
                    <dt className="text-[10.5px] text-[var(--muted)]">{t.encoder}</dt>
                    <dd className="mt-0.5 truncate font-medium text-[var(--text)]" title={plan.encoder}>
                      {plan.encoder}
                    </dd>
                  </div>
                  <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)]/60 px-2.5 py-2">
                    <dt className="text-[10.5px] text-[var(--muted)]">{t.videoBitrate}</dt>
                    <dd className="mt-0.5 font-medium text-[var(--text)]">
                      {plan.videoBitrateKbps.toLocaleString()} kbps
                    </dd>
                  </div>
                  <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)]/60 px-2.5 py-2">
                    <dt className="text-[10.5px] text-[var(--muted)]">{t.audioBitrate}</dt>
                    <dd className="mt-0.5 font-medium text-[var(--text)]">
                      {plan.audioBitrateKbps} kbps
                    </dd>
                  </div>
                </dl>

                {(parsedSkipStart > 0 || parsedSkipEnd > 0) && (
                  <div className="x1t-num flex items-center justify-between px-1 text-[11px] text-[var(--text2)]">
                    <span>{t.effDur}</span>
                    <span>{formatDurationShort(plan.effectiveDurationSec)}</span>
                  </div>
                )}

                {plan.warning && (
                  <div
                    role="status"
                    className="flex items-start gap-2 rounded-[8px] border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[11.5px] text-amber-200"
                  >
                    <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
                    <span>{plan.warning}</span>
                  </div>
                )}
              </div>
            ) : (
              <div className="h-[118px] animate-pulse rounded-[8px] bg-[var(--raised)]/60" />
            )}
          </section>

          {/* 3. Primary CTA & Inline Feedback */}
          <div className="space-y-2">
            <button
              type="button"
              disabled={!canEnqueue}
              onClick={() => void handleEnqueue()}
              className="x1t-t-surface x1t-press x1t-cta x1t-t-sm flex min-h-[42px] w-full items-center justify-center gap-2 rounded-[10px] border border-[#e5384f]/60 bg-[#c8283f] px-4 font-semibold text-white hover:bg-[#e5384f] disabled:cursor-not-allowed disabled:opacity-45"
            >
              <Minimize2 className="h-4 w-4" strokeWidth={1.75} />
              <span>
                {busy
                  ? t.ctaBusy
                  : files.length > 1
                    ? t.ctaBatch(files.length)
                    : t.ctaSingle}
              </span>
            </button>

            {feedback && (
              <div
                role={feedback.kind === "err" ? "alert" : "status"}
                className={`flex items-start gap-2 rounded-[8px] border px-3 py-2 text-[11.5px] ${
                  feedback.kind === "ok"
                    ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
                    : "border-rose-500/35 bg-rose-500/10 text-rose-200"
                }`}
              >
                {feedback.kind === "ok" ? (
                  <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                ) : (
                  <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                )}
                <span>{feedback.text}</span>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

export const CompressWorkspace = memo(CompressWorkspaceInner);
