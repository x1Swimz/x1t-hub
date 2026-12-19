"use client";

import { Download, ExternalLink, RefreshCw, X } from "lucide-react";
import { invoke } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";
import type { AppUpdate, UpdateProgress } from "./useAppUpdate";

const COPY = {
  en: {
    available: "is available. You are on",
    updateAndRestart: "Update & Restart",
    openReleases: "Open Releases",
    downloading: "Downloading update",
    installing: "Installing & restarting",
    dismiss: "Dismiss",
  },
  th: {
    available: "พร้อมให้อัปเดต คุณใช้เวอร์ชัน",
    updateAndRestart: "อัปเดตและรีสตาร์ต",
    openReleases: "เปิดหน้าดาวน์โหลด",
    downloading: "กำลังดาวน์โหลดอัปเดต",
    installing: "กำลังติดตั้งและรีสตาร์ต",
    dismiss: "ปิด",
  },
} as const;

export function UpdateBanner({
  update,
  lang,
  installing,
  progress,
  installError,
  onInstall,
  onDismiss,
}: {
  update: AppUpdate;
  lang: Lang;
  installing: boolean;
  progress: UpdateProgress | null;
  installError: string | null;
  onInstall: () => void;
  onDismiss: () => void;
}) {
  const t = COPY[lang];
  const pct =
    progress && progress.total && progress.total > 0
      ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100))
      : null;

  return (
    <div className="flex shrink-0 flex-col gap-1.5 border-b border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-4 py-2 text-xs text-[var(--text)]">
      <div className="flex items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-2">
          <Download className="h-3.5 w-3.5 shrink-0 text-[var(--accent-light)]" />
          <span className="truncate">
            <span className="font-semibold">X1T Hub {update.latest_version}</span>{" "}
            {t.available} {update.current_version}.
          </span>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {update.can_install && (
            <button
              type="button"
              disabled={installing}
              onClick={onInstall}
              className="inline-flex h-7 items-center gap-1.5 rounded-[8px] border border-[var(--accent-dim-border)] bg-[var(--surface)] px-2.5 text-[0.6875rem] font-semibold text-[var(--accent-light)] transition hover:border-[var(--accent-light)] active:scale-[0.98] disabled:cursor-wait disabled:opacity-65"
            >
              <RefreshCw className={`h-3 w-3 ${installing ? "animate-spin" : ""}`} />
              {installing
                ? progress?.stage === "installing"
                  ? t.installing
                  : t.downloading
                : t.updateAndRestart}
            </button>
          )}
          <button
            type="button"
            onClick={() => {
              void invoke("open_update_page", { url: update.fallback_url }).catch(() => {});
            }}
            className="inline-flex h-7 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[0.6875rem] font-medium text-[var(--text2)] transition hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98]"
          >
            <ExternalLink className="h-3 w-3" />
            {t.openReleases}
          </button>
          <button
            type="button"
            onClick={onDismiss}
            aria-label={t.dismiss}
            className="inline-flex h-8 w-8 items-center justify-center rounded-[8px] text-[var(--muted)] transition hover:bg-[var(--raised)] hover:text-[var(--text)] active:scale-[0.98]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {installing && (
        <div className="flex items-center gap-2.5">
          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--surface)]">
            {pct !== null ? (
              <div
                className="h-full rounded-full bg-[var(--accent-light)] transition-[width] duration-150 ease-out"
                style={{ width: `${pct}%` }}
              />
            ) : (
              <div className="h-full w-1/3 animate-pulse rounded-full bg-[var(--accent-light)]" />
            )}
          </div>
          <span className="w-10 text-right text-[0.6875rem] tabular-nums text-[var(--text2)]">
            {pct !== null ? `${pct}%` : "…"}
          </span>
        </div>
      )}

      {installError && (
        <p className="truncate text-[0.6875rem] text-[var(--danger)]">{installError}</p>
      )}
    </div>
  );
}
