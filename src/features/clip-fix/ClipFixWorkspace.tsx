"use client";

import { memo, useCallback, useEffect, useRef, useState } from "react";
import { AlertTriangle, Clapperboard, Film, FolderOpen, Layers, Sparkles, Upload } from "lucide-react";
import { queueBaseName, type BatchJob } from "@/features/hub/batchQueue";
import { useHandoff } from "@/features/hub/handoff";
import { getTauri, invoke } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";
import { HdrToSdrPanel } from "./HdrToSdrPanel";
import { LoopStudioPanel } from "./LoopStudioPanel";
import { VerticalLayoutPanel } from "./VerticalLayoutPanel";
import {
  getHardwareDiagnostics,
  probeClipFixMedia,
  type HardwareProfile,
  type VideoColorInfo,
} from "./types";

type ClipFixSubTab = "hdr" | "layout" | "loop";
const VIDEO_EXTS = /\.(mp4|mkv|mov|webm|m4v|avi|ts)$/i;

const COPY = {
  en: {
    title: "Clip Fix",
    badge: "v2.1 · Single-Pass",
    subtitle: "HDR-to-SDR tone mapping, 9:16 facecam layouts with safe zones, and GIF/WebP/AVIF exports.",
    browse: "Browse Video",
    dropIdle: "Drop a video file here or click Browse Video",
    dropActive: "Release to load video into Clip Fix",
    probing: "Probing metadata & preview frame…",
    tabs: {
      hdr: "HDR to SDR",
      layout: "9:16 Vertical Layout",
      loop: "GIF / WebP / AVIF Studio",
    },
  },
  th: {
    title: "Clip Fix",
    badge: "v2.1 · Single-Pass",
    subtitle: "แปลงสี HDR เป็น SDR, จัดเฟรม 9:16 พร้อม Safe-Zone และส่งออก GIF/WebP/AVIF สำหรับ Discord",
    browse: "เลือกวิดีโอ",
    dropIdle: "ลากไฟล์วิดีโอมาวางที่นี่ หรือกดเลือกวิดีโอ",
    dropActive: "ปล่อยเพื่อโหลดคลิปเข้า Clip Fix",
    probing: "กำลังอ่านข้อมูลสีและสร้างเฟรมตัวอย่าง…",
    tabs: {
      hdr: "HDR to SDR",
      layout: "9:16 Vertical Layout",
      loop: "GIF / WebP / AVIF Studio",
    },
  },
} as const;

export interface ClipFixWorkspaceProps {
  lang: Lang;
  active?: boolean;
  jobs: BatchJob[];
  onEnqueued?: (count: number) => void;
}

function ClipFixWorkspaceInner({
  lang,
  active = true,
  jobs,
  onEnqueued,
}: ClipFixWorkspaceProps) {
  const t = COPY[lang];
  const [subTab, setSubTab] = useState<ClipFixSubTab>("hdr");
  const [inputPath, setInputPath] = useState<string | null>(null);
  const [info, setInfo] = useState<VideoColorInfo | null>(null);
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [hw, setHw] = useState<HardwareProfile | null>(null);
  const [probing, setProbing] = useState(false);
  const [dragActive, setDragActive] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const activeRef = useRef(active);
  activeRef.current = active;

  useEffect(() => {
    if (!getTauri()) return;
    getHardwareDiagnostics()
      .then(setHw)
      .catch(() => {});
  }, []);

  const loadVideo = useCallback(async (filePath: string) => {
    setError(null);
    setProbing(true);
    setInputPath(filePath);
    try {
      const res = await probeClipFixMedia(filePath, null);
      setInfo(res.info);
      setPreviewUrl(res.previewDataUrl);
    } catch (err) {
      setInfo(null);
      setPreviewUrl(null);
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setProbing(false);
    }
  }, []);

  useHandoff("clipfix", (payload) => {
    if (payload.tab) setSubTab(payload.tab);
    if (payload.filePath) void loadVideo(payload.filePath);
  });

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
        const first = (payload.paths ?? []).find((p) => VIDEO_EXTS.test(p));
        if (first) void loadVideo(first);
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
  }, [loadVideo]);

  useEffect(() => {
    if (!active) setDragActive(false);
  }, [active]);

  const handleBrowse = async () => {
    try {
      const picked = await invoke<string[] | null>("pick_videos");
      if (picked && picked.length > 0) {
        await loadVideo(picked[0]);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const tabs: Array<{ id: ClipFixSubTab; label: string; Icon: typeof Sparkles }> = [
    { id: "hdr", label: t.tabs.hdr, Icon: Sparkles },
    { id: "layout", label: t.tabs.layout, Icon: Layers },
    { id: "loop", label: t.tabs.loop, Icon: Film },
  ];

  return (
    <div className="mx-auto flex max-w-[1180px] flex-col gap-[var(--x1t-gap)] p-[var(--x1t-pad)] text-[var(--text)]">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border)] pb-4">
        <div className="flex items-center gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[10px] border border-[#ee455c]/40 bg-[#ee455c]/15 text-[#ee455c]">
            <Clapperboard className="h-4 w-4" strokeWidth={1.75} />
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

        <button
          type="button"
          onClick={() => void handleBrowse()}
          className="x1t-t-surface x1t-press inline-flex min-h-[var(--x1t-ctrl-h)] items-center gap-1.5 rounded-[9px] border border-[var(--border)] bg-[var(--raised)] px-3.5 text-[12.5px] font-medium text-[var(--text)] hover:border-[#ee455c]/55"
        >
          <FolderOpen className="h-4 w-4 text-[#ee455c]" />
          <span>{t.browse}</span>
        </button>
      </div>

      {/* Drop Zone & Media Metadata Strip */}
      <div
        className={`x1t-t-surface flex flex-wrap items-center justify-between gap-3 rounded-[10px] border border-dashed px-4 py-2.5 text-[12px] ${
          dragActive
            ? "border-[#ee455c] bg-[#ee455c]/10 text-[var(--text)]"
            : "border-[var(--border-strong)] bg-[var(--panel)]/65 text-[var(--muted)]"
        }`}
      >
        <div className="flex min-w-0 items-center gap-2.5">
          <Upload className={`h-4 w-4 shrink-0 ${dragActive ? "text-[#ee455c]" : ""}`} />
          <span className="truncate font-medium text-[var(--text)]">
            {dragActive
              ? t.dropActive
              : probing
                ? t.probing
                : inputPath
                  ? queueBaseName(inputPath)
                  : t.dropIdle}
          </span>
        </div>

        {info && (
          <div className="x1t-num flex flex-wrap items-center gap-2 text-[11px]">
            <span className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[var(--text2)]">
              {info.width}×{info.height} · {info.fps > 0 ? info.fps.toFixed(2) : "?"} fps
            </span>
            <span className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[var(--text2)]">
              {info.durationS.toFixed(1)}s
            </span>
            {info.pixFmt && (
              <span className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[var(--text2)]">
                {info.pixFmt}
              </span>
            )}
            <span
              className={`rounded-[6px] border px-2 py-0.5 font-semibold ${
                info.isHdr
                  ? "border-amber-500/40 bg-amber-500/15 text-amber-300"
                  : "border-emerald-500/35 bg-emerald-500/12 text-emerald-300"
              }`}
            >
              {info.isHdr ? info.hdrLabel ?? "HDR" : "SDR"}
            </span>
          </div>
        )}
      </div>

      {/* Sub-Tabs */}
      <div
        role="tablist"
        aria-label={t.title}
        className="flex flex-wrap items-center gap-1.5 rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-1.5"
      >
        {tabs.map(({ id, label, Icon }) => {
          const selected = subTab === id;
          return (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={selected}
              onClick={() => {
                setSubTab(id);
                setError(null);
              }}
              className={`x1t-t-surface x1t-press x1t-t-xs inline-flex min-h-[var(--x1t-ctrl-h)] flex-1 items-center justify-center gap-1.5 whitespace-nowrap rounded-[8px] border px-3 font-medium ${
                selected
                  ? "border-[#ee455c] bg-[#ee455c] text-white"
                  : "border-transparent text-[var(--text2)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
              }`}
            >
              <Icon className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
              <span>{label}</span>
            </button>
          );
        })}
      </div>

      {/* Panel Body */}
      <section className="rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-5">
        {subTab === "hdr" && (
          <HdrToSdrPanel
            lang={lang}
            inputPath={inputPath}
            info={info}
            hw={hw}
            onEnqueued={onEnqueued}
            onError={setError}
          />
        )}
        {subTab === "layout" && (
          <VerticalLayoutPanel
            lang={lang}
            inputPath={inputPath}
            info={info}
            initialPreviewUrl={previewUrl}
            hw={hw}
            onEnqueued={onEnqueued}
            onError={setError}
          />
        )}
        {subTab === "loop" && (
          <LoopStudioPanel
            lang={lang}
            inputPath={inputPath}
            info={info}
            hw={hw}
            jobs={jobs}
            onEnqueued={onEnqueued}
            onError={setError}
          />
        )}

        {error && (
          <div
            role="alert"
            className="mt-4 flex items-start gap-2 rounded-[8px] border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-200"
          >
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
            <span>{error}</span>
          </div>
        )}
      </section>
    </div>
  );
}

export const ClipFixWorkspace = memo(ClipFixWorkspaceInner);
