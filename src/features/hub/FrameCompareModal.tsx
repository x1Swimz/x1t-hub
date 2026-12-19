"use client";

import { useCallback, useEffect, useState } from "react";
import { SplitSquareHorizontal, X } from "lucide-react";
import { invoke } from "@/lib/tauri";

interface CompareFramesResult {
  before_data_url: string;
  after_data_url: string;
  duration_s: number;
  timestamp_s: number;
}

interface FrameCompareModalProps {
  beforePath: string;
  afterPath: string;
  onClose: () => void;
}

function formatSec(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return "0.00s";
  return `${sec.toFixed(2)}s`;
}

export function FrameCompareModal({
  beforePath,
  afterPath,
  onClose,
}: FrameCompareModalProps) {
  const [split, setSplit] = useState(50);
  const [timestamp, setTimestamp] = useState(0);
  const [duration, setDuration] = useState(0);
  const [frames, setFrames] = useState<CompareFramesResult | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const loadAt = useCallback(
    async (ts: number) => {
      setLoading(true);
      setError(null);
      try {
        const res = await invoke<CompareFramesResult>("extract_compare_frames", {
          beforePath,
          afterPath,
          timestampSecs: ts,
        });
        setFrames(res);
        setDuration(res.duration_s);
        setTimestamp(res.timestamp_s);
      } catch (e) {
        setError(e instanceof Error ? e.message : String(e));
      } finally {
        setLoading(false);
      }
    },
    [beforePath, afterPath]
  );

  useEffect(() => {
    void loadAt(0);
  }, [loadAt]);

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Before and After Frame Compare"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4"
    >
      <div className="flex w-full max-w-[780px] flex-col overflow-hidden rounded-[12px] border border-[var(--border-strong)] bg-[var(--panel)] shadow-[0_24px_64px_-16px_rgba(0,0,0,0.85)]">
        <header className="flex items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--surface)]/80 px-3.5 py-2.5">
          <div className="flex items-center gap-2">
            <SplitSquareHorizontal className="h-4 w-4 text-[var(--accent-light)]" />
            <span className="text-xs font-semibold text-[var(--text)]">
              Before / After Frame Compare
            </span>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close frame compare"
            className="inline-flex h-6 w-6 items-center justify-center rounded-[6px] text-[var(--muted)] transition-colors hover:bg-[var(--raised)] hover:text-[var(--text)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </header>

        <div className="space-y-3 p-3">
          <div className="relative flex min-h-[320px] max-h-[55vh] items-center justify-center overflow-hidden rounded-[8px] border border-[var(--border)] bg-black">
            {frames ? (
              <div className="relative flex h-full w-full items-center justify-center">
                <img
                  src={frames.after_data_url}
                  alt="Processed frame"
                  className="max-h-[55vh] w-full select-none object-contain"
                />
                <img
                  src={frames.before_data_url}
                  alt="Original frame"
                  style={{ clipPath: `inset(0 ${100 - split}% 0 0)` }}
                  className="pointer-events-none absolute inset-0 m-auto max-h-[55vh] w-full select-none object-contain"
                />
                <div
                  style={{ left: `${split}%` }}
                  className="pointer-events-none absolute inset-y-0 w-0.5 bg-white/90 shadow-[0_0_8px_rgba(0,0,0,0.8)]"
                />
                <span className="pointer-events-none absolute left-2 top-2 rounded-[5px] bg-black/70 px-1.5 py-0.5 text-[10px] font-semibold uppercase text-white">
                  Before
                </span>
                <span className="pointer-events-none absolute right-2 top-2 rounded-[5px] bg-black/70 px-1.5 py-0.5 text-[10px] font-semibold uppercase text-[var(--accent-light)]">
                  After
                </span>
              </div>
            ) : (
              <span className="text-xs text-[var(--muted)]">
                {loading ? "Extracting frames..." : "No preview available"}
              </span>
            )}
          </div>

          {error && <p className="text-xs text-rose-300">{error}</p>}

          <div className="grid grid-cols-1 gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--surface)]/60 p-2.5 text-[11px] sm:grid-cols-2">
            <label className="flex items-center gap-2">
              <span className="w-16 shrink-0 text-[var(--text2)]">Split</span>
              <input
                type="range"
                min={0}
                max={100}
                value={split}
                onChange={(e) => setSplit(Number(e.target.value))}
                className="flex-1"
              />
              <span className="w-10 text-right tabular-nums text-[var(--muted)]">{split}%</span>
            </label>

            <label className="flex items-center gap-2">
              <span className="w-16 shrink-0 text-[var(--text2)]">Time</span>
              <input
                type="range"
                min={0}
                max={Math.max(duration, 0.1)}
                step={0.1}
                value={timestamp}
                onChange={(e) => setTimestamp(Number(e.target.value))}
                onMouseUp={() => void loadAt(timestamp)}
                onTouchEnd={() => void loadAt(timestamp)}
                onKeyUp={() => void loadAt(timestamp)}
                className="flex-1"
              />
              <span className="w-14 text-right tabular-nums text-[var(--muted)]">
                {formatSec(timestamp)}
              </span>
            </label>
          </div>
        </div>
      </div>
    </div>
  );
}
