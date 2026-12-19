import React from "react";
import { isPatchableVideoFile } from "@/features/hub/autoQueue";
import type { Lang } from "@/lib/theme";
import { QueueItem } from "../api";
import { useFileDragOut } from "../useFileDragOut";

export interface DownloadCardProps {
  item: QueueItem;
  lang?: Lang;
  onCancel: (id: string) => void;
  onPause: (id: string) => void;
  onResume: (id: string) => void;
  onRetry: (id: string) => void;
  onDownload?: (item: QueueItem) => void;
  onDragOut?: (item: QueueItem) => void;
  onSendToFps?: (item: QueueItem) => void;
}

const ERROR_HINTS: Record<string, string> = {
  AUTH_403: "403 Forbidden - this link may need a signed-in session.",
  COOKIE_REQUIRED: "Sign-in required - this link needs a signed-in session.",
  RATE_LIMIT: "Rate limited by the site - wait a moment, then retry.",
  NETWORK_TRANSIENT: "Network problem - check your connection, then retry.",
  UNSUPPORTED_URL: "This link is unsupported or the media is unavailable.",
  LINK_EXPIRED: "This link has expired - request a fresh link and try again.",
  PLATFORM_CHANGED: "The site changed its page - update the app, then retry.",
};

export const DownloadCard = React.memo(function DownloadCard({
  item,
  lang = "th",
  onCancel,
  onPause,
  onResume,
  onRetry,
  onDownload,
  onDragOut,
  onSendToFps,
}: DownloadCardProps) {
  const isDone = item.status === "completed" || item.status === "done";
  const isActive = item.status === "queued" || item.status === "downloading";
  const isPaused = item.status === "paused";
  const isDownloading = item.status === "downloading";
  const qualityLabel = (() => {
    if (item.format === "m4a") return "M4A";
    if (item.format === "opus") return "OPUS";
    if (item.format === "mp3") {
      return item.quality ? `MP3 ${item.quality.replace(/k$/i, "")}k` : "MP3 320k";
    }
    if (!item.quality) return "";
    return `${item.quality.replace(/p$/i, "")}p`;
  })();
  const progressPercent = Math.min(100, Math.max(0, item.progress));
  const isIndeterminate =
    isDownloading &&
    (item.stage === "resolving" ||
      item.stage === "postprocessing" ||
      (!item.stage && progressPercent === 0));
  const label = item.title || item.url;
  const errorText =
    (item.error_code && ERROR_HINTS[item.error_code]) || item.error || "Failed";

  const itemSpeedBps = item.speed_bps ?? Math.round((item.speed || 0) * 1024 * 1024);
  const itemSpeedText =
    itemSpeedBps <= 0
      ? "0 B/s"
      : itemSpeedBps < 1024
        ? `${itemSpeedBps} B/s`
        : itemSpeedBps < 1024 * 1024
          ? `${Math.round(itemSpeedBps / 1024)} KB/s`
          : `${(itemSpeedBps / (1024 * 1024)).toFixed(1)} MB/s`;

  const etaText =
    item.eta != null && item.eta > 0
      ? item.eta >= 60
        ? `${Math.floor(item.eta / 60)}m ${String(item.eta % 60).padStart(2, "0")}s`
        : `${item.eta}s`
      : "";

  const statusText = isDone
    ? "Saved"
    : isPaused
      ? "Paused"
      : item.status === "error"
        ? errorText
        : item.status === "queued"
          ? "Queued"
          : item.stage === "resolving"
            ? `${qualityLabel ? `${qualityLabel} · ` : ""}Resolving…`
            : item.stage === "postprocessing"
              ? `${qualityLabel ? `${qualityLabel} · ` : ""}Processing…`
              : `${qualityLabel ? `${qualityLabel} · ` : ""}${itemSpeedText}${etaText ? ` · ${etaText}` : ""}`;

  const statusClass = item.status === "error" ? "bad" : isPaused ? "warn" : "";

  const canDragOut = isDone && Boolean(item.filename);
  const canSendToFps =
    isDone &&
    Boolean(onSendToFps) &&
    Boolean(item.filename) &&
    isPatchableVideoFile(item.filename!) &&
    !["mp3", "m4a", "opus", "images"].includes(item.format);
  const sendLabel = lang === "th" ? "ส่งไป FPS Patcher" : "Send to FPS Patcher";
  const dragOut = useFileDragOut(() => onDragOut?.(item), canDragOut);

  return (
    <div
      className={`qrow ${isDone ? "done" : ""} ${isActive ? "active" : ""} ${isPaused ? "paused" : ""} ${canDragOut ? "grab" : ""}`}
      {...dragOut}
    >
      <div className="qline">
        <span className="chip">{item.platform || "Web"}</span>
        <span className="qtitle" title={label}>
          {label}
        </span>
        <span className="qpct">
          {isDone ? "100%" : item.status === "error" ? "—" : `${Math.round(item.progress)}%`}
        </span>
        <div className="qactions">
          {isDownloading && (
            <button
              type="button"
              className="chip"
              onClick={() => onPause(item.id)}
              aria-label={`Pause ${label}`}
            >
              Pause
            </button>
          )}
          {isPaused && (
            <button
              type="button"
              className="chip"
              onClick={() => onResume(item.id)}
              aria-label={`Resume ${label}`}
            >
              Resume
            </button>
          )}
          {item.status === "error" && (
            <button
              type="button"
              className="chip"
              onClick={() => onRetry(item.id)}
              aria-label={`Retry ${label}`}
            >
              Retry
            </button>
          )}
          {canSendToFps && (
            <button
              type="button"
              className="chip"
              onClick={() => onSendToFps?.(item)}
              aria-label={`${sendLabel} ${label}`}
            >
              {sendLabel}
            </button>
          )}
          {isDone && onDownload && (
            <button
              type="button"
              className="chip"
              onClick={() => onDownload(item)}
              aria-label={`Download ${label}`}
            >
              Download
            </button>
          )}
          <button
            type="button"
            className="chip"
            onClick={() => onCancel(item.id)}
            aria-label={isDone ? `Clear ${label} from queue` : `Remove ${label} from queue`}
          >
            {isDone ? "Done" : "Remove"}
          </button>
        </div>
      </div>

      <div className="qline">
        <div
          className={`pg ${isIndeterminate ? "indeterminate" : ""}`}
          role="progressbar"
          aria-label={`${label} progress`}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(progressPercent)}
        >
          <i
            className="transition-[width] duration-150 ease-out"
            style={{ width: isIndeterminate ? "100%" : `${progressPercent}%` }}
          />
        </div>
        <span className={`qmeta ${statusClass}`} title={statusText}>
          {statusText}
        </span>
      </div>
    </div>
  );
});
