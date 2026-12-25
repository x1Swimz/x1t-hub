"use client";

import { memo, useState } from "react";
import {
  AlertTriangle,
  Captions,
  Check,
  Copy,
  Cpu,
  FolderOpen,
  ListVideo,
  RotateCcw,
  SplitSquareHorizontal,
  Trash2,
  X,
} from "lucide-react";
import {
  formatGpuBadge,
  formatSizeDelta,
  jobPresetBadge,
  jobTypeBadge,
  queueBaseName,
  type BatchJob,
  type BatchJobStatus,
  type GpuStats,
} from "@/features/hub/batchQueue";
import { copyFileToClipboard, invoke, revealFileInExplorer } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";

const STATUS_STYLE: Record<BatchJobStatus, string> = {
  pending: "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)]",
  running: "border-[#e5384f]/45 bg-[rgba(229,56,79,0.14)] text-[#ff6b7e]",
  paused: "border-amber-500/35 bg-amber-500/12 text-amber-300",
  failed: "border-rose-500/35 bg-rose-500/12 text-rose-300",
  done: "border-emerald-500/35 bg-emerald-500/12 text-emerald-300",
};

const STATUS_LABEL: Record<BatchJobStatus, string> = {
  pending: "QUEUED",
  running: "RUNNING",
  paused: "PAUSED",
  failed: "FAILED",
  done: "DONE",
};

const COPY = {
  en: {
    title: "Activity",
    subtitle: "Monitor running, queued, and completed render & compress jobs.",
    running: "Running",
    queued: "Queued",
    done: "Done",
    clearDone: "Clear Done",
    emptyTitle: "No jobs in queue",
    emptyHint:
      "Drop video files onto this view or queue jobs from Compress, Video Tools, Motion Blur, or Smooth AI.",
    openFolder: "Open Folder",
    copyFile: "Copy File",
    copied: "Copied!",
    compare: "Compare",
    editBurn: "Edit / Burn",
    retry: "Retry",
    cancel: "Cancel",
    retryCount: (n: number) => `Retry #${n}`,
    srtTitle: "SRT Preview / Edit",
    saveSrt: "Save .srt",
    burnVideo: "Burn into Video",
    savedMsg: "Saved .srt",
    queuingMsg: "Queuing…",
  },
  th: {
    title: "กิจกรรม / คิวงาน",
    subtitle: "ติดตามสถานะงานเรนเดอร์และบีบอัดที่กำลังทำ รอคิว และเสร็จแล้ว",
    running: "กำลังทำ",
    queued: "รอคิว",
    done: "เสร็จแล้ว",
    clearDone: "ล้างงานที่เสร็จ",
    emptyTitle: "ยังไม่มีงานในคิว",
    emptyHint:
      "ลากไฟล์วิดีโอมาวางในหน้านี้ หรือส่งงานจาก Compress, เครื่องมือวิดีโอ, Motion Blur หรือ Smooth AI",
    openFolder: "เปิดโฟลเดอร์",
    copyFile: "คัดลอกไฟล์",
    copied: "คัดลอกแล้ว!",
    compare: "เปรียบเทียบ",
    editBurn: "แก้ไข / ฝังซับ",
    retry: "ลองใหม่",
    cancel: "ยกเลิก",
    retryCount: (n: number) => `ลองใหม่ #${n}`,
    srtTitle: "ดูตัวอย่าง / แก้ไข SRT",
    saveSrt: "บันทึก .srt",
    burnVideo: "ฝังลงวิดีโอ",
    savedMsg: "บันทึก .srt แล้ว",
    queuingMsg: "กำลังเพิ่มเข้าคิว…",
  },
} as const;

export interface ActivityWorkspaceProps {
  lang: Lang;
  jobs: BatchJob[];
  gpu: GpuStats | null;
  activeProgress: number | null;
  onCancel: (id: string) => void;
  onRetry: (id: string) => void;
  onClearDone: () => void;
  onCompare: (beforePath: string, afterPath: string) => void;
}

function ActivityWorkspaceInner({
  lang,
  jobs,
  gpu,
  activeProgress,
  onCancel,
  onRetry,
  onClearDone,
  onCompare,
}: ActivityWorkspaceProps) {
  const t = COPY[lang];
  const [copiedJobId, setCopiedJobId] = useState<string | null>(null);
  const [actionErr, setActionErr] = useState<string | null>(null);
  const [srtEditor, setSrtEditor] = useState<{
    videoPath: string;
    srtPath: string;
    fontName: string | null;
    text: string;
    busy: boolean;
    msg: string | null;
  } | null>(null);

  const runningCount = jobs.filter((j) => j.status === "running").length;
  const queuedCount = jobs.filter((j) => j.status === "pending" || j.status === "paused").length;
  const doneCount = jobs.filter((j) => j.status === "done").length;

  const handleOpenFolder = async (outputPath: string) => {
    setActionErr(null);
    try {
      await revealFileInExplorer(outputPath);
    } catch (err) {
      setActionErr(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCopyFile = async (jobId: string, outputPath: string) => {
    setActionErr(null);
    try {
      await copyFileToClipboard(outputPath);
      setCopiedJobId(jobId);
      window.setTimeout(() => {
        setCopiedJobId((prev) => (prev === jobId ? null : prev));
      }, 1500);
    } catch (err) {
      setActionErr(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div className="mx-auto flex max-w-[1180px] flex-col gap-[var(--x1t-gap)] p-[var(--x1t-pad)] text-[var(--text)]">
      {/* Header Row */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border)] pb-4">
        <div className="flex items-center gap-3">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[#e5384f]">
            <ListVideo className="h-4 w-4" strokeWidth={1.75} />
          </div>
          <div>
            <h1 className="text-xl font-semibold tracking-tight text-[var(--text)]">{t.title}</h1>
            <p className="x1t-t-xs mt-0.5 text-[var(--muted)]">{t.subtitle}</p>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <span
            title="Live GPU / VRAM"
            className="x1t-num inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[11.5px] font-medium text-[var(--text2)]"
          >
            <Cpu className="h-3.5 w-3.5 text-[#e5384f]" />
            <span>{formatGpuBadge(gpu)}</span>
          </span>

          <div className="x1t-num flex items-center gap-1.5 text-[11.5px]">
            <span className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[#e5384f]/35 bg-[rgba(229,56,79,0.12)] px-2.5 font-medium text-[var(--text)]">
              <span className="text-[var(--muted)]">{t.running}</span>
              <span className="font-semibold text-[#ff6b7e]">{runningCount}</span>
            </span>
            <span className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 font-medium text-[var(--text)]">
              <span className="text-[var(--muted)]">{t.queued}</span>
              <span className="font-semibold">{queuedCount}</span>
            </span>
            <span className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 font-medium text-[var(--text)]">
              <span className="text-[var(--muted)]">{t.done}</span>
              <span className="font-semibold text-emerald-300">{doneCount}</span>
            </span>
          </div>

          <button
            type="button"
            disabled={doneCount === 0}
            onClick={onClearDone}
            className="x1t-t-surface x1t-press inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-[11.5px] font-medium text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)] disabled:cursor-not-allowed disabled:opacity-45"
          >
            <Trash2 className="h-3.5 w-3.5" />
            <span>{t.clearDone}</span>
          </button>
        </div>
      </div>

      {actionErr && (
        <div
          role="alert"
          className="flex items-start justify-between gap-2 rounded-[9px] border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-200"
        >
          <span className="flex items-start gap-2">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
            <span>{actionErr}</span>
          </span>
          <button
            type="button"
            onClick={() => setActionErr(null)}
            aria-label="Dismiss error"
            className="rounded-[5px] p-0.5 text-rose-300 hover:bg-rose-500/20"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {/* Full-Width Job Cards */}
      {jobs.length === 0 ? (
        <div
          role="status"
          className="flex flex-col items-center justify-center rounded-[12px] border border-dashed border-[var(--border-strong)] bg-[var(--panel)]/60 px-6 py-14 text-center"
        >
          <ListVideo className="h-8 w-8 text-[var(--muted)]" strokeWidth={1.5} />
          <h2 className="x1t-t-base mt-3 font-semibold text-[var(--text)]">{t.emptyTitle}</h2>
          <p className="x1t-t-xs mt-1 max-w-[460px] text-[var(--muted)]">{t.emptyHint}</p>
        </div>
      ) : (
        <ul className="space-y-2.5" role="list">
          {jobs.map((job) => {
            const pct =
              job.status === "running" && activeProgress !== null
                ? activeProgress
                : job.progress;
            const presetLabel = jobPresetBadge(job.kind);
            const delta =
              job.status === "done"
                ? formatSizeDelta(job.input_size_bytes, job.output_size_bytes)
                : null;
            const outputPath = job.output ?? null;
            const isSrt = Boolean(outputPath && outputPath.toLowerCase().endsWith(".srt"));

            return (
              <li
                key={job.id}
                className="rounded-[12px] border border-[var(--border)] bg-[var(--panel)] p-4"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex min-w-0 flex-1 items-center gap-2">
                    <span
                      title={job.input}
                      className="x1t-t-sm min-w-0 truncate font-semibold text-[var(--text)]"
                    >
                      {queueBaseName(job.input)}
                    </span>
                    <span className="shrink-0 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[10.5px] font-semibold uppercase tracking-wide text-[var(--text2)]">
                      {jobTypeBadge(job.kind)}
                    </span>
                    {presetLabel && (
                      <span className="x1t-num shrink-0 rounded-[6px] border border-[var(--border)] bg-[var(--surface)] px-2 py-0.5 text-[10.5px] font-medium text-[var(--muted)]">
                        {presetLabel}
                      </span>
                    )}
                  </div>

                  <span
                    className={`shrink-0 rounded-[6px] border px-2 py-0.5 text-[10.5px] font-semibold tracking-wide ${STATUS_STYLE[job.status]}`}
                  >
                    {STATUS_LABEL[job.status]}
                  </span>
                </div>

                {(job.status === "running" || job.status === "paused" || job.status === "done") && (
                  <div className="mt-3 flex items-center gap-3">
                    <div className="h-2 flex-1 overflow-hidden rounded-full bg-[var(--raised)]">
                      <div
                        className={`h-full rounded-full transition-[width] duration-200 ease-out ${
                          job.status === "done" ? "bg-emerald-400" : "bg-[#e5384f]"
                        }`}
                        style={{ width: `${Math.round(pct)}%` }}
                      />
                    </div>
                    <span className="x1t-num w-10 text-right text-[12px] font-medium text-[var(--text2)]">
                      {Math.round(pct)}%
                    </span>
                  </div>
                )}

                {delta && (
                  <p className="x1t-num mt-2 text-[12px] font-medium text-emerald-300">{delta}</p>
                )}

                {job.status === "done" && outputPath && (
                  <p
                    title={outputPath}
                    className="mt-1 truncate text-[11px] text-[var(--muted)]"
                  >
                    {outputPath}
                  </p>
                )}

                {job.error && (
                  <p
                    role="alert"
                    title={job.error}
                    className="mt-2 rounded-[7px] border border-rose-500/25 bg-rose-500/10 px-2.5 py-1.5 text-[11.5px] text-rose-200"
                  >
                    {job.error}
                  </p>
                )}

                <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border)] pt-2.5">
                  <span className="x1t-num text-[11px] text-[var(--muted)]">
                    {job.retries > 0 ? t.retryCount(job.retries) : "FIFO"}
                  </span>

                  <div className="flex flex-wrap items-center gap-1.5">
                    {job.status === "done" && outputPath && (
                      <>
                        <button
                          type="button"
                          title={outputPath}
                          onClick={() => void handleOpenFolder(outputPath)}
                          className="x1t-t-surface x1t-press inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[11.5px] font-medium text-[var(--text)] hover:border-[#e5384f]/50"
                        >
                          <FolderOpen className="h-3.5 w-3.5 text-[#e5384f]" />
                          <span>{t.openFolder}</span>
                        </button>

                        {isSrt ? (
                          <button
                            type="button"
                            onClick={async () => {
                              setActionErr(null);
                              try {
                                const text = await invoke<string>("read_srt_file", {
                                  path: outputPath,
                                });
                                setSrtEditor({
                                  videoPath: job.input,
                                  srtPath: outputPath,
                                  fontName:
                                    job.kind?.kind === "subtitle"
                                      ? job.kind.config.font_name
                                      : "Noto Sans Thai",
                                  text,
                                  busy: false,
                                  msg: null,
                                });
                              } catch (err) {
                                setActionErr(err instanceof Error ? err.message : String(err));
                              }
                            }}
                            className="x1t-t-surface x1t-press inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-2.5 text-[11.5px] font-medium text-[#ff6b7e] hover:opacity-90"
                          >
                            <Captions className="h-3.5 w-3.5" />
                            <span>{t.editBurn}</span>
                          </button>
                        ) : (
                          <>
                            <button
                              type="button"
                              onClick={() => void handleCopyFile(job.id, outputPath)}
                              className="x1t-t-surface x1t-press inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[11.5px] font-medium text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
                            >
                              {copiedJobId === job.id ? (
                                <Check className="h-3.5 w-3.5 text-emerald-300" />
                              ) : (
                                <Copy className="h-3.5 w-3.5" />
                              )}
                              <span>{copiedJobId === job.id ? t.copied : t.copyFile}</span>
                            </button>

                            <button
                              type="button"
                              onClick={() => onCompare(job.input, outputPath)}
                              className="x1t-t-surface x1t-press inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-2.5 text-[11.5px] font-medium text-[#ff6b7e] hover:opacity-90"
                            >
                              <SplitSquareHorizontal className="h-3.5 w-3.5" />
                              <span>{t.compare}</span>
                            </button>
                          </>
                        )}
                      </>
                    )}

                    {job.status === "failed" && (
                      <button
                        type="button"
                        onClick={() => onRetry(job.id)}
                        className="x1t-t-surface x1t-press inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[11.5px] font-medium text-[var(--text)] hover:border-[var(--border-strong)]"
                      >
                        <RotateCcw className="h-3.5 w-3.5" />
                        <span>{t.retry}</span>
                      </button>
                    )}

                    {(job.status === "pending" ||
                      job.status === "running" ||
                      job.status === "paused") && (
                      <button
                        type="button"
                        onClick={() => onCancel(job.id)}
                        className="x1t-t-surface x1t-press inline-flex h-8 items-center gap-1.5 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[11.5px] font-medium text-[var(--text2)] hover:border-rose-500/45 hover:text-rose-300"
                      >
                        <X className="h-3.5 w-3.5" />
                        <span>{t.cancel}</span>
                      </button>
                    )}
                  </div>
                </div>
              </li>
            );
          })}
        </ul>
      )}

      {srtEditor && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label={t.srtTitle}
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4"
        >
          <div className="flex w-full max-w-[640px] flex-col overflow-hidden rounded-[12px] border border-[var(--border-strong)] bg-[var(--panel)] p-4 shadow-2xl">
            <div className="mb-2.5 flex items-center justify-between gap-2">
              <span className="truncate text-sm font-semibold text-[var(--text)]">
                {t.srtTitle} — {queueBaseName(srtEditor.srtPath)}
              </span>
              <button
                type="button"
                onClick={() => setSrtEditor(null)}
                aria-label="Close SRT editor"
                className="rounded-[6px] p-1 text-[var(--muted)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            <textarea
              value={srtEditor.text}
              onChange={(e) =>
                setSrtEditor((prev) => (prev ? { ...prev, text: e.target.value } : null))
              }
              rows={12}
              className="w-full rounded-[8px] border border-[var(--border)] bg-[var(--surface)] p-2.5 font-mono text-[12px] text-[var(--text)] outline-none focus:border-[#e5384f]"
            />
            {srtEditor.msg && (
              <p className="mt-2 text-[12px] text-[#ff6b7e]">{srtEditor.msg}</p>
            )}
            <div className="mt-3 flex justify-end gap-2 text-[12px]">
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
                    setSrtEditor((p) => (p ? { ...p, busy: false, msg: t.savedMsg } : null));
                  } catch (err) {
                    setSrtEditor((p) =>
                      p
                        ? {
                            ...p,
                            busy: false,
                            msg: err instanceof Error ? err.message : String(err),
                          }
                        : null
                    );
                  }
                }}
                className="rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-1.5 font-medium text-[var(--text)] hover:border-[var(--border-strong)]"
              >
                {t.saveSrt}
              </button>
              <button
                type="button"
                disabled={srtEditor.busy}
                onClick={async () => {
                  setSrtEditor((p) => (p ? { ...p, busy: true, msg: t.queuingMsg } : null));
                  try {
                    await invoke("save_srt_file", {
                      path: srtEditor.srtPath,
                      content: srtEditor.text,
                    });
                    const job = await invoke<BatchJob>("burn_srt_into_video", {
                      videoPath: srtEditor.videoPath,
                      srtPath: srtEditor.srtPath,
                      fontName: srtEditor.fontName?.trim() || null,
                      fontsDir: null,
                    });
                    setSrtEditor((p) =>
                      p
                        ? {
                            ...p,
                            busy: false,
                            msg: `Queued (${job.id.slice(0, 6)}) — running in Activity`,
                          }
                        : null
                    );
                  } catch (err) {
                    setSrtEditor((p) =>
                      p
                        ? {
                            ...p,
                            busy: false,
                            msg: err instanceof Error ? err.message : String(err),
                          }
                        : null
                    );
                  }
                }}
                className="rounded-[8px] bg-[#c8283f] px-3 py-1.5 font-semibold text-white hover:bg-[#e5384f]"
              >
                {t.burnVideo}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

export const ActivityWorkspace = memo(ActivityWorkspaceInner);
