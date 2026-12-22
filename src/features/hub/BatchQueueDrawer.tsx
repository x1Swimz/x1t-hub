"use client";

import { useCallback, useEffect, useState } from "react";
import {
  Captions,
  Cpu,
  FolderOpen,
  Layers,
  Link2,
  Plus,
  RotateCcw,
  Scissors,
  Sliders,
  Sparkles,
  SplitSquareHorizontal,
  Trash2,
  Volume2,
  X,
} from "lucide-react";
import { FrameCompareModal } from "@/features/hub/FrameCompareModal";
import { getTauri, invoke, listen } from "@/lib/tauri";

export type BatchJobStatus = "pending" | "running" | "paused" | "failed" | "done";

export interface FacecamCrop {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type WorkflowStep =
  | { step: "blur" }
  | { step: "smooth_frame" }
  | { step: "patch"; bitrate_mbps: number | null }
  | { step: "loudnorm"; fast: boolean }
  | { step: "trim"; start: string | null; end: string | null; split_parts: number | null }
  | { step: "reframe"; facecam: FacecamCrop | null };

export interface SubtitleConfig {
  model_path: string;
  whisper_bin: string | null;
  language: string;
  burn_in: boolean;
  font_name: string | null;
  fonts_dir: string | null;
}

interface WhisperRuntimeStatus {
  binary_path: string | null;
  model_exists: boolean;
  model_path: string;
  recommended_models_dir: string;
}

export type JobKind =
  | { kind: "blur" }
  | { kind: "smooth_frame" }
  | { kind: "loudness"; fast: boolean }
  | { kind: "trim"; start: string | null; end: string | null; split_parts: number | null }
  | { kind: "reframe"; facecam: FacecamCrop | null }
  | { kind: "workflow"; steps: WorkflowStep[]; keep_intermediates?: boolean }
  | { kind: "subtitle"; config: SubtitleConfig }
  | { kind: "burn_subtitle"; srt_path: string; font_name: string | null; fonts_dir: string | null };

interface WorkflowWatcherStatus {
  enabled: boolean;
  running: boolean;
  folder: string;
  preset: string;
}

export interface BatchJob {
  id: string;
  input: string;
  status: BatchJobStatus;
  progress: number;
  output?: string | null;
  error?: string | null;
  retries: number;
  kind?: JobKind;
}

export interface GpuStats {
  available: boolean;
  gpu_util: number | null;
  vram_used_mb: number | null;
  vram_total_mb: number | null;
}

interface BlurProgressPayload {
  input: string;
  percent: number;
}

const STATUS_STYLE: Record<BatchJobStatus, string> = {
  pending: "bg-[var(--raised)] text-[var(--text2)] border-[var(--border)]",
  running:
    "bg-[var(--accent-dim)] text-[var(--accent-light)] border-[var(--accent-dim-border)]",
  paused: "bg-amber-500/15 text-amber-300 border-amber-500/30",
  failed: "bg-rose-500/15 text-rose-300 border-rose-500/30",
  done: "bg-emerald-500/15 text-emerald-300 border-emerald-500/30",
};

const FACECAM_PRESETS: Record<string, FacecamCrop | null> = {
  none: null,
  "top-left": { x: 24, y: 24, w: 380, h: 220 },
  "top-right": { x: 1516, y: 24, w: 380, h: 220 },
  "bottom-left": { x: 24, y: 836, w: 380, h: 220 },
  "bottom-right": { x: 1516, y: 836, w: 380, h: 220 },
  custom: { x: 1500, y: 40, w: 380, h: 220 },
};

const WORKFLOW_PRESETS: Record<string, { label: string; steps: WorkflowStep[] }> = {
  tiktok_full: {
    label: "Blur -> Patch 16M -> LUFS -> 9:16",
    steps: [
      { step: "blur" },
      { step: "patch", bitrate_mbps: 16 },
      { step: "loudnorm", fast: false },
      { step: "reframe", facecam: null },
    ],
  },
  lufs_reframe: {
    label: "LUFS -> 9:16 Reframe",
    steps: [
      { step: "loudnorm", fast: false },
      { step: "reframe", facecam: null },
    ],
  },
  blur_lufs: {
    label: "Blur -> LUFS",
    steps: [{ step: "blur" }, { step: "loudnorm", fast: false }],
  },
  smooth_patch: {
    label: "Smooth Frame -> Patch 16M",
    steps: [{ step: "smooth_frame" }, { step: "patch", bitrate_mbps: 16 }],
  },
  smooth_blur: {
    label: "Smooth Frame -> X1T-Blur",
    steps: [{ step: "smooth_frame" }, { step: "blur" }],
  },
};

function jobKindLabel(kind?: JobKind): string {
  switch (kind?.kind) {
    case "smooth_frame":
      return "smooth";
    case "loudness":
      return kind.fast ? "lufs 1p" : "lufs";
    case "trim":
      return kind.split_parts ? `split ${kind.split_parts}` : "trim";
    case "reframe":
      return kind.facecam ? "9:16+cam" : "9:16";
    case "workflow":
      return `chain(${kind.steps.length})`;
    case "subtitle":
      return kind.config.burn_in ? "sub+burn" : "srt";
    case "burn_subtitle":
      return "burn sub";
    default:
      return "blur";
  }
}

function baseName(filePath: string): string {
  const parts = filePath.split(/[/\\]/);
  return parts[parts.length - 1] || filePath;
}

export function formatGpuBadge(gpu: GpuStats | null): string {
  if (!gpu || !gpu.available || gpu.gpu_util === null) return "GPU idle";
  const util = Math.round(gpu.gpu_util);
  if (gpu.vram_used_mb !== null && gpu.vram_total_mb !== null && gpu.vram_total_mb > 0) {
    const usedGb = (gpu.vram_used_mb / 1024).toFixed(1);
    const totalGb = (gpu.vram_total_mb / 1024).toFixed(1);
    return `GPU ${util}% · ${usedGb}/${totalGb} GB`;
  }
  return `GPU ${util}%`;
}

export function useBatchQueue(enabled: boolean) {
  const [jobs, setJobs] = useState<BatchJob[]>([]);
  const [gpu, setGpu] = useState<GpuStats | null>(null);
  const [activeProgress, setActiveProgress] = useState<number | null>(null);

  useEffect(() => {
    if (!enabled || !getTauri()) return;
    let alive = true;
    const unlisteners: Array<() => void> = [];

    invoke<BatchJob[]>("get_batch_queue")
      .then((list) => {
        if (alive) setJobs(list);
      })
      .catch(() => {});

    invoke<GpuStats>("get_gpu_stats")
      .then((stats) => {
        if (alive) setGpu(stats);
      })
      .catch(() => {});

    listen<BatchJob[]>("batch-queue-update", (next) => {
      if (!alive) return;
      setJobs(next);
      if (!next.some((j) => j.status === "running")) {
        setActiveProgress(null);
      }
    }).then((u) => {
      if (alive) unlisteners.push(u);
      else u();
    });

    listen<GpuStats>("batch-gpu-stats", (stats) => {
      if (alive) setGpu(stats);
    }).then((u) => {
      if (alive) unlisteners.push(u);
      else u();
    });

    listen<BlurProgressPayload>("x1t:blur-progress", (ev) => {
      if (alive && Number.isFinite(ev?.percent)) {
        setActiveProgress(Math.max(0, Math.min(100, ev.percent)));
      }
    }).then((u) => {
      if (alive) unlisteners.push(u);
      else u();
    });

    listen<BlurProgressPayload>("x1t:smooth-progress", (ev) => {
      if (alive && Number.isFinite(ev?.percent)) {
        setActiveProgress(Math.max(0, Math.min(100, ev.percent)));
      }
    }).then((u) => {
      if (alive) unlisteners.push(u);
      else u();
    });

    return () => {
      alive = false;
      for (const u of unlisteners) u();
    };
  }, [enabled]);

  const enqueue = useCallback(async (paths: string[]) => {
    if (!paths.length) return;
    await invoke<BatchJob[]>("enqueue_jobs", { paths });
  }, []);

  const enqueueTool = useCallback(async (paths: string[], kind: JobKind) => {
    if (!paths.length) return;
    await invoke<BatchJob[]>("enqueue_tool_jobs", { paths, kind });
  }, []);

  const cancel = useCallback(async (id: string) => {
    await invoke<boolean>("cancel_job", { id });
  }, []);

  const retry = useCallback(async (id: string) => {
    await invoke<BatchJob>("retry_job", { id });
  }, []);

  const clearDone = useCallback(async () => {
    await invoke<number>("clear_done");
  }, []);

  const pickAndEnqueue = useCallback(async () => {
    const picked = await invoke<string[] | null>("pick_videos");
    if (picked && picked.length > 0) {
      await invoke<BatchJob[]>("enqueue_jobs", { paths: picked });
    }
  }, []);

  const pickAndEnqueueTool = useCallback(async (kind: JobKind) => {
    const picked = await invoke<string[] | null>("pick_videos");
    if (picked && picked.length > 0) {
      await invoke<BatchJob[]>("enqueue_tool_jobs", { paths: picked, kind });
    }
  }, []);

  return {
    jobs,
    gpu,
    activeProgress,
    enqueue,
    enqueueTool,
    cancel,
    retry,
    clearDone,
    pickAndEnqueue,
    pickAndEnqueueTool,
  };
}

interface BatchQueueDrawerProps {
  open: boolean;
  onClose: () => void;
  jobs: BatchJob[];
  gpu: GpuStats | null;
  activeProgress: number | null;
  onPickAndEnqueue: () => void;
  onPickAndEnqueueTool: (kind: JobKind) => Promise<void>;
  onCancel: (id: string) => void;
  onRetry: (id: string) => void;
  onClearDone: () => void;
  mode?: "floating" | "dock" | "drawer";
}

type ToolTab = "loudness" | "trim" | "reframe" | "chain" | "subtitle";

export function BatchQueueDrawer({
  open,
  onClose,
  jobs,
  gpu,
  activeProgress,
  onPickAndEnqueue,
  onPickAndEnqueueTool,
  onCancel,
  onRetry,
  onClearDone,
  mode = "floating",
}: BatchQueueDrawerProps) {
  const [toolsOpen, setToolsOpen] = useState(false);
  const [toolTab, setToolTab] = useState<ToolTab>("loudness");
  const [toolErr, setToolErr] = useState<string | null>(null);

  const [lufsFast, setLufsFast] = useState(false);
  const [trimStart, setTrimStart] = useState("00:00:00");
  const [trimEnd, setTrimEnd] = useState("00:00:15");
  const [splitParts, setSplitParts] = useState("");
  const [camPreset, setCamPreset] = useState("none");
  const [camCrop, setCamCrop] = useState<FacecamCrop>({ x: 1500, y: 40, w: 380, h: 220 });

  const [chainPreset, setChainPreset] = useState("tiktok_full");
  const [watchFolder, setWatchFolder] = useState("");
  const [watchEnabled, setWatchEnabled] = useState(false);
  const [compareTarget, setCompareTarget] = useState<{ before: string; after: string } | null>(
    null
  );

  const [subModelPath, setSubModelPath] = useState("");
  const [subLang, setSubLang] = useState("th");
  const [subBurnIn, setSubBurnIn] = useState(false);
  const [subFontName, setSubFontName] = useState("Noto Sans Thai");
  const [whisperStatus, setWhisperStatus] = useState<WhisperRuntimeStatus | null>(null);
  const [srtEditor, setSrtEditor] = useState<{
    videoPath: string;
    srtPath: string;
    text: string;
    busy: boolean;
    msg: string | null;
  } | null>(null);

  useEffect(() => {
    if ((!open && mode !== "dock") || !getTauri()) return;
    invoke<WorkflowWatcherStatus>("workflow_watcher_status")
      .then((st) => {
        setWatchEnabled(st.enabled);
        setWatchFolder(st.folder);
        if (st.preset && WORKFLOW_PRESETS[st.preset]) setChainPreset(st.preset);
      })
      .catch(() => {});
    invoke<WhisperRuntimeStatus>("check_whisper_status", {
      modelPath: subModelPath || null,
      whisperBin: null,
    })
      .then((st) => {
        setWhisperStatus(st);
        if (!subModelPath && st.model_path) setSubModelPath(st.model_path);
      })
      .catch(() => {});
  }, [open, mode, subModelPath]);

  if (!open && mode !== "dock") return null;

  const hasDone = jobs.some((j) => j.status === "done");

  const submitTool = async (kind: JobKind) => {
    setToolErr(null);
    try {
      await onPickAndEnqueueTool(kind);
    } catch (e) {
      setToolErr(e instanceof Error ? e.message : String(e));
    }
  };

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
    } catch (e) {
      setToolErr(e instanceof Error ? e.message : String(e));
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

  const containerClass =
    mode === "dock"
      ? "flex h-full w-full flex-col overflow-hidden bg-[#121216]"
      : mode === "drawer"
        ? "flex h-full w-full flex-col overflow-hidden rounded-t-[12px] border-x border-t border-[var(--border-strong)] bg-[#121216]"
        : "fixed bottom-10 right-4 z-40 flex max-h-[500px] w-[390px] flex-col overflow-hidden rounded-[12px] border border-[var(--border-strong)] bg-[var(--panel)] shadow-[0_18px_48px_-14px_rgba(0,0,0,0.75)]";

  return (
    <section
      aria-label="Render batch queue"
      className={containerClass}
    >
      <header className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 border-b border-[var(--border)] bg-[var(--surface)]/80 px-3 py-2.5">
        <div className="flex min-w-0 shrink-0 items-center gap-2">
          <Layers className="h-3.5 w-3.5 shrink-0 text-[var(--accent-light)]" />
          <span className="whitespace-nowrap text-xs font-semibold text-[var(--text)]">Render Queue</span>
          <span className="shrink-0 rounded-full border border-[var(--border)] bg-[var(--raised)] px-1.5 py-0.5 text-[10px] font-medium tabular-nums text-[var(--text2)]">
            {jobs.length}
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          <span
            title="Live GPU / VRAM"
            className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-1.5 py-0.5 text-[10.5px] font-medium tabular-nums text-[var(--text2)]"
          >
            <Cpu className="h-3 w-3 shrink-0 text-[var(--accent-light)]" />
            {formatGpuBadge(gpu)}
          </span>
          {mode !== "dock" && (
            <button
              type="button"
              onClick={onClose}
              aria-label="Close render queue"
              className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-[6px] text-[var(--muted)] transition-colors hover:bg-[var(--raised)] hover:text-[var(--text)]"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
      </header>

      <div className="flex flex-wrap items-center justify-between gap-1.5 border-b border-[var(--border)] bg-[var(--surface)]/40 px-3 py-2">
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={onPickAndEnqueue}
            className="inline-flex min-h-[30px] shrink-0 items-center gap-1 whitespace-nowrap rounded-[7px] bg-[var(--accent)] px-2.5 py-1 text-[11px] font-semibold text-white transition-colors hover:bg-[var(--accent-hover)]"
          >
            <Plus className="h-3 w-3 shrink-0" />
            <span>Add Blur</span>
          </button>

          <button
            type="button"
            onClick={() => void onPickAndEnqueueTool({ kind: "smooth_frame" })}
            className="inline-flex min-h-[30px] shrink-0 items-center gap-1 whitespace-nowrap rounded-[7px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-2.5 py-1 text-[11px] font-medium text-[var(--accent-light)] transition-opacity hover:opacity-90"
          >
            <Sparkles className="h-3 w-3 shrink-0" />
            <span>Add Smooth</span>
          </button>

          <button
            type="button"
            onClick={() => setToolsOpen((prev) => !prev)}
            className={`inline-flex min-h-[30px] shrink-0 items-center gap-1 whitespace-nowrap rounded-[7px] border px-2.5 py-1 text-[11px] font-medium transition-colors ${
              toolsOpen
                ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
            }`}
          >
            <Sliders className="h-3 w-3 shrink-0" />
            <span>FFmpeg Tools</span>
          </button>
        </div>

        {hasDone && (
          <button
            type="button"
            onClick={onClearDone}
            className="inline-flex min-h-[30px] shrink-0 items-center gap-1 whitespace-nowrap rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1 text-[11px] font-medium text-[var(--text2)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--text)]"
          >
            <Trash2 className="h-3 w-3 shrink-0" />
            <span>Clear Done</span>
          </button>
        )}
      </div>

      {toolsOpen && (
        <div className="border-b border-[var(--border)] bg-[var(--surface)]/60 p-2.5 text-[11px]">
          <div className="mb-2 flex flex-wrap items-center gap-1">
            {(
              [
                ["loudness", "LUFS", Volume2],
                ["trim", "Trim", Scissors],
                ["reframe", "9:16", Layers],
                ["chain", "Chain", Link2],
                ["subtitle", "Sub", Captions],
              ] as const
            ).map(([id, label, Icon]) => (
              <button
                key={id}
                type="button"
                onClick={() => {
                  setToolTab(id);
                  setToolErr(null);
                }}
                className={`inline-flex flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-[6px] border px-2 py-1 text-[10.5px] font-medium transition-colors ${
                  toolTab === id
                    ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                    : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)]"
                }`}
              >
                <Icon className="h-3 w-3 shrink-0" />
                <span>{label}</span>
              </button>
            ))}
          </div>

          {toolTab === "loudness" && (
            <div className="flex items-center justify-between gap-2">
              <label className="flex items-center gap-1.5 text-[var(--text2)]">
                <input
                  type="checkbox"
                  checked={lufsFast}
                  onChange={(e) => setLufsFast(e.target.checked)}
                />
                <span>Fast 1-pass (default 2-pass)</span>
              </label>
              <button
                type="button"
                onClick={() => void submitTool({ kind: "loudness", fast: lufsFast })}
                className="rounded-[6px] bg-[var(--accent)] px-2.5 py-1 font-semibold text-white hover:bg-[var(--accent-hover)]"
              >
                Queue
              </button>
            </div>
          )}

          {toolTab === "trim" && (
            <div className="space-y-1.5">
              <div className="grid grid-cols-3 gap-1.5">
                <input
                  value={trimStart}
                  onChange={(e) => setTrimStart(e.target.value)}
                  placeholder="Start (00:00:00)"
                  className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-1 text-[var(--text)] tabular-nums"
                />
                <input
                  value={trimEnd}
                  onChange={(e) => setTrimEnd(e.target.value)}
                  placeholder="End (00:00:15)"
                  className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-1 text-[var(--text)] tabular-nums"
                />
                <input
                  value={splitParts}
                  onChange={(e) => setSplitParts(e.target.value)}
                  placeholder="Split N"
                  type="number"
                  min={2}
                  max={100}
                  className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-1 text-[var(--text)] tabular-nums"
                />
              </div>
              <div className="flex justify-end">
                <button
                  type="button"
                  onClick={() => {
                    const n = splitParts.trim() ? Number.parseInt(splitParts, 10) : null;
                    void submitTool({
                      kind: "trim",
                      start: n ? null : trimStart.trim() || null,
                      end: n ? null : trimEnd.trim() || null,
                      split_parts: n && Number.isFinite(n) ? n : null,
                    });
                  }}
                  className="rounded-[6px] bg-[var(--accent)] px-2.5 py-1 font-semibold text-white hover:bg-[var(--accent-hover)]"
                >
                  Queue Lossless
                </button>
              </div>
            </div>
          )}

          {toolTab === "reframe" && (
            <div className="space-y-1.5">
              <div className="flex items-center justify-between gap-2">
                <select
                  value={camPreset}
                  onChange={(e) => {
                    const next = e.target.value;
                    setCamPreset(next);
                    const preset = FACECAM_PRESETS[next];
                    if (preset) setCamCrop(preset);
                  }}
                  className="flex-1 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-1 text-[var(--text)]"
                >
                  <option value="none">No Facecam (center only)</option>
                  <option value="top-left">Facecam: Top-Left</option>
                  <option value="top-right">Facecam: Top-Right</option>
                  <option value="bottom-left">Facecam: Bottom-Left</option>
                  <option value="bottom-right">Facecam: Bottom-Right</option>
                  <option value="custom">Facecam: Custom Crop</option>
                </select>
                <button
                  type="button"
                  onClick={() =>
                    void submitTool({
                      kind: "reframe",
                      facecam: camPreset === "none" ? null : camCrop,
                    })
                  }
                  className="rounded-[6px] bg-[var(--accent)] px-2.5 py-1 font-semibold text-white hover:bg-[var(--accent-hover)]"
                >
                  Queue 9:16
                </button>
              </div>

              {camPreset !== "none" && (
                <div className="grid grid-cols-4 gap-1">
                  {(["x", "y", "w", "h"] as const).map((field) => (
                    <label key={field} className="flex items-center gap-1 text-[10px] text-[var(--muted)]">
                      <span className="uppercase">{field}</span>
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
                        className="w-full rounded-[5px] border border-[var(--border)] bg-[var(--raised)] px-1.5 py-0.5 text-[10.5px] tabular-nums text-[var(--text)]"
                      />
                    </label>
                  ))}
                </div>
              )}
            </div>
          )}

          {toolTab === "chain" && (
            <div className="space-y-2">
              <div className="flex items-center justify-between gap-2">
                <select
                  value={chainPreset}
                  onChange={(e) => {
                    const next = e.target.value;
                    setChainPreset(next);
                    if (watchEnabled) {
                      void syncWatcher(true, watchFolder, next);
                    }
                  }}
                  className="flex-1 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-1 text-[var(--text)]"
                >
                  {Object.entries(WORKFLOW_PRESETS).map(([id, p]) => (
                    <option key={id} value={id}>
                      {p.label}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  onClick={() =>
                    void submitTool({
                      kind: "workflow",
                      steps: WORKFLOW_PRESETS[chainPreset].steps,
                    })
                  }
                  className="rounded-[6px] bg-[var(--accent)] px-2.5 py-1 font-semibold text-white hover:bg-[var(--accent-hover)]"
                >
                  Queue Chain
                </button>
              </div>

              <div className="flex items-center gap-1.5 rounded-[6px] border border-[var(--border)] bg-[var(--raised)]/60 px-2 py-1">
                <label className="flex shrink-0 items-center gap-1 text-[10.5px] text-[var(--text2)]">
                  <input
                    type="checkbox"
                    checked={watchEnabled}
                    onChange={(e) => void syncWatcher(e.target.checked, watchFolder, chainPreset)}
                  />
                  <span>Watch</span>
                </label>
                <span
                  title={watchFolder}
                  className="min-w-0 flex-1 truncate text-[10.5px] text-[var(--muted)]"
                >
                  {watchFolder || "No folder selected"}
                </span>
                <button
                  type="button"
                  onClick={() => void pickWatchFolder()}
                  className="inline-flex shrink-0 items-center gap-1 rounded-[5px] border border-[var(--border)] bg-[var(--panel)] px-1.5 py-0.5 text-[10px] text-[var(--text2)] hover:text-[var(--text)]"
                >
                  <FolderOpen className="h-2.5 w-2.5" />
                  <span>Pick</span>
                </button>
              </div>
            </div>
          )}

          {toolTab === "subtitle" && (
            <div className="space-y-1.5">
              <div className="flex items-center gap-1.5">
                <span
                  title={subModelPath}
                  className={`min-w-0 flex-1 truncate rounded-[6px] border px-2 py-1 text-[10.5px] ${
                    whisperStatus?.model_exists
                      ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
                      : "border-amber-500/30 bg-amber-500/10 text-amber-300"
                  }`}
                >
                  {whisperStatus?.model_exists
                    ? baseName(subModelPath)
                    : "Model missing — pick local ggml-*.bin"}
                </span>
                <button
                  type="button"
                  onClick={async () => {
                    const picked = await invoke<string | null>("pick_whisper_model");
                    if (picked) setSubModelPath(picked);
                  }}
                  className="shrink-0 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-1 text-[10.5px] text-[var(--text)] hover:border-[var(--border-strong)]"
                >
                  Pick Model
                </button>
              </div>
              {whisperStatus && !whisperStatus.binary_path && (
                <p className="text-[10px] text-amber-300">
                  Place whisper-cli.exe in ~/.x1t-hub/whisper or PATH.
                </p>
              )}

              <div className="flex items-center gap-1.5">
                <select
                  value={subLang}
                  onChange={(e) => setSubLang(e.target.value)}
                  className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-1 text-[var(--text)]"
                >
                  <option value="th">Thai (th)</option>
                  <option value="auto">Auto</option>
                  <option value="en">English (en)</option>
                </select>
                <label className="flex items-center gap-1 text-[10.5px] text-[var(--text2)]">
                  <input
                    type="checkbox"
                    checked={subBurnIn}
                    onChange={(e) => setSubBurnIn(e.target.checked)}
                  />
                  <span>Burn-in</span>
                </label>
                {subBurnIn && (
                  <input
                    value={subFontName}
                    onChange={(e) => setSubFontName(e.target.value)}
                    placeholder="Thai Font"
                    className="min-w-0 flex-1 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-1 text-[10.5px] text-[var(--text)]"
                  />
                )}
                <button
                  type="button"
                  onClick={() =>
                    void submitTool({
                      kind: "subtitle",
                      config: {
                        model_path: subModelPath,
                        whisper_bin: null,
                        language: subLang,
                        burn_in: subBurnIn,
                        font_name: subBurnIn && subFontName.trim() ? subFontName.trim() : null,
                        fonts_dir: null,
                      },
                    })
                  }
                  className="ml-auto rounded-[6px] bg-[var(--accent)] px-2.5 py-1 font-semibold text-white hover:bg-[var(--accent-hover)]"
                >
                  Queue Sub
                </button>
              </div>
            </div>
          )}

          {toolErr && <p className="mt-1 text-[10.5px] text-rose-300">{toolErr}</p>}
        </div>
      )}

      <div
        className={
          mode === "drawer"
            ? "flex-1 content-start gap-2 overflow-y-auto p-3 grid grid-cols-1 md:grid-cols-2"
            : "flex-1 space-y-2 overflow-y-auto p-2.5"
        }
      >
        {jobs.length === 0 ? (
          <p className="py-8 text-center text-xs text-[var(--muted)]">
            No jobs queued. Add Blur or open FFmpeg Tools to process sequentially.
          </p>
        ) : (
          jobs.map((job) => {
            const pct =
              job.status === "running" && activeProgress !== null
                ? activeProgress
                : job.progress;
            return (
              <div
                key={job.id}
                className="rounded-[8px] border border-[var(--border)] bg-[var(--surface)]/70 p-2"
              >
                <div className="flex items-center justify-between gap-1.5">
                  <span
                    title={job.input}
                    className="min-w-0 flex-1 truncate text-[11.5px] font-medium text-[var(--text)]"
                  >
                    {baseName(job.input)}
                  </span>

                  <span className="shrink-0 rounded-[5px] border border-[var(--border)] bg-[var(--raised)] px-1.5 py-0.5 text-[9.5px] font-medium uppercase text-[var(--muted)]">
                    {jobKindLabel(job.kind)}
                  </span>

                  <span
                    className={`shrink-0 rounded-[5px] border px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide ${STATUS_STYLE[job.status]}`}
                  >
                    {job.status}
                  </span>
                </div>

                {(job.status === "running" || job.status === "done") && (
                  <div className="mt-1.5 flex items-center gap-2">
                    <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--raised)]">
                      <div
                        className="h-full rounded-full bg-[var(--accent)] transition-[width] duration-200 ease-out"
                        style={{ width: `${Math.round(pct)}%` }}
                      />
                    </div>
                    <span className="w-9 text-right text-[10.5px] tabular-nums text-[var(--text2)]">
                      {Math.round(pct)}%
                    </span>
                  </div>
                )}

                {job.error && (
                  <p className="mt-1 truncate text-[10.5px] text-rose-300" title={job.error}>
                    {job.error}
                  </p>
                )}

                <div className="mt-1.5 flex items-center justify-between text-[10.5px] text-[var(--muted)]">
                  <span className="tabular-nums">
                    {job.retries > 0 ? `Retry #${job.retries}` : "FIFO"}
                  </span>

                  <div className="flex items-center gap-1">
                    {job.status === "done" &&
                      job.output &&
                      job.output.toLowerCase().endsWith(".srt") && (
                        <button
                          type="button"
                          onClick={async () => {
                            try {
                              const text = await invoke<string>("read_srt_file", {
                                path: job.output,
                              });
                              setSrtEditor({
                                videoPath: job.input,
                                srtPath: job.output as string,
                                text,
                                busy: false,
                                msg: null,
                              });
                            } catch (e) {
                              setToolErr(e instanceof Error ? e.message : String(e));
                            }
                          }}
                          className="inline-flex h-6 items-center gap-1 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 text-[10.5px] font-medium text-[var(--accent-light)] transition-colors hover:border-[var(--border-strong)]"
                        >
                          <Captions className="h-2.5 w-2.5" />
                          <span>Edit / Burn</span>
                        </button>
                      )}
                    {job.status === "done" &&
                      job.output &&
                      !job.output.toLowerCase().endsWith(".srt") && (
                        <button
                          type="button"
                          onClick={() =>
                            setCompareTarget({ before: job.input, after: job.output as string })
                          }
                          className="inline-flex h-6 items-center gap-1 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 text-[10.5px] font-medium text-[var(--accent-light)] transition-colors hover:border-[var(--border-strong)]"
                        >
                          <SplitSquareHorizontal className="h-2.5 w-2.5" />
                          <span>Compare</span>
                        </button>
                      )}
                    {job.status === "failed" && (
                      <button
                        type="button"
                        onClick={() => onRetry(job.id)}
                        className="inline-flex h-6 items-center gap-1 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 text-[10.5px] font-medium text-[var(--text)] transition-colors hover:border-[var(--border-strong)]"
                      >
                        <RotateCcw className="h-2.5 w-2.5" />
                        <span>Retry</span>
                      </button>
                    )}
                    {(job.status === "pending" ||
                      job.status === "running" ||
                      job.status === "paused") && (
                      <button
                        type="button"
                        onClick={() => onCancel(job.id)}
                        className="inline-flex h-6 items-center gap-1 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 text-[10.5px] font-medium text-[var(--text2)] transition-colors hover:border-rose-500/40 hover:text-rose-300"
                      >
                        <X className="h-2.5 w-2.5" />
                        <span>Cancel</span>
                      </button>
                    )}
                  </div>
                </div>
              </div>
            );
          })
        )}
      </div>
      {compareTarget && (
        <FrameCompareModal
          beforePath={compareTarget.before}
          afterPath={compareTarget.after}
          onClose={() => setCompareTarget(null)}
        />
      )}
      {srtEditor && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="Edit SRT Subtitles"
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4"
        >
          <div className="flex w-full max-w-[620px] flex-col overflow-hidden rounded-[12px] border border-[var(--border-strong)] bg-[var(--panel)] p-3 shadow-2xl">
            <div className="mb-2 flex items-center justify-between">
              <span className="truncate text-xs font-semibold text-[var(--text)]">
                SRT Preview / Edit — {baseName(srtEditor.srtPath)}
              </span>
              <button
                type="button"
                onClick={() => setSrtEditor(null)}
                className="rounded-[6px] p-1 text-[var(--muted)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
            <textarea
              value={srtEditor.text}
              onChange={(e) =>
                setSrtEditor((prev) => (prev ? { ...prev, text: e.target.value } : null))
              }
              rows={12}
              className="w-full rounded-[8px] border border-[var(--border)] bg-[var(--surface)] p-2 font-mono text-[11px] text-[var(--text)]"
            />
            {srtEditor.msg && (
              <p className="mt-1.5 text-[11px] text-[var(--accent-light)]">{srtEditor.msg}</p>
            )}
            <div className="mt-2.5 flex justify-end gap-2 text-[11px]">
              <button
                type="button"
                disabled={srtEditor.busy}
                onClick={async () => {
                  setSrtEditor((p) => (p ? { ...p, busy: true, msg: null } : null));
                  try {
                    await invoke("save_srt_file", {
                      path: srtEditor.srtPath,
                      content: srtEditor.text,
                    });
                    setSrtEditor((p) => (p ? { ...p, busy: false, msg: "Saved .srt" } : null));
                  } catch (e) {
                    setSrtEditor((p) =>
                      p ? { ...p, busy: false, msg: e instanceof Error ? e.message : String(e) } : null
                    );
                  }
                }}
                className="rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-3 py-1.5 font-medium text-[var(--text)]"
              >
                Save .srt
              </button>
              <button
                type="button"
                disabled={srtEditor.busy}
                onClick={async () => {
                  setSrtEditor((p) => (p ? { ...p, busy: true, msg: "Queuing..." } : null));
                  try {
                    await invoke("save_srt_file", {
                      path: srtEditor.srtPath,
                      content: srtEditor.text,
                    });
                    const job = await invoke<BatchJob>("burn_srt_into_video", {
                      videoPath: srtEditor.videoPath,
                      srtPath: srtEditor.srtPath,
                      fontName: subFontName.trim() || null,
                      fontsDir: null,
                    });
                    setSrtEditor((p) =>
                      p
                        ? {
                            ...p,
                            busy: false,
                            msg: `Queued (${job.id.slice(0, 6)}) — running in Batch Queue`,
                          }
                        : null
                    );
                  } catch (e) {
                    setSrtEditor((p) =>
                      p ? { ...p, busy: false, msg: e instanceof Error ? e.message : String(e) } : null
                    );
                  }
                }}
                className="rounded-[7px] bg-[var(--accent)] px-3 py-1.5 font-semibold text-white hover:bg-[var(--accent-hover)]"
              >
                Burn into Video
              </button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}
