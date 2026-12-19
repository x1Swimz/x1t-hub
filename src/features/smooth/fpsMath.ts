import type { SmoothSettings, SmoothVideoProbe } from "./types";

export const MAX_MULTIPLIER_CAP = 16.0;
export const MAX_FPS_CAP = 1000.0;

export interface SmoothDrafts {
  multiplierDraft: string;
  targetFpsDraft: string;
  playbackFpsDraft: string;
}

export interface EvaluatedSmoothPlan {
  valid: boolean;
  error: string | null;
  warnings: string[];
  effectiveMultiplier: number;
  outputFps: number;
  expectedOutputFrames: number;
  outputDurationS: number;
  audioStretchRatio: number | null;
}

export function computeSmoothMaxMultiplier(sourceFps: number): number {
  if (!Number.isFinite(sourceFps) || sourceFps <= 0) return 1.0;
  const scaled = Math.floor((MAX_FPS_CAP / sourceFps) * 100.0) / 100.0;
  return Math.max(1.0, Math.min(MAX_MULTIPLIER_CAP, scaled));
}

export function expectedInterpolatedFrameCount(
  inputFrames: number,
  multiplier: number
): number {
  if (inputFrames <= 1) return Math.max(0, inputFrames);
  return Math.floor((inputFrames - 1) * multiplier + 1e-9) + 1;
}

function parseDraftNumber(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed === "." || trimmed.endsWith(".")) return null;
  const n = Number(trimmed);
  return Number.isFinite(n) ? n : null;
}

export function evaluateSmoothPlan(
  probe: SmoothVideoProbe | null,
  settings: SmoothSettings,
  drafts: SmoothDrafts
): EvaluatedSmoothPlan {
  if (!probe || !Number.isFinite(probe.source_fps) || probe.source_fps <= 0) {
    return {
      valid: false,
      error: null,
      warnings: [],
      effectiveMultiplier: settings.multiplier,
      outputFps: settings.target_fps,
      expectedOutputFrames: 0,
      outputDurationS: 0,
      audioStretchRatio: null,
    };
  }

  const warnings: string[] = [];
  let effectiveMultiplier = 1.0;
  let outputFps = probe.source_fps;
  let audioStretchRatio: number | null = null;

  if (settings.output_mode === "smooth_fps") {
    let rawMult: number;
    if (settings.goal_mode === "multiplier") {
      const parsed = parseDraftNumber(drafts.multiplierDraft);
      if (parsed === null) {
        return {
          valid: false,
          error: "Enter a valid numeric multiplier (e.g., 2 or 2.5).",
          warnings: [],
          effectiveMultiplier: 1.0,
          outputFps: probe.source_fps,
          expectedOutputFrames: probe.estimated_frames,
          outputDurationS: probe.duration_s,
          audioStretchRatio: null,
        };
      }
      rawMult = parsed;
    } else {
      const parsedFps = parseDraftNumber(drafts.targetFpsDraft);
      if (parsedFps === null || parsedFps <= 0) {
        return {
          valid: false,
          error: "Enter a valid positive target FPS (e.g., 120 or 240).",
          warnings: [],
          effectiveMultiplier: 1.0,
          outputFps: probe.source_fps,
          expectedOutputFrames: probe.estimated_frames,
          outputDurationS: probe.duration_s,
          audioStretchRatio: null,
        };
      }
      rawMult = parsedFps / probe.source_fps;
    }

    if (rawMult < 1.0 - 1e-6) {
      return {
        valid: false,
        error: `Multiplier must be >= 1.0x (target >= ${formatFps(probe.source_fps)} FPS).`,
        warnings: [],
        effectiveMultiplier: rawMult,
        outputFps: probe.source_fps * rawMult,
        expectedOutputFrames: probe.estimated_frames,
        outputDurationS: probe.duration_s,
        audioStretchRatio: null,
      };
    }

    const rawFps = probe.source_fps * rawMult;
    if (
      rawMult > probe.smooth_max_multiplier + 1e-9 ||
      rawFps > MAX_FPS_CAP + 1e-6
    ) {
      return {
        valid: false,
        error: `Exceeds hard cap for this ${formatFps(probe.source_fps)} FPS clip: max ${probe.smooth_max_multiplier.toFixed(2)}x (${formatFps(probe.smooth_max_fps)} FPS).`,
        warnings: [],
        effectiveMultiplier: rawMult,
        outputFps: rawFps,
        expectedOutputFrames: expectedInterpolatedFrameCount(
          probe.estimated_frames,
          rawMult
        ),
        outputDurationS: probe.duration_s,
        audioStretchRatio: null,
      };
    }

    effectiveMultiplier = Math.max(1.0, rawMult);
    outputFps = Math.min(MAX_FPS_CAP, probe.source_fps * effectiveMultiplier);
  } else {
    const parsedMult = parseDraftNumber(drafts.multiplierDraft);
    if (parsedMult === null) {
      return {
        valid: false,
        error: "Enter a valid Slow Motion multiplier (1.0x – 16.0x).",
        warnings: [],
        effectiveMultiplier: 1.0,
        outputFps: settings.slowmo_playback_fps,
        expectedOutputFrames: probe.estimated_frames,
        outputDurationS: probe.duration_s,
        audioStretchRatio: null,
      };
    }
    if (parsedMult < 1.0 - 1e-6) {
      return {
        valid: false,
        error: "Slow Motion multiplier must be >= 1.0x.",
        warnings: [],
        effectiveMultiplier: parsedMult,
        outputFps: settings.slowmo_playback_fps,
        expectedOutputFrames: probe.estimated_frames,
        outputDurationS: probe.duration_s,
        audioStretchRatio: null,
      };
    }
    if (parsedMult > MAX_MULTIPLIER_CAP + 1e-9) {
      return {
        valid: false,
        error: `Slow Motion multiplier ${parsedMult.toFixed(2)}x exceeds hard cap ${MAX_MULTIPLIER_CAP}x.`,
        warnings: [],
        effectiveMultiplier: parsedMult,
        outputFps: settings.slowmo_playback_fps,
        expectedOutputFrames: expectedInterpolatedFrameCount(
          probe.estimated_frames,
          parsedMult
        ),
        outputDurationS: probe.duration_s,
        audioStretchRatio: null,
      };
    }

    const parsedPlayback = parseDraftNumber(drafts.playbackFpsDraft);
    if (
      parsedPlayback === null ||
      parsedPlayback <= 0 ||
      parsedPlayback > MAX_FPS_CAP
    ) {
      return {
        valid: false,
        error: `Playback FPS must be between 1 and ${MAX_FPS_CAP}.`,
        warnings: [],
        effectiveMultiplier: parsedMult,
        outputFps: parsedPlayback ?? 0,
        expectedOutputFrames: expectedInterpolatedFrameCount(
          probe.estimated_frames,
          parsedMult
        ),
        outputDurationS: probe.duration_s,
        audioStretchRatio: null,
      };
    }

    effectiveMultiplier = Math.max(1.0, parsedMult);
    outputFps = parsedPlayback;
    if (settings.slowmo_audio === "stretch" && probe.has_audio) {
      audioStretchRatio = outputFps / (probe.source_fps * effectiveMultiplier);
    }
  }

  if (effectiveMultiplier > 8.0 + 1e-6) {
    warnings.push(
      `High interpolation ratio (${effectiveMultiplier.toFixed(2)}x) may cause warping on fast camera flicks.`
    );
  }
  if (outputFps > 480.0 + 1e-6) {
    warnings.push(
      `Output ${formatFps(outputFps)} FPS exceeds 480 FPS; decoder or player limits may apply.`
    );
  }
  if (settings.output_mode === "smooth_fps" && settings.preset === "mp4_h264") {
    const is4k = Math.max(probe.width, probe.height) >= 3840;
    if ((is4k && outputFps > 120.0 + 1e-6) || outputFps > 300.0 + 1e-6) {
      warnings.push(
        "H.264 NVENC level limits may reject this frame rate. Switch to MP4 H.265/HEVC or Slow Motion."
      );
    }
  }

  const expectedOutputFrames = expectedInterpolatedFrameCount(
    probe.estimated_frames,
    effectiveMultiplier
  );
  const outputDurationS =
    expectedOutputFrames > 0 && outputFps > 0
      ? expectedOutputFrames / outputFps
      : probe.duration_s > 0
      ? probe.duration_s *
        ((probe.source_fps * effectiveMultiplier) / Math.max(1, outputFps))
      : 0;

  return {
    valid: true,
    error: null,
    warnings,
    effectiveMultiplier,
    outputFps,
    expectedOutputFrames,
    outputDurationS,
    audioStretchRatio,
  };
}

export function hasScale05Variant(
  installedModels: string[],
  modelVariant: string
): boolean {
  const norm = modelVariant.trim().toLowerCase().replaceAll("-", "_");
  const compact = norm.replaceAll(".", "");
  return installedModels.some((name) => {
    const lower = name.toLowerCase();
    return (
      lower.endsWith(".onnx") &&
      (lower.includes(norm) || lower.includes(compact)) &&
      (lower.includes("scale05") || lower.includes("05x") || lower.includes("_05"))
    );
  });
}

export function formatFps(fps: number): string {
  if (!Number.isFinite(fps) || fps <= 0) return "0";
  return Math.abs(fps - Math.round(fps)) < 0.05
    ? `${Math.round(fps)}`
    : fps.toFixed(2);
}

export function formatDuration(secs: number): string {
  if (!Number.isFinite(secs) || secs <= 0) return "0.0s";
  if (secs < 60) return `${secs.toFixed(1)}s`;
  const m = Math.floor(secs / 60);
  const rem = secs - m * 60;
  return `${m}m ${rem.toFixed(1)}s`;
}

export function formatBytes(bytes: number | null): string {
  if (!bytes || bytes <= 0) return "—";
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  if (bytes < 1024 * 1024 * 1024)
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}
