"use client";

export const AUTO_QUEUE_STORAGE_KEY = "x1t_auto_queue_v1";
export const AUTO_QUEUE_CHANGE_EVENT = "x1t:auto-queue-change";

export const AUTO_QUEUE_PLATFORMS = [
  "tiktok",
  "instagram",
  "youtube",
  "x",
  "facebook",
] as const;

export const PATCHABLE_VIDEO_EXT = /\.(mp4|mov)$/i;

const NON_VIDEO_FORMATS = new Set(["mp3", "m4a", "opus", "wav", "images"]);

export interface AutoQueueConfig {
  enabled: boolean;
  platforms: string[];
  folderFilter: string;
}

export interface AutoQueueCandidate {
  id?: string;
  status?: string;
  format?: string;
  filename?: string;
  filePath?: string;
  platform?: string;
  url?: string;
}

export type SuggestedFpsProfile = "tiktok" | "instagram" | "youtube" | "generic";

export const DEFAULT_AUTO_QUEUE_CONFIG: AutoQueueConfig = {
  enabled: false,
  platforms: [],
  folderFilter: "",
};

export function isPatchableVideoFile(filePath: string): boolean {
  if (typeof filePath !== "string") return false;
  return PATCHABLE_VIDEO_EXT.test(filePath.trim());
}

export function normalizePlatformKey(platform?: string, url?: string): string {
  const raw = (platform ?? "").trim().toLowerCase();
  if (raw) {
    if (raw === "twitter" || raw === "x / twitter") return "x";
    if (raw.includes("tiktok")) return "tiktok";
    if (raw.includes("instagram")) return "instagram";
    if (raw.includes("youtube")) return "youtube";
    if (raw.includes("facebook")) return "facebook";
    return raw;
  }

  const link = (url ?? "").trim().toLowerCase();
  if (!link) return "";
  if (link.includes("tiktok.com")) return "tiktok";
  if (link.includes("instagram.com")) return "instagram";
  if (link.includes("youtube.com") || link.includes("youtu.be")) return "youtube";
  if (link.includes("x.com") || link.includes("twitter.com")) return "x";
  if (link.includes("facebook.com") || link.includes("fb.watch")) return "facebook";
  return "";
}

export function inferPlatformProfile(
  platform?: string,
  url?: string
): SuggestedFpsProfile {
  const key = normalizePlatformKey(platform, url);
  if (key === "tiktok" || key === "instagram" || key === "youtube") return key;
  return "generic";
}

export function shouldAutoQueueDownload(
  item: AutoQueueCandidate,
  config: AutoQueueConfig
): boolean {
  if (!config.enabled) return false;

  if (item.status !== undefined && item.status !== "completed" && item.status !== "done") {
    return false;
  }

  if (item.format && NON_VIDEO_FORMATS.has(item.format.toLowerCase())) {
    return false;
  }

  const path = (item.filePath || item.filename || "").trim();
  if (!path || !isPatchableVideoFile(path)) {
    return false;
  }

  const platforms = config.platforms.map((p) => p.trim().toLowerCase()).filter(Boolean);
  if (platforms.length > 0 && !platforms.includes("all")) {
    const itemPlatform = normalizePlatformKey(item.platform, item.url);
    if (!itemPlatform || !platforms.includes(itemPlatform)) {
      return false;
    }
  }

  const folderNeedle = config.folderFilter.trim().replace(/\\/g, "/").toLowerCase();
  if (folderNeedle.length > 0) {
    const normalizedPath = path.replace(/\\/g, "/").toLowerCase();
    if (!normalizedPath.includes(folderNeedle)) {
      return false;
    }
  }

  return true;
}

export function buildAutoQueueDedupKey(itemId: string, filePath: string): string {
  return `${itemId}::${filePath.trim().toLowerCase()}`;
}

function sanitizeConfig(raw: unknown): AutoQueueConfig {
  if (!raw || typeof raw !== "object") return DEFAULT_AUTO_QUEUE_CONFIG;
  const candidate = raw as Partial<AutoQueueConfig>;
  const platforms = Array.isArray(candidate.platforms)
    ? candidate.platforms
        .filter((v): v is string => typeof v === "string")
        .map((v) => v.trim().toLowerCase())
        .filter(Boolean)
    : [];
  return {
    enabled: candidate.enabled === true,
    platforms,
    folderFilter: typeof candidate.folderFilter === "string" ? candidate.folderFilter : "",
  };
}

export function readAutoQueueConfig(): AutoQueueConfig {
  if (typeof window === "undefined") return DEFAULT_AUTO_QUEUE_CONFIG;
  try {
    const raw = window.localStorage.getItem(AUTO_QUEUE_STORAGE_KEY);
    if (!raw) return DEFAULT_AUTO_QUEUE_CONFIG;
    return sanitizeConfig(JSON.parse(raw));
  } catch {
    return DEFAULT_AUTO_QUEUE_CONFIG;
  }
}

export function saveAutoQueueConfig(next: AutoQueueConfig): AutoQueueConfig {
  const clean = sanitizeConfig(next);
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem(AUTO_QUEUE_STORAGE_KEY, JSON.stringify(clean));
    } catch {}
    window.dispatchEvent(
      new CustomEvent<AutoQueueConfig>(AUTO_QUEUE_CHANGE_EVENT, { detail: clean })
    );
  }
  return clean;
}
