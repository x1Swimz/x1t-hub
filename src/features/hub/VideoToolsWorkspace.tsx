"use client";

import { memo, useCallback, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Captions,
  FolderOpen,
  Layers,
  Link2,
  Scissors,
  Upload,
  Volume2,
  Wrench,
} from "lucide-react";
import {
  queueBaseName,
  WORKFLOW_PRESETS,
  type FacecamCrop,
  type JobKind,
  type WhisperRuntimeStatus,
  type WorkflowWatcherStatus,
} from "@/features/hub/batchQueue";
import { useHandoff } from "@/features/hub/handoff";
import { getTauri, invoke } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";

type VideoToolTab = "loudness" | "trim" | "reframe" | "subtitle" | "chain";

const VIDEO_EXTS = /\.(mp4|mkv|mov|webm|m4v|avi|ts)$/i;

const FACECAM_PRESETS: Record<string, FacecamCrop | null> = {
  none: null,
  "top-left": { x: 24, y: 24, w: 380, h: 220 },
  "top-right": { x: 1516, y: 24, w: 380, h: 220 },
  "bottom-left": { x: 24, y: 836, w: 380, h: 220 },
  "bottom-right": { x: 1516, y: 836, w: 380, h: 220 },
  custom: { x: 1500, y: 40, w: 380, h: 220 },
};

const COPY = {
  en: {
    title: "Video Tools",
    badge: "FFmpeg · Local",
    subtitle:
      "Queue loudness normalization, lossless trim/split, 9:16 reframe, subtitles, and watch-folder chains.",
    dropBanner: "Drop video files anywhere in this view to enqueue with the active tool.",
    dropActive: "Release to enqueue video(s) with the active tool",
    tabs: {
      loudness: "Loudness (LUFS)",
      trim: "Lossless Trim",
      reframe: "9:16 Reframe",
      subtitle: "Subtitles",
      chain: "Watch Chain",
    },
    lufsDesc: "Normalize audio loudness for YouTube/TikTok delivery (-14 LUFS target).",
    lufsFast: "Fast 1-pass (default: accurate 2-pass)",
    lufsCta: "Pick Videos & Queue LUFS",
    trimDesc: "Cut a segment or split evenly without re-encoding video/audio streams.",
    trimStart: "Start time",
    trimEnd: "End time",
    splitParts: "Split parts (2–100, optional)",
    trimCta: "Pick Videos & Queue Lossless",
    errSplit: "Split parts must be a number between 2 and 100.",
    reframeDesc: "Convert horizontal gameplay into vertical 9:16 with optional facecam overlay.",
    facecamLabel: "Facecam layout",
    reframeCta: "Pick Videos & Queue 9:16",
    errCrop: "Facecam width and height must be greater than 0.",
    subDesc: "Generate Thai/English SRT subtitles locally via whisper-cli.exe and optional burn-in.",
    pickModel: "Pick Model",
    modelMissing: "Model missing — pick local ggml-*.bin",
    whisperMissing: "Place whisper-cli.exe in ~/.x1t-hub/whisper or PATH.",
    subLang: "Language",
    burnIn: "Burn-in subtitles",
    thaiFont: "Font name",
    subCta: "Pick Videos & Queue Subtitles",
    chainDesc: "Run multi-step processing pipelines automatically or watch a folder for new clips.",
    presetLabel: "Workflow preset",
    chainCta: "Pick Videos & Queue Chain",
    watchEnable: "Enable Watch Folder",
    watchNone: "No folder selected",
    pickFolder: "Pick Folder",
  },
  th: {
    title: "เครื่องมือวิดีโอ",
    badge: "FFmpeg · Local",
    subtitle:
      "ส่งงานปรับเสียง LUFS, ตัด/แบ่งแบบไม่เข้ารหัสใหม่, จัดเฟรม 9:16, ทำซับไตเติล และเฝ้าโฟลเดอร์อัตโนมัติ",
    dropBanner: "ลากไฟล์วิดีโอมาวางในหน้านี้เพื่อส่งเข้าคิวด้วยเครื่องมือที่เลือกอยู่",
    dropActive: "ปล่อยเพื่อส่งวิดีโอเข้าคิวด้วยเครื่องมือที่เลือก",
    tabs: {
      loudness: "Loudness (LUFS)",
      trim: "Lossless Trim",
      reframe: "9:16 Reframe",
      subtitle: "Subtitles",
      chain: "Watch Chain",
    },
    lufsDesc: "ปรับระดับความดังเสียงให้เหมาะกับ TikTok / YouTube (-14 LUFS)",
    lufsFast: "Fast 1-pass (ค่าเริ่มต้น: 2-pass แม่นยำกว่า)",
    lufsCta: "เลือกวิดีโอและเข้าคิว LUFS",
    trimDesc: "ตัดช่วงเวลาหรือแบ่งไฟล์เท่าๆ กันแบบไม่เข้ารหัสใหม่",
    trimStart: "เวลาเริ่มต้น",
    trimEnd: "เวลาสิ้นสุด",
    splitParts: "จำนวนส่วนที่แบ่ง (2–100, ไม่บังคับ)",
    trimCta: "เลือกวิดีโอและเข้าคิว Lossless",
    errSplit: "จำนวนส่วนที่แบ่งต้องอยู่ระหว่าง 2 ถึง 100",
    reframeDesc: "แปลงวิดีโอแนวนอนเป็นแนวตั้ง 9:16 พร้อมตัวเลือกวางกรอบ Facecam",
    facecamLabel: "ตำแหน่ง Facecam",
    reframeCta: "เลือกวิดีโอและเข้าคิว 9:16",
    errCrop: "ความกว้างและความสูงของ Facecam ต้องมากกว่า 0",
    subDesc: "สร้างซับไตเติล SRT ภาษาไทย/อังกฤษด้วย whisper-cli.exe บนเครื่อง พร้อมตัวเลือกฝังซับ",
    pickModel: "เลือกโมเดล",
    modelMissing: "ไม่พบโมเดล — กรุณาเลือกไฟล์ ggml-*.bin",
    whisperMissing: "วางไฟล์ whisper-cli.exe ใน ~/.x1t-hub/whisper หรือ PATH",
    subLang: "ภาษา",
    burnIn: "ฝังซับลงวิดีโอ (Burn-in)",
    thaiFont: "ชื่อฟอนต์",
    subCta: "เลือกวิดีโอและเข้าคิวซับ",
    chainDesc: "รันงานต่อกันหลายขั้นตอนอัตโนมัติ หรือเฝ้าโฟลเดอร์เพื่อรับไฟล์ใหม่ทันที",
    presetLabel: "ชุดขั้นตอน (Preset)",
    chainCta: "เลือกวิดีโอและเข้าคิว Chain",
    watchEnable: "เปิดใช้ Watch Folder",
    watchNone: "ยังไม่ได้เลือกโฟลเดอร์",
    pickFolder: "เลือกโฟลเดอร์",
  },
} as const;

export interface VideoToolsWorkspaceProps {
  lang: Lang;
  active?: boolean;
  onEnqueueTool: (paths: string[], kind: JobKind) => Promise<number>;
  onPickAndEnqueueTool: (kind: JobKind) => Promise<number>;
  onEnqueued?: (count: number) => void;
}

function VideoToolsWorkspaceInner({
  lang,
  active = true,
  onEnqueueTool,
  onPickAndEnqueueTool,
  onEnqueued,
}: VideoToolsWorkspaceProps) {
  const t = COPY[lang];
  const [toolTab, setToolTab] = useState<VideoToolTab>("loudness");
  const [toolErr, setToolErr] = useState<string | null>(null);
  const [dragActive, setDragActive] = useState(false);

  const [lufsFast, setLufsFast] = useState(false);
  const [trimStart, setTrimStart] = useState("00:00:00");
  const [trimEnd, setTrimEnd] = useState("00:00:15");
  const [splitParts, setSplitParts] = useState("");
  const [camPreset, setCamPreset] = useState("none");
  const [camCrop, setCamCrop] = useState<FacecamCrop>({ x: 1500, y: 40, w: 380, h: 220 });

  const [chainPreset, setChainPreset] = useState("tiktok_full");
  const [watchFolder, setWatchFolder] = useState("");
  const [watchEnabled, setWatchEnabled] = useState(false);

  const [subModelPath, setSubModelPath] = useState("");
  const [subLang, setSubLang] = useState("th");
  const [subBurnIn, setSubBurnIn] = useState(false);
  const [subFontName, setSubFontName] = useState("Noto Sans Thai");
  const [whisperStatus, setWhisperStatus] = useState<WhisperRuntimeStatus | null>(null);

  const activeRef = useRef(active);
  activeRef.current = active;

  useHandoff("tools", (payload) => {
    if (payload.tab) {
      setToolTab(payload.tab);
      setToolErr(null);
    }
  });

  useEffect(() => {
    if (!getTauri()) return;
    invoke<WorkflowWatcherStatus>("workflow_watcher_status")
      .then((st) => {
        setWatchEnabled(st.enabled);
        setWatchFolder(st.folder);
        if (st.preset && WORKFLOW_PRESETS[st.preset]) setChainPreset(st.preset);
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (!getTauri()) return;
    let alive = true;
    invoke<WhisperRuntimeStatus>("check_whisper_status", {
      modelPath: subModelPath || null,
      whisperBin: null,
    })
      .then((st) => {
        if (!alive) return;
        setWhisperStatus(st);
        if (!subModelPath && st.model_path) setSubModelPath(st.model_path);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [subModelPath]);

  const buildCurrentJobKind = useCallback((): { kind: JobKind | null; error: string | null } => {
    switch (toolTab) {
      case "loudness":
        return { kind: { kind: "loudness", fast: lufsFast }, error: null };
      case "trim": {
        const rawSplit = splitParts.trim();
        if (rawSplit !== "") {
          const n = Number.parseInt(rawSplit, 10);
          if (!Number.isFinite(n) || n < 2 || n > 100) {
            return { kind: null, error: t.errSplit };
          }
          return {
            kind: { kind: "trim", start: null, end: null, split_parts: n },
            error: null,
          };
        }
        return {
          kind: {
            kind: "trim",
            start: trimStart.trim() || null,
            end: trimEnd.trim() || null,
            split_parts: null,
          },
          error: null,
        };
      }
      case "reframe": {
        if (camPreset !== "none" && (camCrop.w <= 0 || camCrop.h <= 0)) {
          return { kind: null, error: t.errCrop };
        }
        return {
          kind: { kind: "reframe", facecam: camPreset === "none" ? null : camCrop },
          error: null,
        };
      }
      case "subtitle":
        return {
          kind: {
            kind: "subtitle",
            config: {
              model_path: subModelPath,
              whisper_bin: null,
              language: subLang,
              burn_in: subBurnIn,
              font_name: subBurnIn && subFontName.trim() ? subFontName.trim() : null,
              fonts_dir: null,
            },
          },
          error: null,
        };
      case "chain":
        return {
          kind: {
            kind: "workflow",
            steps: WORKFLOW_PRESETS[chainPreset].steps,
          },
          error: null,
        };
    }
  }, [
    toolTab,
    lufsFast,
    splitParts,
    trimStart,
    trimEnd,
    camPreset,
    camCrop,
    subModelPath,
    subLang,
    subBurnIn,
    subFontName,
    chainPreset,
    t.errSplit,
    t.errCrop,
  ]);

  const submitPick = async () => {
    const built = buildCurrentJobKind();
    if (!built.kind) {
      setToolErr(built.error);
      return;
    }
    setToolErr(null);
    try {
      const count = await onPickAndEnqueueTool(built.kind);
      if (count > 0) onEnqueued?.(count);
    } catch (err) {
      setToolErr(err instanceof Error ? err.message : String(err));
    }
  };

  const buildKindRef = useRef(buildCurrentJobKind);
  buildKindRef.current = buildCurrentJobKind;
  const onEnqueueRef = useRef(onEnqueueTool);
  onEnqueueRef.current = onEnqueueTool;
  const onEnqueuedRef = useRef(onEnqueued);
  onEnqueuedRef.current = onEnqueued;

  // Scoped drag-and-drop so dropping onto Video Tools queues directly into the active sub-tab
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
        const videos = (payload.paths ?? []).filter((p) => VIDEO_EXTS.test(p));
        if (!videos.length) return;
        const built = buildKindRef.current();
        if (!built.kind) {
          setToolErr(built.error);
          return;
        }
        setToolErr(null);
        void onEnqueueRef
          .current(videos, built.kind)
          .then((count) => {
            if (count > 0) onEnqueuedRef.current?.(count);
          })
          .catch((err) => setToolErr(err instanceof Error ? err.message : String(err)));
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
  }, []);

  useEffect(() => {
    if (!active) setDragActive(false);
  }, [active]);

  const syncWatcher = async (nextEnabled: boolean, nextFolder: string, nextPreset: string) => {
    setToolErr(null);
    try {
      const st = await invoke<WorkflowWatcherStatus>("workflow_watcher_set", {
        enabled: nextEnabled,
        folder: nextFolder,
        preset: nextPreset,
      });
      setWatchEnabled(st.enabled);
      setWatchFolder(st.folder);
    } catch (err) {
      setToolErr(err instanceof Error ? err.message : String(err));
    }
  };

  const pickWatchFolder = async () => {
    const picked = await invoke<string | null>("pick_folder", {
      current: watchFolder || null,
    });
    if (picked) {
      setWatchFolder(picked);
      if (watchEnabled) {
        await syncWatcher(true, picked, chainPreset);
      }
    }
  };

  const subTabs: Array<{ id: VideoToolTab; label: string; Icon: typeof Volume2 }> = [
    { id: "loudness", label: t.tabs.loudness, Icon: Volume2 },
    { id: "trim", label: t.tabs.trim, Icon: Scissors },
    { id: "reframe", label: t.tabs.reframe, Icon: Layers },
    { id: "subtitle", label: t.tabs.subtitle, Icon: Captions },
    { id: "chain", label: t.tabs.chain, Icon: Link2 },
  ];

  return (
    <div className="mx-auto flex max-w-[1180px] flex-col gap-[var(--x1t-gap)] p-[var(--x1t-pad)] text-[var(--text)]">
      {/* Header Row */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border)] pb-4">
        <div className="flex items-center gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[#e5384f]">
            <Wrench className="h-4 w-4" strokeWidth={1.75} />
          </div>
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-xl font-semibold tracking-tight text-[var(--text)]">{t.title}</h1>
              <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--text2)]">
                {t.badge}
              </span>
            </div>
            <p className="x1t-t-xs mt-0.5 text-[var(--muted)]">{t.subtitle}</p>
          </div>
        </div>
      </div>

      {/* Horizontal Sub-Tab Bar */}
      <div
        role="tablist"
        aria-label={t.title}
        className="flex flex-wrap items-center gap-1.5 rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-1.5"
      >
        {subTabs.map(({ id, label, Icon }) => {
          const selected = toolTab === id;
          return (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={selected}
              onClick={() => {
                setToolTab(id);
                setToolErr(null);
              }}
              className={`x1t-t-surface x1t-press x1t-t-xs inline-flex min-h-[var(--x1t-ctrl-h)] flex-1 items-center justify-center gap-1.5 whitespace-nowrap rounded-[8px] border px-3 font-medium ${
                selected
                  ? "border-[#e5384f] bg-[#c8283f] text-white"
                  : "border-transparent text-[var(--text2)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
              }`}
            >
              <Icon className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
              <span>{label}</span>
            </button>
          );
        })}
      </div>

      {/* Scoped Drop Banner */}
      <div
        className={`x1t-t-surface flex items-center gap-2.5 rounded-[10px] border border-dashed px-4 py-2.5 text-[12px] ${
          dragActive
            ? "border-[#e5384f] bg-[rgba(229,56,79,0.1)] text-[var(--text)]"
            : "border-[var(--border-strong)] bg-[var(--panel)]/60 text-[var(--muted)]"
        }`}
      >
        <Upload
          className={`h-4 w-4 shrink-0 ${dragActive ? "text-[#e5384f]" : "text-[var(--muted)]"}`}
        />
        <span>{dragActive ? t.dropActive : t.dropBanner}</span>
      </div>

      {/* Active Tool Panel */}
      <section className="rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-5">
        {toolTab === "loudness" && (
          <div className="space-y-4">
            <p className="x1t-t-sm text-[var(--text2)]">{t.lufsDesc}</p>
            <label className="flex cursor-pointer items-center gap-2.5 text-[13px] text-[var(--text)]">
              <input
                type="checkbox"
                checked={lufsFast}
                onChange={(e) => setLufsFast(e.target.checked)}
                className="accent-[#c8283f]"
              />
              <span>{t.lufsFast}</span>
            </label>
            <div className="pt-1">
              <button
                type="button"
                onClick={() => void submitPick()}
                className="x1t-t-surface x1t-press x1t-cta inline-flex min-h-[40px] items-center gap-2 rounded-[9px] bg-[#c8283f] px-4 text-[13px] font-semibold text-white hover:bg-[#e5384f]"
              >
                <Volume2 className="h-4 w-4" />
                <span>{t.lufsCta}</span>
              </button>
            </div>
          </div>
        )}

        {toolTab === "trim" && (
          <div className="space-y-4">
            <p className="x1t-t-sm text-[var(--text2)]">{t.trimDesc}</p>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              <label className="space-y-1.5">
                <span className="block text-[11.5px] font-medium text-[var(--muted)]">
                  {t.trimStart}
                </span>
                <input
                  value={trimStart}
                  onChange={(e) => setTrimStart(e.target.value)}
                  placeholder="00:00:00"
                  disabled={splitParts.trim() !== ""}
                  className="x1t-num min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#e5384f] disabled:opacity-45"
                />
              </label>
              <label className="space-y-1.5">
                <span className="block text-[11.5px] font-medium text-[var(--muted)]">
                  {t.trimEnd}
                </span>
                <input
                  value={trimEnd}
                  onChange={(e) => setTrimEnd(e.target.value)}
                  placeholder="00:00:15"
                  disabled={splitParts.trim() !== ""}
                  className="x1t-num min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#e5384f] disabled:opacity-45"
                />
              </label>
              <label className="space-y-1.5">
                <span className="block text-[11.5px] font-medium text-[var(--muted)]">
                  {t.splitParts}
                </span>
                <input
                  value={splitParts}
                  onChange={(e) => setSplitParts(e.target.value)}
                  placeholder="e.g. 3"
                  type="number"
                  min={2}
                  max={100}
                  className="x1t-num min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#e5384f]"
                />
              </label>
            </div>
            <div className="pt-1">
              <button
                type="button"
                onClick={() => void submitPick()}
                className="x1t-t-surface x1t-press x1t-cta inline-flex min-h-[40px] items-center gap-2 rounded-[9px] bg-[#c8283f] px-4 text-[13px] font-semibold text-white hover:bg-[#e5384f]"
              >
                <Scissors className="h-4 w-4" />
                <span>{t.trimCta}</span>
              </button>
            </div>
          </div>
        )}

        {toolTab === "reframe" && (
          <div className="space-y-4">
            <p className="x1t-t-sm text-[var(--text2)]">{t.reframeDesc}</p>
            <div className="max-w-[360px] space-y-1.5">
              <label
                htmlFor="vtools-cam-preset"
                className="block text-[11.5px] font-medium text-[var(--muted)]"
              >
                {t.facecamLabel}
              </label>
              <select
                id="vtools-cam-preset"
                value={camPreset}
                onChange={(e) => {
                  const next = e.target.value;
                  setCamPreset(next);
                  const preset = FACECAM_PRESETS[next];
                  if (preset) setCamCrop(preset);
                }}
                className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#e5384f]"
              >
                <option value="none">No Facecam (center only)</option>
                <option value="top-left">Facecam: Top-Left</option>
                <option value="top-right">Facecam: Top-Right</option>
                <option value="bottom-left">Facecam: Bottom-Left</option>
                <option value="bottom-right">Facecam: Bottom-Right</option>
                <option value="custom">Facecam: Custom Crop</option>
              </select>
            </div>

            {camPreset !== "none" && (
              <div className="grid max-w-[460px] grid-cols-2 gap-2.5 sm:grid-cols-4">
                {(["x", "y", "w", "h"] as const).map((field) => (
                  <label key={field} className="space-y-1">
                    <span className="block text-[11px] font-medium uppercase text-[var(--muted)]">
                      {field}
                    </span>
                    <input
                      type="number"
                      min={0}
                      value={camCrop[field]}
                      onChange={(e) =>
                        setCamCrop((prev) => ({
                          ...prev,
                          [field]: Math.max(0, Number.parseInt(e.target.value || "0", 10) || 0),
                        }))
                      }
                      className="x1t-num min-h-[36px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[12.5px] text-[var(--text)] outline-none focus:border-[#e5384f]"
                    />
                  </label>
                ))}
              </div>
            )}

            <div className="pt-1">
              <button
                type="button"
                onClick={() => void submitPick()}
                className="x1t-t-surface x1t-press x1t-cta inline-flex min-h-[40px] items-center gap-2 rounded-[9px] bg-[#c8283f] px-4 text-[13px] font-semibold text-white hover:bg-[#e5384f]"
              >
                <Layers className="h-4 w-4" />
                <span>{t.reframeCta}</span>
              </button>
            </div>
          </div>
        )}

        {toolTab === "subtitle" && (
          <div className="space-y-4">
            <p className="x1t-t-sm text-[var(--text2)]">{t.subDesc}</p>
            <div className="flex flex-wrap items-center gap-2">
              <span
                title={subModelPath}
                className={`min-w-0 flex-1 truncate rounded-[8px] border px-3 py-2 text-[12px] ${
                  whisperStatus?.model_exists
                    ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
                    : "border-amber-500/30 bg-amber-500/10 text-amber-300"
                }`}
              >
                {whisperStatus?.model_exists ? queueBaseName(subModelPath) : t.modelMissing}
              </span>
              <button
                type="button"
                onClick={async () => {
                  const picked = await invoke<string | null>("pick_whisper_model");
                  if (picked) setSubModelPath(picked);
                }}
                className="x1t-t-surface x1t-press min-h-[38px] shrink-0 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[12px] font-medium text-[var(--text)] hover:border-[var(--border-strong)]"
              >
                {t.pickModel}
              </button>
            </div>

            {whisperStatus && !whisperStatus.binary_path && (
              <p className="flex items-center gap-1.5 text-[12px] text-amber-300">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                <span>{t.whisperMissing}</span>
              </p>
            )}

            <div className="flex flex-wrap items-center gap-4">
              <label className="flex items-center gap-2 text-[12.5px] text-[var(--text2)]">
                <span>{t.subLang}</span>
                <select
                  value={subLang}
                  onChange={(e) => setSubLang(e.target.value)}
                  className="min-h-[36px] rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[12.5px] text-[var(--text)] outline-none focus:border-[#e5384f]"
                >
                  <option value="th">Thai (th)</option>
                  <option value="auto">Auto</option>
                  <option value="en">English (en)</option>
                </select>
              </label>

              <label className="flex cursor-pointer items-center gap-2 text-[12.5px] text-[var(--text)]">
                <input
                  type="checkbox"
                  checked={subBurnIn}
                  onChange={(e) => setSubBurnIn(e.target.checked)}
                  className="accent-[#c8283f]"
                />
                <span>{t.burnIn}</span>
              </label>

              {subBurnIn && (
                <input
                  value={subFontName}
                  onChange={(e) => setSubFontName(e.target.value)}
                  placeholder={t.thaiFont}
                  aria-label={t.thaiFont}
                  className="min-h-[36px] min-w-[180px] rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[12.5px] text-[var(--text)] outline-none focus:border-[#e5384f]"
                />
              )}
            </div>

            <div className="pt-1">
              <button
                type="button"
                onClick={() => void submitPick()}
                className="x1t-t-surface x1t-press x1t-cta inline-flex min-h-[40px] items-center gap-2 rounded-[9px] bg-[#c8283f] px-4 text-[13px] font-semibold text-white hover:bg-[#e5384f]"
              >
                <Captions className="h-4 w-4" />
                <span>{t.subCta}</span>
              </button>
            </div>
          </div>
        )}

        {toolTab === "chain" && (
          <div className="space-y-4">
            <p className="x1t-t-sm text-[var(--text2)]">{t.chainDesc}</p>
            <div className="max-w-[460px] space-y-1.5">
              <label
                htmlFor="vtools-chain-preset"
                className="block text-[11.5px] font-medium text-[var(--muted)]"
              >
                {t.presetLabel}
              </label>
              <select
                id="vtools-chain-preset"
                value={chainPreset}
                onChange={(e) => {
                  const next = e.target.value;
                  setChainPreset(next);
                  if (watchEnabled) {
                    void syncWatcher(true, watchFolder, next);
                  }
                }}
                className="min-h-[38px] w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[13px] text-[var(--text)] outline-none focus:border-[#e5384f]"
              >
                {Object.entries(WORKFLOW_PRESETS).map(([id, p]) => (
                  <option key={id} value={id}>
                    {p.label}
                  </option>
                ))}
              </select>
            </div>

            <div className="flex flex-wrap items-center gap-3 rounded-[10px] border border-[var(--border)] bg-[var(--raised)]/60 p-3">
              <label className="flex shrink-0 cursor-pointer items-center gap-2 text-[12.5px] font-medium text-[var(--text)]">
                <input
                  type="checkbox"
                  checked={watchEnabled}
                  onChange={(e) => void syncWatcher(e.target.checked, watchFolder, chainPreset)}
                  className="accent-[#c8283f]"
                />
                <span>{t.watchEnable}</span>
              </label>
              <span
                title={watchFolder}
                className="min-w-0 flex-1 truncate text-[12px] text-[var(--muted)]"
              >
                {watchFolder || t.watchNone}
              </span>
              <button
                type="button"
                onClick={() => void pickWatchFolder()}
                className="x1t-t-surface x1t-press inline-flex min-h-[34px] shrink-0 items-center gap-1.5 rounded-[7px] border border-[var(--border)] bg-[var(--panel)] px-3 text-[12px] font-medium text-[var(--text2)] hover:text-[var(--text)]"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                <span>{t.pickFolder}</span>
              </button>
            </div>

            <div className="pt-1">
              <button
                type="button"
                onClick={() => void submitPick()}
                className="x1t-t-surface x1t-press x1t-cta inline-flex min-h-[40px] items-center gap-2 rounded-[9px] bg-[#c8283f] px-4 text-[13px] font-semibold text-white hover:bg-[#e5384f]"
              >
                <Link2 className="h-4 w-4" />
                <span>{t.chainCta}</span>
              </button>
            </div>
          </div>
        )}

        {toolErr && (
          <div
            role="alert"
            className="mt-4 flex items-start gap-2 rounded-[8px] border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-200"
          >
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
            <span>{toolErr}</span>
          </div>
        )}
      </section>
    </div>
  );
}

export const VideoToolsWorkspace = memo(VideoToolsWorkspaceInner);
