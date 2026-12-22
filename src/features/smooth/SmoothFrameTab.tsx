"use client";

import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Cpu,
  Download,
  FileVideo,
  FolderOpen,
  Gauge,
  HardDriveUpload,
  Link2,
  ListOrdered,
  Play,
  RefreshCw,
  Scissors,
  SlidersHorizontal,
  Sparkles,
  Square,
  Upload,
  Volume2,
  VolumeX,
  Wind,
  XCircle,
} from "lucide-react";
import {
  sendToBlur,
  sendToFpsPatcher,
  useHandoff,
} from "@/features/hub/handoff";
import { getTauri, invoke, listen } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";
import {
  evaluateSmoothPlan,
  formatBytes,
  formatDuration,
  formatFps,
  hasScale05Variant,
} from "./fpsMath";
import {
  DEFAULT_SMOOTH_SETTINGS,
  type OutputPreset,
  type RuntimeInstallProgress,
  type RuntimeInstallStatus,
  type SmoothProgressEvent,
  type SmoothRenderResult,
  type SmoothSettings,
  type SmoothVideoProbe,
} from "./types";

const MANIFEST_MODEL_IDS = new Set([
  "rife-v4.25-lite",
  "rife-v4.26-heavy",
  "rife-v4.9",
]);

function formatEpPath(backends: string[]): string {
  const order: Array<[string, string]> = [
    ["trt", "TensorRT"],
    ["cuda", "CUDA"],
    ["ov_gpu", "OpenVINO"],
    ["ort_dml", "DirectML"],
  ];
  const labels = order
    .filter(([id]) => backends.includes(id))
    .map(([, label]) => label);
  return labels.length > 0 ? `${labels.join(" → ")} → CPU` : "CPU";
}

function isModelVariantInstalled(installedModels: string[], variant: string): boolean {
  const norm = variant.trim().toLowerCase().replaceAll("-", "_");
  const compact = norm.replaceAll(".", "");
  return installedModels.some((m) => {
    const lower = m.toLowerCase();
    return lower.endsWith(".onnx") && (lower.includes(norm) || lower.includes(compact));
  });
}

const VIDEO_EXT = /\.(mp4|mov|m4v|mkv|webm|avi)$/i;

const KNOWN_MODELS = [
  { id: "rife-v4.25-lite", label: "RIFE v4.25 Lite (Balanced)" },
  { id: "rife-v4.26-heavy", label: "RIFE v4.26 Heavy (High Quality)" },
  { id: "rife-v4.9", label: "RIFE v4.9 (Fast / Classic)" },
];

const OUTPUT_PRESETS: Array<{ id: OutputPreset; label: string; note: string }> = [
  { id: "mp4_h264", label: "MP4 H.264", note: "Fast, max compatibility (≤300 FPS 1080p)" },
  { id: "mp4_hevc", label: "MP4 H.265 / HEVC", note: "Recommended for 360–480+ FPS" },
  { id: "near_lossless", label: "Near-Lossless MP4", note: "Low CQ intermediate for editing" },
  { id: "pro_res", label: "ProRes 422 HQ (.mov)", note: "DaVinci Resolve / AE intermediate" },
];

const LowVramBanner = memo(function LowVramBanner({
  freeVramGb,
}: {
  freeVramGb: number;
}) {
  return (
    <div className="flex items-start gap-2 rounded-[8px] border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[12px] text-amber-200">
      <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
      <span className="tabular-nums">
        Low free VRAM ({freeVramGb.toFixed(1)} GB free) — close GPU-heavy apps or switch to RIFE v4.25 Lite to avoid OOM/slowdown.
      </span>
    </div>
  );
});

const RenderStatusLine = memo(function RenderStatusLine({
  rendering,
  progress,
  runtimeReady,
}: {
  rendering: boolean;
  progress: SmoothProgressEvent | null;
  runtimeReady: boolean;
}) {
  return (
    <div className="text-[12px] text-[var(--muted)]">
      {rendering && progress ? (
        <span className="tabular-nums text-[var(--text)]">
          {progress.stage}: {progress.message}
        </span>
      ) : !runtimeReady ? (
        <span className="text-amber-300">
          Install ONNX Runtime + RIFE model (via X1T-Blur runtime installer or M3 model manager) before rendering.
        </span>
      ) : (
        <span>
          Streams decoded RGB24 frames directly through RIFE ONNX → FFmpeg pipe (zero temp PNGs).
        </span>
      )}
    </div>
  );
});

function SmoothFrameTabInner({
  lang: _lang,
  active = true,
  freeVramGb = null,
}: {
  lang: Lang;
  active?: boolean;
  freeVramGb?: number | null;
}) {
  const [settings, setSettings] = useState<SmoothSettings>(DEFAULT_SMOOTH_SETTINGS);
  const [multiplierDraft, setMultiplierDraft] = useState<string>(
    String(DEFAULT_SMOOTH_SETTINGS.multiplier)
  );
  const [targetFpsDraft, setTargetFpsDraft] = useState<string>(
    String(DEFAULT_SMOOTH_SETTINGS.target_fps)
  );
  const [playbackFpsDraft, setPlaybackFpsDraft] = useState<string>(
    String(DEFAULT_SMOOTH_SETTINGS.slowmo_playback_fps)
  );

  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [probe, setProbe] = useState<SmoothVideoProbe | null>(null);
  const [probing, setProbing] = useState(false);
  const [probeError, setProbeError] = useState<string | null>(null);

  const [runtime, setRuntime] = useState<RuntimeInstallStatus | null>(null);
  const [installing, setInstalling] = useState(false);
  const [installProgress, setInstallProgress] = useState<RuntimeInstallProgress | null>(null);
  const [installError, setInstallError] = useState<string | null>(null);
  const [dragActive, setDragActive] = useState(false);

  const [rendering, setRendering] = useState(false);
  const [progress, setProgress] = useState<SmoothProgressEvent | null>(null);
  const [result, setResult] = useState<SmoothRenderResult | null>(null);
  const [keepIntermediates, setKeepIntermediates] = useState(false);
  const [queueNotice, setQueueNotice] = useState<string | null>(null);

  const lowVramWarning = !rendering && freeVramGb !== null && freeVramGb < 2.0;

  const activeRef = useRef(active);
  activeRef.current = active;
  const selectedPathRef = useRef<string | null>(selectedPath);
  selectedPathRef.current = selectedPath;

  const refreshRuntime = useCallback(async () => {
    try {
      const status = await invoke<RuntimeInstallStatus>("blur_runtime_status", {});
      setRuntime(status);
    } catch {
      // Non-fatal outside Tauri
    }
  }, []);

  useEffect(() => {
    invoke<SmoothSettings>("smooth_get_settings")
      .then((loaded) => {
        if (loaded && typeof loaded === "object") {
          const merged = { ...DEFAULT_SMOOTH_SETTINGS, ...loaded };
          setSettings(merged);
          setMultiplierDraft(String(merged.multiplier));
          setTargetFpsDraft(String(merged.target_fps));
          setPlaybackFpsDraft(String(merged.slowmo_playback_fps));
        }
      })
      .catch(() => {});
    void refreshRuntime();
  }, [refreshRuntime]);

  const persistSettings = useCallback((next: SmoothSettings) => {
    setSettings(next);
    invoke("smooth_set_settings", { settings: next }).catch(() => {});
  }, []);

  const probeFile = useCallback(async (filePath: string) => {
    const clean = filePath.trim();
    if (!clean) return;
    setSelectedPath(clean);
    setProbing(true);
    setProbeError(null);
    setResult(null);
    setProgress(null);
    try {
      const info = await invoke<SmoothVideoProbe>("smooth_probe_video", {
        path: clean,
      });
      setProbe(info);
    } catch (err) {
      setProbe(null);
      setProbeError(err instanceof Error ? err.message : String(err));
    } finally {
      setProbing(false);
    }
  }, []);

  useHandoff("smooth", (payload) => {
    if (payload.filePath) {
      void probeFile(payload.filePath);
    }
  });

  // Listen to throttled backend render & runtime install progress; clean up on unmount.
  useEffect(() => {
    let alive = true;
    const unlisteners: Array<() => void> = [];

    listen<SmoothProgressEvent>("x1t:smooth-progress", (ev) => {
      if (!alive) return;
      if (selectedPathRef.current && ev.input !== selectedPathRef.current) return;
      setProgress(ev);
    })
      .then((fn) => {
        if (alive) unlisteners.push(fn);
        else fn();
      })
      .catch(() => {});

    const onInstallProg = (ev: RuntimeInstallProgress) => {
      if (!alive) return;
      setInstallProgress(ev);
    };

    listen<RuntimeInstallProgress>("x1t:blur-runtime-progress", onInstallProg)
      .then((fn) => {
        if (alive) unlisteners.push(fn);
        else fn();
      })
      .catch(() => {});

    listen<RuntimeInstallProgress>("x1t:smooth-install-progress", onInstallProg)
      .then((fn) => {
        if (alive) unlisteners.push(fn);
        else fn();
      })
      .catch(() => {});

    return () => {
      alive = false;
      for (const fn of unlisteners) fn();
    };
  }, []);

  // Tauri native drag-drop listener (only active when Smooth Frame tab is visible).
  useEffect(() => {
    const tauri = getTauri();
    if (!tauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    const handlePayload = (payload: { type: string; paths?: string[] }) => {
      if (!activeRef.current) return;
      if (payload.type === "over" || payload.type === "enter") {
        setDragActive(true);
      } else if (payload.type === "leave") {
        setDragActive(false);
      } else if (payload.type === "drop") {
        setDragActive(false);
        const video = (payload.paths ?? []).find((p) => VIDEO_EXT.test(p));
        if (video) {
          void probeFile(video);
        }
      }
    };

    const setup = async () => {
      if (tauri.webview?.getCurrentWebview) {
        unlisten = await tauri.webview
          .getCurrentWebview()
          .onDragDropEvent((e) => handlePayload(e.payload));
      } else if (tauri.event?.listen) {
        unlisten = await tauri.event.listen("tauri://drag-drop", (e) => {
          if (activeRef.current && Array.isArray(e.payload?.paths)) {
            const video = e.payload.paths.find((p) => VIDEO_EXT.test(p));
            if (video) void probeFile(video);
          }
        });
      }
      if (cancelled && unlisten) unlisten();
    };
    setup().catch(() => {});

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [probeFile]);

  const handlePickVideo = useCallback(async () => {
    try {
      const picked = await invoke<string[] | null>("pick_videos");
      if (picked && picked.length > 0) {
        await probeFile(picked[0]);
      }
    } catch {
      // Cancelled or unavailable
    }
  }, [probeFile]);

  const handlePickOutputDir = useCallback(async () => {
    try {
      const folder = await invoke<string | null>("pick_folder", {
        current: settings.output_dir || null,
      });
      if (folder) {
        persistSettings({ ...settings, output_dir: folder });
      }
    } catch {
      // Cancelled
    }
  }, [persistSettings, settings]);

  const plan = useMemo(
    () =>
      evaluateSmoothPlan(probe, settings, {
        multiplierDraft,
        targetFpsDraft,
        playbackFpsDraft,
      }),
    [probe, settings, multiplierDraft, targetFpsDraft, playbackFpsDraft]
  );

  const scale05Available = useMemo(() => {
    if (!runtime) return true;
    return hasScale05Variant(runtime.installed_models, settings.model_variant);
  }, [runtime, settings.model_variant]);

  const modelOptions = useMemo(() => {
    const base = new Map<string, string>(
      KNOWN_MODELS.map((m) => [m.id, m.label])
    );
    if (runtime) {
      for (const file of runtime.installed_models) {
        const lower = file.toLowerCase();
        if (lower.includes("scale05") || lower.includes("_05")) continue;
        const stem = file.replace(/\.onnx$/i, "");
        if (!Array.from(base.keys()).some((k) => stem.toLowerCase().includes(k.replaceAll("-", "_").replaceAll(".", "")) || stem.toLowerCase().includes(k))) {
          base.set(stem, `${file} (Local)`);
        }
      }
    }
    if (!base.has(settings.model_variant)) {
      base.set(settings.model_variant, settings.model_variant);
    }
    return Array.from(base.entries()).map(([id, label]) => ({ id, label }));
  }, [runtime, settings.model_variant]);

  const handleMultiplierDraftChange = (val: string) => {
    setMultiplierDraft(val);
    const n = Number(val);
    if (val.trim() !== "" && !val.trim().endsWith(".") && Number.isFinite(n) && n > 0) {
      const next: SmoothSettings = { ...settings, multiplier: n };
      if (probe && settings.output_mode === "smooth_fps") {
        const syncedFps = Number((probe.source_fps * n).toFixed(2));
        next.target_fps = syncedFps;
        setTargetFpsDraft(String(syncedFps));
      }
      persistSettings(next);
    }
  };

  const handleTargetFpsDraftChange = (val: string) => {
    setTargetFpsDraft(val);
    const n = Number(val);
    if (val.trim() !== "" && !val.trim().endsWith(".") && Number.isFinite(n) && n > 0) {
      const next: SmoothSettings = { ...settings, target_fps: n };
      if (probe) {
        const syncedMult = Number((n / probe.source_fps).toFixed(3));
        next.multiplier = syncedMult;
        setMultiplierDraft(String(syncedMult));
      }
      persistSettings(next);
    }
  };

  const handlePlaybackFpsDraftChange = (val: string) => {
    setPlaybackFpsDraft(val);
    const n = Number(val);
    if (val.trim() !== "" && !val.trim().endsWith(".") && Number.isFinite(n) && n > 0) {
      persistSettings({ ...settings, slowmo_playback_fps: n });
    }
  };

  const handleApplyQuickPick = (mult: number, targetFps: number) => {
    setMultiplierDraft(String(mult));
    setTargetFpsDraft(String(targetFps));
    persistSettings({
      ...settings,
      multiplier: mult,
      target_fps: targetFps,
    });
  };

  const handleRender = async () => {
    if (!selectedPath || !probe || !plan.valid || rendering) return;
    setRendering(true);
    setResult(null);
    setProgress({
      input: selectedPath,
      stage: "init",
      frame: 0,
      total_frames: plan.expectedOutputFrames,
      percent: 0,
      fps: 0,
      message: "Starting X1T Smooth Frame...",
    });

    const effectiveSettings: SmoothSettings = {
      ...settings,
      multiplier:
        settings.output_mode === "smooth_fps" && settings.goal_mode === "target_fps"
          ? plan.effectiveMultiplier
          : Number(multiplierDraft) || settings.multiplier,
      target_fps:
        settings.output_mode === "smooth_fps" && settings.goal_mode === "target_fps"
          ? Number(targetFpsDraft) || settings.target_fps
          : plan.outputFps,
      slowmo_playback_fps:
        settings.output_mode === "slow_motion"
          ? Number(playbackFpsDraft) || settings.slowmo_playback_fps
          : settings.slowmo_playback_fps,
      flow_scale: !scale05Available && settings.flow_scale <= 0.75 ? 1.0 : settings.flow_scale,
    };

    try {
      const res = await invoke<SmoothRenderResult>("smooth_render", {
        path: selectedPath,
        settings: effectiveSettings,
      });
      setResult(res);
    } catch (err) {
      setResult({
        ok: false,
        input: selectedPath,
        output: null,
        engine: "ort_rife",
        active_ep: "",
        elapsed_ms: 0,
        warnings: [],
        error: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setRendering(false);
    }
  };

  const handleCancel = () => {
    invoke("smooth_cancel").catch(() => {});
  };

  const handleQueueAction = async (
    mode: "smooth" | "smooth_patch" | "smooth_blur"
  ) => {
    setQueueNotice(null);
    let paths: string[] = selectedPath ? [selectedPath] : [];
    if (paths.length === 0) {
      const picked = await invoke<string[] | null>("pick_videos").catch(() => null);
      if (!picked || picked.length === 0) return;
      paths = picked;
    }

    await invoke("smooth_set_settings", { settings }).catch(() => {});

    const kind =
      mode === "smooth"
        ? { kind: "smooth_frame" }
        : mode === "smooth_patch"
        ? {
            kind: "workflow",
            steps: [
              { step: "smooth_frame" },
              { step: "patch", bitrate_mbps: 16 },
            ],
            keep_intermediates: keepIntermediates,
          }
        : {
            kind: "workflow",
            steps: [{ step: "smooth_frame" }, { step: "blur" }],
            keep_intermediates: keepIntermediates,
          };

    try {
      const added = await invoke<unknown[]>("enqueue_tool_jobs", { paths, kind });
      setQueueNotice(
        `Queued ${added.length} job${added.length === 1 ? "" : "s"} (${
          mode === "smooth"
            ? "Smooth Frame"
            : mode === "smooth_patch"
            ? "Smooth → FPS Patcher"
            : "Smooth → X1T-Blur"
        }).`
      );
    } catch (err) {
      setQueueNotice(err instanceof Error ? err.message : String(err));
    }
  };

  const handleInstallRuntime = async () => {
    if (installing || rendering) return;
    setInstalling(true);
    setInstallError(null);
    setInstallProgress({
      component: "native-runtime",
      stage: "starting",
      downloaded_bytes: 0,
      total_bytes: 0,
      percent: 0,
      message: "Preparing ONNX Runtime & default RIFE model download...",
    });
    try {
      await invoke("blur_install_runtime", {});
      await refreshRuntime();
    } catch (err) {
      setInstallError(err instanceof Error ? err.message : String(err));
    } finally {
      setInstalling(false);
    }
  };

  const handleInstallGpuPack = async () => {
    if (installing || rendering) return;
    setInstalling(true);
    setInstallError(null);
    setInstallProgress({
      component: "gpu-pack",
      stage: "starting",
      downloaded_bytes: 0,
      total_bytes: 0,
      percent: 0,
      message: "Preparing ORT GPU + CUDA 12 / TensorRT 10 pack...",
    });
    try {
      const status = await invoke<RuntimeInstallStatus>("blur_install_gpu_pack", {});
      setRuntime(status);
    } catch (err) {
      setInstallError(err instanceof Error ? err.message : String(err));
    } finally {
      setInstalling(false);
    }
  };

  const handleInstallModel = async (variant: string) => {
    if (installing || rendering) return;
    setInstalling(true);
    setInstallError(null);
    setInstallProgress({
      component: variant,
      stage: "downloading",
      downloaded_bytes: 0,
      total_bytes: 0,
      percent: 0,
      message: `Downloading ${variant}...`,
    });
    try {
      const status = await invoke<RuntimeInstallStatus>("smooth_install_model", {
        variant,
      });
      setRuntime(status);
    } catch (err) {
      setInstallError(err instanceof Error ? err.message : String(err));
    } finally {
      setInstalling(false);
    }
  };

  const handleImportLocalModel = async () => {
    if (installing || rendering) return;
    setInstallError(null);
    try {
      const picked = await invoke<string | null>("smooth_pick_onnx_model");
      if (!picked) return;
      const status = await invoke<RuntimeInstallStatus>("smooth_import_local_model", {
        path: picked,
      });
      setRuntime(status);
      const file = picked.split(/[/\\]/).pop() ?? "";
      const stem = file.replace(/\.onnx$/i, "").replace(/(_scale05|_05x|_scale10|_10x)$/i, "");
      if (stem) {
        persistSettings({ ...settings, model_variant: stem });
      }
    } catch (err) {
      setInstallError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCancelInstall = () => {
    invoke("blur_cancel_runtime_install").catch(() => {});
  };

  const selectedModelInstalled = runtime
    ? isModelVariantInstalled(runtime.installed_models, settings.model_variant)
    : false;
  const selectedIsManifestModel = MANIFEST_MODEL_IDS.has(settings.model_variant);
  const runtimeReady = runtime ? runtime.native_ready : true;
  const canRender =
    Boolean(selectedPath && probe && plan.valid && runtimeReady) &&
    !rendering &&
    !probing &&
    !installing;
  const filename = selectedPath
    ? selectedPath.split(/[/\\]/).pop() ?? selectedPath
    : null;

  return (
    <div className="mx-auto flex max-w-[1180px] flex-col gap-5 p-[var(--x1t-pad)] text-[var(--text)]">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border)] pb-4">
        <div className="flex items-center gap-3">
          <div className="flex h-9 w-9 items-center justify-center rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[#E5384F]">
            <Sparkles className="h-4 w-4" />
          </div>
          <div>
            <h1 className="text-xl font-semibold tracking-tight text-[var(--text)]">
              X1T Smooth Frame
            </h1>
            <p className="text-xs text-[var(--muted)]">
              AI arbitrary-timestep RIFE frame interpolation for gameplay & slow motion
            </p>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {runtime && (
            <span
              className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] font-medium ${
                runtime.native_ready
                  ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
                  : "border-amber-500/30 bg-amber-500/10 text-amber-300"
              }`}
            >
              <Cpu className="h-3 w-3" />
              {runtime.native_ready
                ? `EP: ${formatEpPath(runtime.available_backends)}`
                : !runtime.ort_ready
                ? `ONNX Runtime missing · EP: ${formatEpPath(runtime.available_backends)}`
                : "No RIFE model installed"}
            </span>
          )}
          {runtime && !runtime.gpu_pack_installed && (
            <button
              type="button"
              disabled={installing || rendering}
              onClick={() => void handleInstallGpuPack()}
              title="Download optional CUDA 12 / TensorRT FP16 GPU Pack into ~/.x1t-hub/ort-gpu"
              className="inline-flex items-center gap-1.5 rounded-[8px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-2.5 py-1 text-[11px] font-medium text-[var(--accent-light)] transition-opacity hover:opacity-90 disabled:opacity-45"
            >
              <Download className="h-3 w-3" />
              Install CUDA/TRT Pack
            </button>
          )}
          <button
            type="button"
            onClick={() => void refreshRuntime()}
            title="Refresh runtime status"
            className="inline-flex h-8 w-8 items-center justify-center rounded-[8px] border border-[var(--border)] bg-[var(--surface)] text-[var(--text2)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--text)]"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {/* Runtime Setup / Download Progress Banner */}
      {((runtime && !runtime.native_ready) || installing || installError) && (
        <div className="flex flex-col gap-2.5 rounded-[12px] border border-amber-500/30 bg-amber-500/10 p-3.5 text-[12px]">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-amber-200">
              <Cpu className="h-4 w-4 shrink-0 text-amber-400" />
              <span>
                {installing && installProgress
                  ? `${installProgress.component}: ${installProgress.message}`
                  : !runtime?.ort_ready
                  ? "ONNX Runtime + RIFE model not installed yet (shared with X1T-Blur)."
                  : "ONNX Runtime ready — download a verified RIFE model or import a local .onnx."}
              </span>
            </div>
            <div className="flex items-center gap-2">
              {installing ? (
                <button
                  type="button"
                  onClick={handleCancelInstall}
                  className="inline-flex items-center gap-1 rounded-[7px] border border-rose-400/40 bg-rose-500/15 px-2.5 py-1 text-[11.5px] font-medium text-rose-200 hover:bg-rose-500/25"
                >
                  <Square className="h-3 w-3" />
                  Cancel
                </button>
              ) : (
                <>
                  <button
                    type="button"
                    disabled={rendering}
                    onClick={() => void handleInstallRuntime()}
                    className="inline-flex items-center gap-1.5 rounded-[7px] bg-[var(--accent)] px-3 py-1 text-[11.5px] font-semibold text-white hover:opacity-90 disabled:opacity-45"
                  >
                    <Download className="h-3.5 w-3.5" />
                    Install ORT + Default RIFE
                  </button>
                  <button
                    type="button"
                    disabled={rendering}
                    onClick={() => void handleImportLocalModel()}
                    className="inline-flex items-center gap-1.5 rounded-[7px] border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1 text-[11.5px] font-medium text-[var(--text)] hover:border-[var(--border-strong)] disabled:opacity-45"
                  >
                    <HardDriveUpload className="h-3.5 w-3.5" />
                    Import .onnx
                  </button>
                </>
              )}
            </div>
          </div>
          {installing && installProgress && (
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-black/25">
              <div
                className="h-full rounded-full bg-[var(--accent)] transition-[width] duration-150"
                style={{ width: `${Math.min(100, Math.max(0, installProgress.percent))}%` }}
              />
            </div>
          )}
          {installError && (
            <div className="flex items-center gap-1.5 text-rose-300">
              <XCircle className="h-3.5 w-3.5 shrink-0" />
              <span>{installError}</span>
            </div>
          )}
        </div>
      )}

      {/* Drop / Picker Zone */}
      <div
        onClick={() => void handlePickVideo()}
        role="button"
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            void handlePickVideo();
          }
        }}
        className={`flex cursor-pointer items-center justify-between gap-4 rounded-[12px] border border-dashed px-4 py-3.5 transition-colors ${
          dragActive
            ? "border-[var(--accent)] bg-[var(--accent-dim)]"
            : "border-[var(--border-strong)] bg-[var(--surface)] hover:border-[var(--accent-dim-border)] hover:bg-[var(--raised)]"
        }`}
      >
        <div className="flex min-w-0 items-center gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[8px] bg-[var(--raised)] text-[var(--accent-light)]">
            {probing ? (
              <RefreshCw className="h-4 w-4 animate-spin" />
            ) : (
              <Upload className="h-4 w-4" />
            )}
          </div>
          <div className="min-w-0">
            <div className="truncate text-[13px] font-medium">
              {filename ?? "Drop a gameplay clip here or click to select"}
            </div>
            <div className="truncate text-[11.5px] text-[var(--muted)]">
              {selectedPath ?? "Supports MP4, MOV, MKV, M4V, WebM — auto-probes FPS, VFR & caps"}
            </div>
          </div>
        </div>
        <span className="shrink-0 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-3 py-1.5 text-[12px] font-medium text-[var(--text2)]">
          Browse…
        </span>
      </div>

      {probeError && (
        <div className="flex items-center gap-2 rounded-[10px] border border-rose-500/30 bg-rose-500/10 px-3.5 py-2.5 text-[12.5px] text-rose-300">
          <XCircle className="h-4 w-4 shrink-0" />
          <span>{probeError}</span>
        </div>
      )}

      {/* Detected Video Info + VFR Warning */}
      {probe && (
        <div className="flex flex-col gap-2.5 rounded-[12px] border border-[var(--border)] bg-[var(--surface)] p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-[13px] font-semibold">
              <FileVideo className="h-4 w-4 text-[var(--accent-light)]" />
              <span>Detected Source Specs</span>
            </div>
            <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2.5 py-0.5 text-[11px] tabular-nums text-[var(--text2)]">
              {settings.output_mode === "smooth_fps"
                ? `Hard Cap: ${probe.smooth_max_multiplier.toFixed(2)}x (${formatFps(probe.smooth_max_fps)} FPS)`
                : `Slow-Mo Cap: ${probe.slowmo_max_multiplier.toFixed(0)}x (≤ 1000 FPS playback)`}
            </span>
          </div>

          <div className="x1t-cq-6 text-[12px] tabular-nums">
            <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2">
              <div className="text-[10.5px] text-[var(--muted)]">Source FPS</div>
              <div className="font-semibold text-[var(--text)]">
                {formatFps(probe.source_fps)} FPS
              </div>
            </div>
            <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2">
              <div className="text-[10.5px] text-[var(--muted)]">Resolution</div>
              <div className="font-semibold">
                {probe.width}×{probe.height}
              </div>
            </div>
            <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2">
              <div className="text-[10.5px] text-[var(--muted)]">Duration</div>
              <div className="font-semibold">{formatDuration(probe.duration_s)}</div>
            </div>
            <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2">
              <div className="text-[10.5px] text-[var(--muted)]">Est. Frames</div>
              <div className="font-semibold">
                {probe.estimated_frames.toLocaleString()}
              </div>
            </div>
            <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2">
              <div className="text-[10.5px] text-[var(--muted)]">Codec</div>
              <div className="font-semibold uppercase">{probe.codec}</div>
            </div>
            <div className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2">
              <div className="text-[10.5px] text-[var(--muted)]">Size / Audio</div>
              <div className="font-semibold">
                {formatBytes(probe.file_size_bytes)} · {probe.has_audio ? "Audio" : "Silent"}
              </div>
            </div>
          </div>

          {probe.is_vfr && (
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-[9px] border border-amber-500/30 bg-amber-500/10 px-3.5 py-2.5 text-[12px] text-amber-200">
              <div className="flex items-center gap-2">
                <AlertTriangle className="h-4 w-4 shrink-0 text-amber-400" />
                <span>
                  {probe.vfr_reason ?? "Variable Frame Rate detected."} Enable CFR normalization to prevent audio/pacing drift.
                </span>
              </div>
              <label className="flex cursor-pointer items-center gap-2 font-medium">
                <input
                  type="checkbox"
                  checked={settings.normalize_cfr}
                  onChange={(e) =>
                    persistSettings({ ...settings, normalize_cfr: e.target.checked })
                  }
                  className="accent-[var(--accent)]"
                />
                Normalize to CFR
              </label>
            </div>
          )}
        </div>
      )}

      {/* Main Two-Column Controls */}
      <div className="x1t-cq-smooth-grid">
        {/* Left: Output Mode, Goal Input & Live Preview */}
        <div className="x1t-cq-smooth-left flex min-w-0 flex-col gap-3.5 rounded-[12px] border border-[var(--border)] bg-[var(--surface)] p-4">
          {/* Output Mode Segmented Control */}
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[12.5px] font-semibold">Output Mode</span>
            <div className="inline-flex rounded-[8px] border border-[var(--border)] bg-[var(--raised)] p-0.5 text-[12px]">
              <button
                type="button"
                onClick={() =>
                  persistSettings({ ...settings, output_mode: "smooth_fps" })
                }
                className={`rounded-[6px] px-3 py-1 font-medium transition-colors ${
                  settings.output_mode === "smooth_fps"
                    ? "bg-[var(--accent)] text-white"
                    : "text-[var(--text2)] hover:text-[var(--text)]"
                }`}
              >
                Smooth FPS
              </button>
              <button
                type="button"
                onClick={() =>
                  persistSettings({
                    ...settings,
                    output_mode: "slow_motion",
                    goal_mode: "multiplier",
                  })
                }
                className={`rounded-[6px] px-3 py-1 font-medium transition-colors ${
                  settings.output_mode === "slow_motion"
                    ? "bg-[var(--accent)] text-white"
                    : "text-[var(--text2)] hover:text-[var(--text)]"
                }`}
              >
                Slow Motion
              </button>
            </div>
          </div>

          {settings.output_mode === "smooth_fps" ? (
            <>
              {/* Smooth FPS: Free Numeric Multiplier or Target FPS */}
              <div className="flex items-center justify-between gap-2">
                <span className="text-[12px] text-[var(--text2)]">Goal Type</span>
                <div className="inline-flex rounded-[8px] border border-[var(--border)] bg-[var(--raised)] p-0.5 text-[11.5px]">
                  <button
                    type="button"
                    onClick={() =>
                      persistSettings({ ...settings, goal_mode: "multiplier" })
                    }
                    className={`rounded-[6px] px-2.5 py-1 font-medium transition-colors ${
                      settings.goal_mode === "multiplier"
                        ? "bg-[var(--surface)] text-[var(--text)] shadow-sm"
                        : "text-[var(--muted)] hover:text-[var(--text)]"
                    }`}
                  >
                    Multiplier (x)
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      persistSettings({ ...settings, goal_mode: "target_fps" })
                    }
                    className={`rounded-[6px] px-2.5 py-1 font-medium transition-colors ${
                      settings.goal_mode === "target_fps"
                        ? "bg-[var(--surface)] text-[var(--text)] shadow-sm"
                        : "text-[var(--muted)] hover:text-[var(--text)]"
                    }`}
                  >
                    Target FPS
                  </button>
                </div>
              </div>

              <div className="x1t-cq-pair">
                <div>
                  <label className="mb-1 block text-[11.5px] font-medium text-[var(--text2)]">
                    {settings.goal_mode === "multiplier"
                      ? "Multiplier (e.g. 2, 2.5, 4)"
                      : "Target FPS (e.g. 120, 144, 240)"}
                  </label>
                  <div className="relative">
                    <input
                      type="text"
                      inputMode="decimal"
                      value={
                        settings.goal_mode === "multiplier"
                          ? multiplierDraft
                          : targetFpsDraft
                      }
                      onChange={(e) =>
                        settings.goal_mode === "multiplier"
                          ? handleMultiplierDraftChange(e.target.value)
                          : handleTargetFpsDraftChange(e.target.value)
                      }
                      placeholder={settings.goal_mode === "multiplier" ? "2.0" : "120"}
                      className="w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2 pr-12 text-[14px] font-semibold tabular-nums text-[var(--text)] outline-none transition-colors focus:border-[var(--accent)]"
                    />
                    <span className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 text-[11.5px] font-medium text-[var(--muted)]">
                      {settings.goal_mode === "multiplier" ? "×" : "FPS"}
                    </span>
                  </div>
                </div>

                <div className="flex flex-col justify-end">
                  <div className="mb-1 text-[11.5px] font-medium text-[var(--text2)]">
                    Quick Picks
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {(probe?.quick_picks ?? [
                      { label: "2x (120)", multiplier: 2, target_fps: 120 },
                      { label: "3x (180)", multiplier: 3, target_fps: 180 },
                      { label: "4x (240)", multiplier: 4, target_fps: 240 },
                    ]).map((chip) => {
                      const activeChip =
                        Math.abs(plan.effectiveMultiplier - chip.multiplier) < 0.01;
                      return (
                        <button
                          key={chip.label}
                          type="button"
                          onClick={() =>
                            handleApplyQuickPick(chip.multiplier, chip.target_fps)
                          }
                          className={`rounded-[7px] border px-2.5 py-1.5 text-[11.5px] font-medium tabular-nums transition-colors ${
                            activeChip
                              ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                              : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
                          }`}
                        >
                          {chip.label}
                        </button>
                      );
                    })}
                  </div>
                </div>
              </div>
            </>
          ) : (
            <>
              {/* Slow Motion: Multiplier + Playback FPS + Audio (Target FPS hidden) */}
              <div className="x1t-cq-pair">
                <div>
                  <label className="mb-1 block text-[11.5px] font-medium text-[var(--text2)]">
                    Slow-Mo Multiplier (1x – 16x)
                  </label>
                  <div className="relative">
                    <input
                      type="text"
                      inputMode="decimal"
                      value={multiplierDraft}
                      onChange={(e) => handleMultiplierDraftChange(e.target.value)}
                      placeholder="4"
                      className="w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2 pr-9 text-[14px] font-semibold tabular-nums text-[var(--text)] outline-none transition-colors focus:border-[var(--accent)]"
                    />
                    <span className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 text-[11.5px] font-medium text-[var(--muted)]">
                      ×
                    </span>
                  </div>
                </div>

                <div>
                  <div className="mb-1 flex items-center justify-between">
                    <label className="text-[11.5px] font-medium text-[var(--text2)]">
                      Playback FPS
                    </label>
                    <div className="flex gap-1 text-[10.5px]">
                      {probe && (
                        <button
                          type="button"
                          onClick={() =>
                            handlePlaybackFpsDraftChange(formatFps(probe.source_fps))
                          }
                          className="rounded border border-[var(--border)] bg-[var(--raised)] px-1.5 py-0.5 text-[var(--text2)] hover:text-[var(--text)]"
                        >
                          Src ({formatFps(probe.source_fps)})
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() => handlePlaybackFpsDraftChange("60")}
                        className="rounded border border-[var(--border)] bg-[var(--raised)] px-1.5 py-0.5 text-[var(--text2)] hover:text-[var(--text)]"
                      >
                        60
                      </button>
                    </div>
                  </div>
                  <div className="relative">
                    <input
                      type="text"
                      inputMode="decimal"
                      value={playbackFpsDraft}
                      onChange={(e) => handlePlaybackFpsDraftChange(e.target.value)}
                      placeholder="60"
                      className="w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2 pr-12 text-[14px] font-semibold tabular-nums text-[var(--text)] outline-none transition-colors focus:border-[var(--accent)]"
                    />
                    <span className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 text-[11.5px] font-medium text-[var(--muted)]">
                      FPS
                    </span>
                  </div>
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2">
                <span className="text-[12px] text-[var(--text2)]">
                  Slow-Mo Audio
                </span>
                <div className="inline-flex gap-1.5 text-[11.5px]">
                  <button
                    type="button"
                    onClick={() =>
                      persistSettings({ ...settings, slowmo_audio: "mute" })
                    }
                    className={`inline-flex items-center gap-1.5 rounded-[6px] border px-2.5 py-1 font-medium transition-colors ${
                      settings.slowmo_audio === "mute"
                        ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                        : "border-[var(--border)] bg-[var(--surface)] text-[var(--text2)]"
                    }`}
                  >
                    <VolumeX className="h-3.5 w-3.5" />
                    Mute
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      persistSettings({ ...settings, slowmo_audio: "stretch" })
                    }
                    className={`inline-flex items-center gap-1.5 rounded-[6px] border px-2.5 py-1 font-medium transition-colors ${
                      settings.slowmo_audio === "stretch"
                        ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                        : "border-[var(--border)] bg-[var(--surface)] text-[var(--text2)]"
                    }`}
                  >
                    <Volume2 className="h-3.5 w-3.5" />
                    Stretch (atempo)
                  </button>
                </div>
              </div>
            </>
          )}

          {/* Live Output Preview Badge / Panel */}
          <div className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3 tabular-nums">
            <div className="mb-1.5 flex items-center justify-between text-[11px] font-medium uppercase tracking-wide text-[var(--muted)]">
              <span>Live Output Preview</span>
              {probe && (
                <span className="text-[var(--accent-light)]">
                  {plan.effectiveMultiplier.toFixed(2)}× RIFE
                </span>
              )}
            </div>
            {probe ? (
              <div className="x1t-cq-3 text-[12.5px]">
                <div>
                  <div className="text-[11px] text-[var(--muted)]">Frame Rate</div>
                  <div className="font-semibold">
                    {formatFps(probe.source_fps)} → {formatFps(plan.outputFps)} FPS
                  </div>
                </div>
                <div>
                  <div className="text-[11px] text-[var(--muted)]">Output Frames</div>
                  <div className="font-semibold">
                    {plan.expectedOutputFrames.toLocaleString()}
                  </div>
                </div>
                <div>
                  <div className="text-[11px] text-[var(--muted)]">Duration</div>
                  <div className="font-semibold">
                    {formatDuration(probe.duration_s)} →{" "}
                    {formatDuration(plan.outputDurationS)}
                  </div>
                </div>
              </div>
            ) : (
              <div className="text-[12px] text-[var(--muted)]">
                Select a video to compute exact target FPS, frame count, and caps.
              </div>
            )}
          </div>

          {/* Hard Cap Error & Soft Warnings */}
          {plan.error && (
            <div className="flex items-center gap-2 rounded-[8px] border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-300">
              <XCircle className="h-4 w-4 shrink-0" />
              <span>{plan.error}</span>
            </div>
          )}

          {plan.warnings.length > 0 && (
            <div className="flex flex-col gap-1.5 rounded-[8px] border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-[12px] text-amber-200">
              {plan.warnings.map((w) => (
                <div key={w} className="flex items-center justify-between gap-2">
                  <span className="flex items-center gap-2">
                    <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-400" />
                    {w}
                  </span>
                  {w.includes("H.265") && settings.preset === "mp4_h264" && (
                    <button
                      type="button"
                      onClick={() =>
                        persistSettings({ ...settings, preset: "mp4_hevc" })
                      }
                      className="shrink-0 rounded border border-amber-400/40 bg-amber-400/15 px-2 py-0.5 text-[11px] font-medium text-amber-100 hover:bg-amber-400/25"
                    >
                      Use H.265
                    </button>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>

        {/* Right: AI Quality, Model & Encode Settings */}
        <div className="x1t-cq-smooth-right flex min-w-0 flex-col gap-3 rounded-[12px] border border-[var(--border)] bg-[var(--surface)] p-4">
          <div className="flex items-center gap-2 text-[12.5px] font-semibold">
            <SlidersHorizontal className="h-4 w-4 text-[var(--accent-light)]" />
            <span>Quality & Encoding</span>
          </div>

          {/* Model Selector + On-Demand Download & Local Import */}
          <div>
            <div className="mb-1 flex items-center justify-between gap-2">
              <label className="text-[11.5px] font-medium text-[var(--text2)]">
                RIFE ONNX Model
              </label>
              <span
                className={`text-[10.5px] font-medium ${
                  selectedModelInstalled ? "text-emerald-300" : "text-amber-300"
                }`}
              >
                {selectedModelInstalled ? "Installed" : "Not installed"}
              </span>
            </div>
            <div className="flex items-center gap-1.5">
              <select
                value={settings.model_variant}
                onChange={(e) =>
                  persistSettings({ ...settings, model_variant: e.target.value })
                }
                className="min-w-0 flex-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1.5 text-[12.5px] text-[var(--text)] outline-none focus:border-[var(--accent)]"
              >
                {modelOptions.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.label}
                  </option>
                ))}
              </select>
              {!selectedModelInstalled && selectedIsManifestModel && (
                <button
                  type="button"
                  disabled={installing || rendering}
                  onClick={() => void handleInstallModel(settings.model_variant)}
                  title="Download & SHA-256 verify this model"
                  className="inline-flex shrink-0 items-center gap-1 rounded-[8px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-2.5 py-1.5 text-[11.5px] font-medium text-[var(--accent-light)] hover:opacity-90 disabled:opacity-45"
                >
                  <Download className="h-3.5 w-3.5" />
                  Get
                </button>
              )}
              <button
                type="button"
                disabled={installing || rendering}
                onClick={() => void handleImportLocalModel()}
                title="Import a local .onnx RIFE model into ~/.x1t-hub/runtime/blur/models"
                className="inline-flex shrink-0 items-center gap-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1.5 text-[11.5px] font-medium text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)] disabled:opacity-45"
              >
                <HardDriveUpload className="h-3.5 w-3.5" />
                Import
              </button>
            </div>
          </div>

          {/* Flow Scale */}
          <div>
            <div className="mb-1 flex items-center justify-between">
              <span className="text-[11.5px] font-medium text-[var(--text2)]">
                Flow Scale (HUD & Fast-Motion)
              </span>
              {!scale05Available && (
                <span className="text-[10.5px] text-amber-300">
                  scale05 missing
                </span>
              )}
            </div>
            <div className="grid grid-cols-2 gap-2 text-[12px]">
              <button
                type="button"
                onClick={() => persistSettings({ ...settings, flow_scale: 1.0 })}
                className={`rounded-[8px] border px-2.5 py-1.5 font-medium transition-colors ${
                  settings.flow_scale > 0.75 || !scale05Available
                    ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                    : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)]"
                }`}
              >
                1.0 (Standard)
              </button>
              <button
                type="button"
                disabled={!scale05Available}
                title={
                  scale05Available
                    ? "0.5x optical flow for fast camera flicks / 1440p-4K VRAM savings"
                    : "Selected model has no scale05 .onnx variant installed"
                }
                onClick={() => persistSettings({ ...settings, flow_scale: 0.5 })}
                className={`rounded-[8px] border px-2.5 py-1.5 font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-45 ${
                  scale05Available && settings.flow_scale <= 0.75
                    ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                    : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)]"
                }`}
              >
                0.5 (Fast / 4K)
              </button>
            </div>
          </div>

          {/* Scene Cut Detection */}
          <div className="rounded-[9px] border border-[var(--border)] bg-[var(--raised)] p-2.5">
            <div className="flex items-center justify-between">
              <label className="flex cursor-pointer items-center gap-2 text-[12px] font-medium">
                <input
                  type="checkbox"
                  checked={settings.scene_detect}
                  onChange={(e) =>
                    persistSettings({ ...settings, scene_detect: e.target.checked })
                  }
                  className="accent-[var(--accent)]"
                />
                <Scissors className="h-3.5 w-3.5 text-[var(--muted)]" />
                Scene Cut Detection
              </label>
              <span className="text-[11px] tabular-nums text-[var(--muted)]">
                {settings.sc_threshold.toFixed(2)}
              </span>
            </div>
            {settings.scene_detect && (
              <input
                type="range"
                min={0.05}
                max={0.4}
                step={0.01}
                value={settings.sc_threshold}
                onChange={(e) =>
                  persistSettings({
                    ...settings,
                    sc_threshold: Number(e.target.value),
                  })
                }
                className="mt-2 w-full accent-[var(--accent)]"
              />
            )}
          </div>

          {/* Output Preset & Encoder */}
          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label className="mb-1 block text-[11.5px] font-medium text-[var(--text2)]">
                Output Preset
              </label>
              <select
                value={settings.preset}
                onChange={(e) =>
                  persistSettings({
                    ...settings,
                    preset: e.target.value as OutputPreset,
                  })
                }
                className="w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1.5 text-[12px] text-[var(--text)] outline-none focus:border-[var(--accent)]"
              >
                {OUTPUT_PRESETS.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label className="mb-1 block text-[11.5px] font-medium text-[var(--text2)]">
                Encoder / GPU
              </label>
              <select
                value={settings.gpu_type}
                onChange={(e) =>
                  persistSettings({ ...settings, gpu_type: e.target.value })
                }
                className="w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1.5 text-[12px] text-[var(--text)] outline-none focus:border-[var(--accent)]"
              >
                <option value="nvidia">NVIDIA NVENC</option>
                <option value="amd">AMD AMF</option>
                <option value="intel">Intel QSV</option>
                <option value="cpu">CPU (x264/x265)</option>
              </select>
            </div>
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label className="mb-1 block text-[11.5px] font-medium text-[var(--text2)]">
                CQ / CRF Quality
              </label>
              <input
                type="number"
                min={1}
                max={35}
                value={settings.quality}
                disabled={settings.preset === "pro_res"}
                onChange={(e) =>
                  persistSettings({
                    ...settings,
                    quality: Math.max(1, Math.min(35, Number(e.target.value) || 16)),
                  })
                }
                className="w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1.5 text-[12px] tabular-nums text-[var(--text)] outline-none focus:border-[var(--accent)] disabled:opacity-45"
              />
            </div>

            <div>
              <label className="mb-1 block text-[11.5px] font-medium text-[var(--text2)]">
                Output Folder
              </label>
              <button
                type="button"
                onClick={() => void handlePickOutputDir()}
                className="flex w-full items-center justify-between gap-1.5 truncate rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1.5 text-[12px] text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
              >
                <span className="truncate">
                  {settings.output_dir || "Same as source"}
                </span>
                <FolderOpen className="h-3.5 w-3.5 shrink-0" />
              </button>
            </div>
          </div>
        </div>
      </div>

      {/* Render Action & Progress */}
      <div className="flex flex-col gap-3 rounded-[12px] border border-[var(--border)] bg-[var(--surface)] p-4">
        {lowVramWarning && freeVramGb !== null && (
          <LowVramBanner freeVramGb={freeVramGb} />
        )}
        <div className="flex flex-wrap items-center justify-between gap-3">
          <RenderStatusLine
            rendering={rendering}
            progress={progress}
            runtimeReady={runtimeReady}
          />

          <div className="flex items-center gap-2">
            {rendering ? (
              <button
                type="button"
                onClick={handleCancel}
                className="inline-flex items-center gap-1.5 rounded-[8px] border border-rose-500/40 bg-rose-500/15 px-4 py-2 text-[12.5px] font-semibold text-rose-200 transition-colors hover:bg-rose-500/25"
              >
                <Square className="h-3.5 w-3.5" />
                Cancel
              </button>
            ) : (
              <button
                type="button"
                disabled={!canRender}
                onClick={() => void handleRender()}
                className="x1t-cta x1t-press inline-flex items-center gap-1.5 rounded-[9px] bg-[var(--accent)] px-4 py-2 text-[12.5px] font-semibold text-white transition-[background-color,transform] duration-150 ease-[var(--ease-out)] hover:bg-[var(--accent-hover)] disabled:cursor-not-allowed disabled:opacity-45"
              >
                <Play className="h-3.5 w-3.5" />
                Interpolate Video
              </button>
            )}
          </div>
        </div>

        {/* Batch Queue & Chaining Controls */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border)] pt-2.5 text-[11.5px]">
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              disabled={installing || !runtimeReady}
              onClick={() => void handleQueueAction("smooth")}
              className="inline-flex items-center gap-1 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1 font-medium text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)] disabled:opacity-45"
            >
              <ListOrdered className="h-3.5 w-3.5" />
              {selectedPath ? "Send to Batch Queue" : "Batch Pick Videos…"}
            </button>
            <button
              type="button"
              disabled={installing || !runtimeReady}
              onClick={() => void handleQueueAction("smooth_patch")}
              className="inline-flex items-center gap-1 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1 font-medium text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)] disabled:opacity-45"
            >
              <Link2 className="h-3.5 w-3.5" />
              Chain → FPS Patcher
            </button>
            <button
              type="button"
              disabled={installing || !runtimeReady}
              onClick={() => void handleQueueAction("smooth_blur")}
              className="inline-flex items-center gap-1 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1 font-medium text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)] disabled:opacity-45"
            >
              <Link2 className="h-3.5 w-3.5" />
              Chain → X1T-Blur
            </button>
          </div>

          <label className="flex cursor-pointer items-center gap-1.5 text-[11px] text-[var(--muted)]">
            <input
              type="checkbox"
              checked={keepIntermediates}
              onChange={(e) => setKeepIntermediates(e.target.checked)}
              className="accent-[var(--accent)]"
            />
            Keep intermediates
          </label>
        </div>

        {queueNotice && (
          <div className="text-[11.5px] text-[var(--accent-light)]">{queueNotice}</div>
        )}

        {(rendering || progress) && (
          <div className="flex flex-col gap-1">
            <div className="h-2 w-full overflow-hidden rounded-full bg-[var(--raised)]">
              <div
                className="h-full rounded-full bg-[var(--accent)] transition-[width] duration-150"
                style={{ width: `${Math.min(100, Math.max(0, progress?.percent ?? 0))}%` }}
              />
            </div>
            <div className="flex justify-between text-[11px] tabular-nums text-[var(--muted)]">
              <span>
                {(progress?.frame ?? 0).toLocaleString()} /{" "}
                {(progress?.total_frames ?? 0).toLocaleString()} frames
              </span>
              <span>{(progress?.percent ?? 0).toFixed(1)}%</span>
            </div>
          </div>
        )}

        {result && (
          <div
            className={`flex flex-wrap items-center justify-between gap-3 rounded-[9px] border px-3.5 py-2.5 text-[12px] ${
              result.ok
                ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-200"
                : "border-rose-500/30 bg-rose-500/10 text-rose-200"
            }`}
          >
            <div className="flex min-w-0 items-center gap-2">
              {result.ok ? (
                <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
              ) : (
                <XCircle className="h-4 w-4 shrink-0 text-rose-400" />
              )}
              <span className="truncate">
                {result.ok
                  ? `Saved via ${result.active_ep || result.engine} in ${(result.elapsed_ms / 1000).toFixed(1)}s: ${result.output}`
                  : result.error ?? "Render failed"}
              </span>
            </div>

            {result.ok && result.output && (
              <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  onClick={() =>
                    void invoke("reveal_file", { path: result.output }).catch(() => {})
                  }
                  className="inline-flex items-center gap-1 rounded-[6px] border border-emerald-400/30 bg-emerald-400/10 px-2.5 py-1 text-[11.5px] font-medium hover:bg-emerald-400/20"
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  Reveal
                </button>
                <button
                  type="button"
                  onClick={() =>
                    sendToFpsPatcher({ filePath: result.output!, source: "smooth" })
                  }
                  className="inline-flex items-center gap-1 rounded-[6px] border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1 text-[11.5px] font-medium text-[var(--text)] hover:border-[var(--border-strong)]"
                >
                  <Gauge className="h-3.5 w-3.5" />
                  FPS Patcher
                </button>
                <button
                  type="button"
                  onClick={() =>
                    sendToBlur({ filePath: result.output!, source: "smooth" })
                  }
                  className="inline-flex items-center gap-1 rounded-[6px] border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1 text-[11.5px] font-medium text-[var(--text)] hover:border-[var(--border-strong)]"
                >
                  <Wind className="h-3.5 w-3.5" />
                  X1T-Blur
                </button>
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

export const SmoothFrameTab = memo(SmoothFrameTabInner);
