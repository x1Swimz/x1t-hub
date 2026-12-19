"use client";

import type { CheckerResult, StreamInfo } from "@/features/checker/CheckerTab";
import { invoke } from "@/lib/tauri";

const FEEDBACK_RUNS_STORAGE_KEY = "x1t_fps_feedback_runs_v1";
const FEEDBACK_LINKS_STORAGE_KEY = "x1t_checker_fps_links_v1";
const MAX_RECORDS = 100;

export const FPS_FEEDBACK_CHANGE_EVENT = "x1t:fps-feedback-change";

export interface FpsPatchRunRecord {
  id: string;
  timestamp: string;
  fileName: string;
  sourcePath: string;
  outputPath: string;
  strategy: string;
  platformProfile: string;
  preUploadReadinessScore: number | null;
  targetFps: number | null;
  targetBitrateMbps: number | null;
  source: "local" | "history";
}

export interface RawFpsHistoryRecord {
  job_id?: string;
  timestamp?: string;
  src?: string;
  output?: string;
  timescale?: number;
  strategy?: string;
  platform_profile?: string;
  rolled_back?: boolean;
}

export interface CheckerPostMetrics {
  videoId: string;
  videoUrl: string;
  authorHandle: string;
  checkedAt: string;
  vqScore: number | null;
  healthScore: number;
  healthGrade: string;
  hasHevc: boolean;
  hevcResolution: string | null;
  hevcFps: number | null;
  hevcBitrateMbps: number | null;
  bestFps: number | null;
  bestBitrateMbps: number | null;
}

export type MetricVerdict = "retained" | "degraded" | "unknown";

export interface FeedbackComparison {
  id: string;
  linkedAt: string;
  patchRun: FpsPatchRunRecord;
  postMetrics: CheckerPostMetrics;
  verdicts: {
    vq: MetricVerdict;
    hevc: MetricVerdict;
    fps60: MetricVerdict;
    bitrate: MetricVerdict;
  };
}

export interface RecordFpsPatchRunInput {
  id?: string;
  timestamp?: string;
  sourcePath: string;
  outputPath?: string | null;
  strategy: string;
  platformProfile: string;
  preUploadReadinessScore?: number | null;
  targetFps?: number | null;
  targetBitrateMbps?: number | null;
}

function baseName(pathStr: string): string {
  const normalized = pathStr.trim();
  if (!normalized) return "video";
  return normalized.split(/[/\\]/).pop() || normalized;
}

function normalizePathKey(pathStr: string): string {
  return pathStr.trim().replace(/\//g, "\\").toLowerCase();
}

function toFiniteNumberOrNull(val: unknown): number | null {
  return typeof val === "number" && Number.isFinite(val) ? val : null;
}

function safeTimestampMs(iso: string): number {
  const parsed = Date.parse(iso);
  return Number.isFinite(parsed) ? parsed : 0;
}

function emitFeedbackChange(): void {
  if (typeof window === "undefined") return;
  try {
    window.dispatchEvent(new CustomEvent(FPS_FEEDBACK_CHANGE_EVENT));
  } catch {}
}

function sanitizeFpsPatchRunRecord(raw: unknown): FpsPatchRunRecord | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Record<string, unknown>;
  const id = typeof r.id === "string" && r.id.trim() ? r.id.trim() : "";
  const timestamp =
    typeof r.timestamp === "string" && r.timestamp.trim()
      ? r.timestamp.trim()
      : new Date(0).toISOString();
  const sourcePath = typeof r.sourcePath === "string" ? r.sourcePath : "";
  const outputPath = typeof r.outputPath === "string" ? r.outputPath : sourcePath;
  const fileName =
    typeof r.fileName === "string" && r.fileName.trim()
      ? r.fileName.trim()
      : baseName(outputPath || sourcePath);
  if (!id || (!fileName && !outputPath && !sourcePath)) return null;

  return {
    id,
    timestamp,
    fileName,
    sourcePath,
    outputPath,
    strategy:
      typeof r.strategy === "string" && r.strategy.trim() ? r.strategy.trim() : "unknown",
    platformProfile:
      typeof r.platformProfile === "string" && r.platformProfile.trim()
        ? r.platformProfile.trim()
        : "tiktok",
    preUploadReadinessScore: toFiniteNumberOrNull(r.preUploadReadinessScore),
    targetFps: toFiniteNumberOrNull(r.targetFps),
    targetBitrateMbps: toFiniteNumberOrNull(r.targetBitrateMbps),
    source: r.source === "history" ? "history" : "local",
  };
}

export function readLocalFpsPatchRuns(): FpsPatchRunRecord[] {
  if (typeof window === "undefined") return [];
  try {
    const raw = window.localStorage.getItem(FEEDBACK_RUNS_STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const items: FpsPatchRunRecord[] = [];
    for (const entry of parsed) {
      const sanitized = sanitizeFpsPatchRunRecord(entry);
      if (sanitized) items.push(sanitized);
    }
    return items;
  } catch {
    return [];
  }
}

export function recordFpsPatchRun(input: RecordFpsPatchRunInput): FpsPatchRunRecord {
  const outputPath = (input.outputPath ?? "").trim() || input.sourcePath.trim();
  const id =
    input.id?.trim() ||
    `local-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
  const record: FpsPatchRunRecord = {
    id,
    timestamp: input.timestamp?.trim() || new Date().toISOString(),
    fileName: baseName(outputPath || input.sourcePath),
    sourcePath: input.sourcePath.trim(),
    outputPath,
    strategy: input.strategy.trim() || "unknown",
    platformProfile: input.platformProfile.trim() || "tiktok",
    preUploadReadinessScore: toFiniteNumberOrNull(input.preUploadReadinessScore),
    targetFps: toFiniteNumberOrNull(input.targetFps),
    targetBitrateMbps: toFiniteNumberOrNull(input.targetBitrateMbps),
    source: "local",
  };

  if (typeof window !== "undefined") {
    try {
      const existing = readLocalFpsPatchRuns().filter((item) => item.id !== record.id);
      const next = [record, ...existing].slice(0, MAX_RECORDS);
      window.localStorage.setItem(FEEDBACK_RUNS_STORAGE_KEY, JSON.stringify(next));
    } catch {}
  }

  emitFeedbackChange();
  return record;
}

export function normalizeHistoryRecord(raw: RawFpsHistoryRecord): FpsPatchRunRecord | null {
  if (!raw || typeof raw !== "object") return null;
  if (raw.rolled_back) return null;

  const outputPath = typeof raw.output === "string" ? raw.output.trim() : "";
  const sourcePath = typeof raw.src === "string" ? raw.src.trim() : "";
  if (!outputPath && !sourcePath) return null;

  const id =
    typeof raw.job_id === "string" && raw.job_id.trim()
      ? raw.job_id.trim()
      : `hist-${normalizePathKey(outputPath || sourcePath)}-${raw.timestamp ?? ""}`;

  const timescale = typeof raw.timescale === "number" ? raw.timescale : null;
  const targetFps = timescale === 120000 ? 120 : timescale === 60000 ? 60 : null;

  return {
    id,
    timestamp:
      typeof raw.timestamp === "string" && raw.timestamp.trim()
        ? raw.timestamp.trim()
        : new Date(0).toISOString(),
    fileName: baseName(outputPath || sourcePath),
    sourcePath,
    outputPath: outputPath || sourcePath,
    strategy:
      typeof raw.strategy === "string" && raw.strategy.trim() ? raw.strategy.trim() : "unknown",
    platformProfile:
      typeof raw.platform_profile === "string" && raw.platform_profile.trim()
        ? raw.platform_profile.trim()
        : "tiktok",
    preUploadReadinessScore: null,
    targetFps,
    targetBitrateMbps: null,
    source: "history",
  };
}

export async function loadMergedFpsPatchRuns(): Promise<FpsPatchRunRecord[]> {
  const localRuns = readLocalFpsPatchRuns();

  let rawHistory: RawFpsHistoryRecord[] = [];
  try {
    const res = await invoke<RawFpsHistoryRecord[]>("fps_history", { limit: 30 });
    if (Array.isArray(res)) rawHistory = res;
  } catch {
    rawHistory = [];
  }

  const merged: FpsPatchRunRecord[] = [...localRuns];
  for (const raw of rawHistory) {
    const normalized = normalizeHistoryRecord(raw);
    if (!normalized) continue;

    const normOut = normalizePathKey(normalized.outputPath);
    const normTs = safeTimestampMs(normalized.timestamp);
    const hasMatch = merged.some((existing) => {
      if (existing.id === normalized.id) return true;
      if (!normOut || normalizePathKey(existing.outputPath) !== normOut) return false;
      const existingTs = safeTimestampMs(existing.timestamp);
      return existingTs > 0 && normTs > 0 && Math.abs(existingTs - normTs) <= 120_000;
    });
    if (!hasMatch) {
      merged.push(normalized);
    }
  }

  merged.sort((a, b) => safeTimestampMs(b.timestamp) - safeTimestampMs(a.timestamp));
  return merged.slice(0, MAX_RECORDS);
}

function collectAllStreams(result: CheckerResult): StreamInfo[] {
  const streams: StreamInfo[] = [];
  if (result.quality.play_addr_bytevc1) {
    streams.push(...result.quality.play_addr_bytevc1);
  }
  if (result.quality.browser) streams.push(result.quality.browser);
  if (result.quality.phone) streams.push(result.quality.phone);
  if (result.quality.tiers) streams.push(...result.quality.tiers);
  return streams;
}

function maxNumeric(values: Array<number | null | undefined>): number | null {
  let max: number | null = null;
  for (const val of values) {
    if (typeof val === "number" && Number.isFinite(val)) {
      max = max === null || val > max ? val : max;
    }
  }
  return max;
}

export function extractCheckerPostMetrics(
  result: CheckerResult,
  fallbackUrl: string
): CheckerPostMetrics {
  const hevc = result.quality.play_addr_bytevc1?.[0] ?? null;
  const streams = collectAllStreams(result);
  const hevcResolution = hevc
    ? hevc.width && hevc.height
      ? `${hevc.width}x${hevc.height}`
      : hevc.resolution || null
    : null;

  return {
    videoId: result.information.id || result.meta?.video_id || "",
    videoUrl: result.meta?.url?.trim() || fallbackUrl.trim(),
    authorHandle: result.information.author.unique_id || result.information.author.nickname || "",
    checkedAt: new Date().toISOString(),
    vqScore: toFiniteNumberOrNull(result.quality.vq_score),
    healthScore: result.health.score,
    healthGrade: result.health.grade,
    hasHevc: Boolean(hevc),
    hevcResolution,
    hevcFps: toFiniteNumberOrNull(hevc?.fps),
    hevcBitrateMbps: toFiniteNumberOrNull(hevc?.bitrate_mbps),
    bestFps: maxNumeric(streams.map((s) => s.fps)),
    bestBitrateMbps: maxNumeric(streams.map((s) => s.bitrate_mbps)),
  };
}

export function evaluateComparisonVerdicts(
  patchRun: FpsPatchRunRecord,
  postMetrics: CheckerPostMetrics
): FeedbackComparison["verdicts"] {
  const vq: MetricVerdict =
    postMetrics.vqScore === null
      ? "unknown"
      : postMetrics.vqScore >= 65
        ? "retained"
        : "degraded";

  const hevc: MetricVerdict = postMetrics.hasHevc ? "retained" : "degraded";

  const observedFps = postMetrics.hevcFps ?? postMetrics.bestFps;
  const fps60: MetricVerdict =
    observedFps === null
      ? "unknown"
      : observedFps >= 55
        ? "retained"
        : "degraded";

  const observedBitrate = postMetrics.hevcBitrateMbps ?? postMetrics.bestBitrateMbps;
  const bitrateThreshold =
    patchRun.targetBitrateMbps !== null
      ? Math.min(2.0, patchRun.targetBitrateMbps * 0.25)
      : 2.0;
  const bitrate: MetricVerdict =
    observedBitrate === null
      ? "unknown"
      : observedBitrate >= bitrateThreshold
        ? "retained"
        : "degraded";

  return { vq, hevc, fps60, bitrate };
}

function sanitizeComparison(raw: unknown): FeedbackComparison | null {
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  const id = typeof obj.id === "string" && obj.id.trim() ? obj.id.trim() : "";
  const linkedAt =
    typeof obj.linkedAt === "string" && obj.linkedAt.trim()
      ? obj.linkedAt.trim()
      : new Date(0).toISOString();
  const patchRun = sanitizeFpsPatchRunRecord(obj.patchRun);
  if (!id || !patchRun || !obj.postMetrics || typeof obj.postMetrics !== "object") {
    return null;
  }
  const pm = obj.postMetrics as Record<string, unknown>;
  const postMetrics: CheckerPostMetrics = {
    videoId: typeof pm.videoId === "string" ? pm.videoId : "",
    videoUrl: typeof pm.videoUrl === "string" ? pm.videoUrl : "",
    authorHandle: typeof pm.authorHandle === "string" ? pm.authorHandle : "",
    checkedAt: typeof pm.checkedAt === "string" ? pm.checkedAt : linkedAt,
    vqScore: toFiniteNumberOrNull(pm.vqScore),
    healthScore: typeof pm.healthScore === "number" ? pm.healthScore : 0,
    healthGrade: typeof pm.healthGrade === "string" ? pm.healthGrade : "fair",
    hasHevc: Boolean(pm.hasHevc),
    hevcResolution: typeof pm.hevcResolution === "string" ? pm.hevcResolution : null,
    hevcFps: toFiniteNumberOrNull(pm.hevcFps),
    hevcBitrateMbps: toFiniteNumberOrNull(pm.hevcBitrateMbps),
    bestFps: toFiniteNumberOrNull(pm.bestFps),
    bestBitrateMbps: toFiniteNumberOrNull(pm.bestBitrateMbps),
  };

  return {
    id,
    linkedAt,
    patchRun,
    postMetrics,
    verdicts: evaluateComparisonVerdicts(patchRun, postMetrics),
  };
}

export function readSavedComparisons(): FeedbackComparison[] {
  if (typeof window === "undefined") return [];
  try {
    const raw = window.localStorage.getItem(FEEDBACK_LINKS_STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const items: FeedbackComparison[] = [];
    for (const entry of parsed) {
      const sanitized = sanitizeComparison(entry);
      if (sanitized) items.push(sanitized);
    }
    return items;
  } catch {
    return [];
  }
}

export function saveComparison(comparison: FeedbackComparison): FeedbackComparison[] {
  const existing = readSavedComparisons().filter((item) => item.id !== comparison.id);
  const next = [comparison, ...existing].slice(0, MAX_RECORDS);
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem(FEEDBACK_LINKS_STORAGE_KEY, JSON.stringify(next));
    } catch {}
  }
  return next;
}

export function deleteComparison(id: string): FeedbackComparison[] {
  const next = readSavedComparisons().filter((item) => item.id !== id);
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem(FEEDBACK_LINKS_STORAGE_KEY, JSON.stringify(next));
    } catch {}
  }
  return next;
}

export function findSavedComparisonForVideo(videoId: string): FeedbackComparison | null {
  const trimmed = videoId.trim();
  if (!trimmed) return null;
  return readSavedComparisons().find((item) => item.postMetrics.videoId === trimmed) ?? null;
}
