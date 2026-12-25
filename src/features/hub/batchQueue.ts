"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { getTauri, invoke, listen, type TargetCompressRequest } from "@/lib/tauri";
import type {
  HdrToSdrRequest,
  LoopExportRequest,
  VerticalLayoutRequest,
} from "@/features/clip-fix/types";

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

export interface WhisperRuntimeStatus {
  binary_path: string | null;
  model_exists: boolean;
  model_path: string;
  recommended_models_dir: string;
}

export interface WorkflowWatcherStatus {
  enabled: boolean;
  running: boolean;
  folder: string;
  preset: string;
}

export type JobKind =
  | { kind: "blur" }
  | { kind: "smooth_frame" }
  | { kind: "loudness"; fast: boolean }
  | { kind: "trim"; start: string | null; end: string | null; split_parts: number | null }
  | { kind: "reframe"; facecam: FacecamCrop | null }
  | { kind: "workflow"; steps: WorkflowStep[]; keep_intermediates?: boolean }
  | { kind: "subtitle"; config: SubtitleConfig }
  | { kind: "burn_subtitle"; srt_path: string; font_name: string | null; fonts_dir: string | null }
  | { kind: "compress"; req: TargetCompressRequest }
  | { kind: "hdr_to_sdr"; req: HdrToSdrRequest }
  | { kind: "vertical_layout"; req: VerticalLayoutRequest }
  | { kind: "loop_export"; req: LoopExportRequest };

export interface BatchJob {
  id: string;
  input: string;
  status: BatchJobStatus;
  progress: number;
  output?: string | null;
  error?: string | null;
  retries: number;
  input_size_bytes?: number | null;
  output_size_bytes?: number | null;
  kind?: JobKind;
}

export interface GpuStats {
  available: boolean;
  gpu_util: number | null;
  vram_used_mb: number | null;
  vram_total_mb: number | null;
}

interface ProgressEventPayload {
  input: string;
  percent: number;
}

export const WORKFLOW_PRESETS: Record<string, { label: string; steps: WorkflowStep[] }> = {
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

export function queueBaseName(filePath: string): string {
  const parts = filePath.split(/[/\\]/);
  return parts[parts.length - 1] || filePath;
}

export function formatMb(bytes: number): string {
  const mb = bytes / 1_048_576;
  return mb >= 100 ? `${mb.toFixed(1)} MB` : `${mb.toFixed(2)} MB`;
}

export function formatSizeDelta(
  inputBytes?: number | null,
  outputBytes?: number | null
): string | null {
  if (!inputBytes || !outputBytes || inputBytes <= 0) return null;
  const pct = ((outputBytes - inputBytes) / inputBytes) * 100;
  const sign = pct > 0 ? "+" : "";
  return `${formatMb(inputBytes)} -> ${formatMb(outputBytes)} (${sign}${pct.toFixed(1)}%)`;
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

export function jobTypeBadge(kind?: JobKind): string {
  switch (kind?.kind) {
    case "compress":
      return "Compress";
    case "hdr_to_sdr":
      return "HDR→SDR";
    case "vertical_layout":
      return "9:16 Fix";
    case "loop_export":
      return "Loop";
    case "smooth_frame":
      return "Smooth";
    case "loudness":
      return "LUFS";
    case "trim":
      return "Trim";
    case "reframe":
      return "9:16";
    case "workflow":
      return "Chain";
    case "subtitle":
    case "burn_subtitle":
      return "Sub";
    default:
      return "Blur";
  }
}

export function jobPresetBadge(kind?: JobKind): string | null {
  switch (kind?.kind) {
    case "compress": {
      const fmt =
        kind.req.format === "mp4Av1"
          ? "MP4 AV1"
          : kind.req.format === "mp4H264"
            ? "MP4 H.264"
            : kind.req.format === "webmAv1"
              ? "WebM AV1"
              : "GIF";
      return `${kind.req.targetSizeMb} MB · ${fmt}`;
    }
    case "loudness":
      return kind.fast ? "Fast 1-pass" : "2-pass";
    case "trim":
      return kind.split_parts ? `Split ${kind.split_parts}` : "Lossless";
    case "reframe":
      return kind.facecam ? "Facecam" : "Center";
    case "workflow":
      return `${kind.steps.length} steps`;
    case "subtitle":
      return kind.config.burn_in ? `Burn · ${kind.config.language}` : `SRT · ${kind.config.language}`;
    case "burn_subtitle":
      return "Burn SRT";
    case "hdr_to_sdr":
      return kind.req.hdrMode === "auto" ? "Auto" : kind.req.hdrMode;
    case "vertical_layout":
      return kind.req.applyHdrToSdr ? "9:16 + HDR" : "9:16";
    case "loop_export":
      return kind.req.format === "gifPalette"
        ? "GIF"
        : kind.req.format === "gifski"
          ? "gifski"
          : kind.req.format.toUpperCase();
    default:
      return null;
  }
}

export function useBatchQueue(enabled: boolean) {
  const [jobs, setJobs] = useState<BatchJob[]>([]);
  const [gpu, setGpu] = useState<GpuStats | null>(null);
  const [activeProgress, setActiveProgress] = useState<number | null>(null);
  const runningIdRef = useRef<string | null>(null);

  useEffect(() => {
    if (!enabled || !getTauri()) return;
    let alive = true;
    const unlisteners: Array<() => void> = [];

    const syncJobs = (next: BatchJob[]) => {
      const running = next.find((j) => j.status === "running") ?? null;
      const nextRunningId = running?.id ?? null;
      if (nextRunningId !== runningIdRef.current) {
        runningIdRef.current = nextRunningId;
        setActiveProgress(running ? running.progress : null);
      }
      setJobs(next);
    };

    invoke<BatchJob[]>("get_batch_queue")
      .then((list) => {
        if (alive) syncJobs(list);
      })
      .catch(() => {});

    invoke<GpuStats>("get_gpu_stats")
      .then((stats) => {
        if (alive) setGpu(stats);
      })
      .catch(() => {});

    listen<BatchJob[]>("batch-queue-update", (next) => {
      if (alive) syncJobs(next);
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

    const onProgress = (ev: ProgressEventPayload) => {
      if (alive && Number.isFinite(ev?.percent)) {
        setActiveProgress(Math.max(0, Math.min(100, ev.percent)));
      }
    };

    listen<ProgressEventPayload>("x1t:blur-progress", onProgress).then((u) => {
      if (alive) unlisteners.push(u);
      else u();
    });

    listen<ProgressEventPayload>("x1t:smooth-progress", onProgress).then((u) => {
      if (alive) unlisteners.push(u);
      else u();
    });

    listen<ProgressEventPayload>("x1t:compress-progress", onProgress).then((u) => {
      if (alive) unlisteners.push(u);
      else u();
    });

    listen<ProgressEventPayload>("x1t:clip-fix-progress", onProgress).then((u) => {
      if (alive) unlisteners.push(u);
      else u();
    });

    return () => {
      alive = false;
      for (const u of unlisteners) u();
    };
  }, [enabled]);

  const enqueue = useCallback(async (paths: string[]) => {
    if (!paths.length) return 0;
    const added = await invoke<BatchJob[]>("enqueue_jobs", { paths });
    return added.length;
  }, []);

  const enqueueTool = useCallback(async (paths: string[], kind: JobKind) => {
    if (!paths.length) return 0;
    const added = await invoke<BatchJob[]>("enqueue_tool_jobs", { paths, kind });
    return added.length;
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
      const added = await invoke<BatchJob[]>("enqueue_jobs", { paths: picked });
      return added.length;
    }
    return 0;
  }, []);

  const pickAndEnqueueTool = useCallback(async (kind: JobKind) => {
    const picked = await invoke<string[] | null>("pick_videos");
    if (picked && picked.length > 0) {
      const added = await invoke<BatchJob[]>("enqueue_tool_jobs", { paths: picked, kind });
      return added.length;
    }
    return 0;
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
