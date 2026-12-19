"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { ExternalLink, RefreshCw, Unplug } from "lucide-react";
import { probeBridge, type BridgeStatus } from "./bridge";
import DownloaderApp from "./DownloaderApp";
import type { SidebarView } from "./components/Sidebar";
import type { Lang } from "@/lib/theme";

export interface DownloaderTelemetry {
  bridgeOnline: boolean;
  activeCount: number;
  queuedCount: number;
  completedCount: number;
  failedCount: number;
  historyCount: number;
  totalSpeedBps: number;
  maxConcurrent: number;
}

const COPY = {
  en: {
    connecting: "Connecting to Universal Downloader…",
    offlineTitle: "Universal Downloader is not running",
    offlineBody:
      "Start the local app and make sure the bridge is running, then retry.",
    offlineHelp: "If you just launched it, wait a few seconds and retry.",
    retry: "Retry",
    openLocalApp: "Open local app",
  },
  th: {
    connecting: "กำลังเชื่อมต่อ Universal Downloader…",
    offlineTitle: "Universal Downloader ยังไม่ทำงาน",
    offlineBody:
      "เปิดแอปบนเครื่องและตรวจสอบว่า bridge ทำงานอยู่ แล้วลองใหม่",
    offlineHelp: "ถ้าเพิ่งเปิด รอสักครู่แล้วลองใหม่",
    retry: "ลองใหม่",
    openLocalApp: "เปิดแอปบนเครื่อง",
  },
} as const;

interface BridgeGateProps {
  lang: Lang;
  embedded?: boolean;
  activeView?: SidebarView;
  onSelectView?: (view: SidebarView) => void;
  onTelemetry?: (telemetry: DownloaderTelemetry) => void;
  focusUrlSignal?: number;
}

export function BridgeGate({
  lang,
  embedded = false,
  activeView,
  onSelectView,
  onTelemetry,
  focusUrlSignal,
}: BridgeGateProps) {
  const copy = COPY[lang];
  const [status, setStatus] = useState<BridgeStatus>({
    state: "checking",
    apiBase: null,
    token: null,
    error: null,
  });
  const probing = useRef(false);
  const statusStateRef = useRef<BridgeStatus["state"]>(status.state);
  statusStateRef.current = status.state;

  useEffect(() => {
    onTelemetry?.({
      bridgeOnline: status.state === "online",
      activeCount: 0,
      queuedCount: 0,
      completedCount: 0,
      failedCount: 0,
      historyCount: 0,
      totalSpeedBps: 0,
      maxConcurrent: 3,
    });
  }, [status.state, onTelemetry]);

  const runProbe = useCallback(async (background = false) => {
    if (probing.current) return;
    probing.current = true;
    if (!background) {
      setStatus((prev) => ({ ...prev, state: "checking", error: null }));
    }
    const result = await probeBridge();
    if (!background || result.state === "offline" || statusStateRef.current !== "online") {
      setStatus(result);
    }
    probing.current = false;
  }, []);

  useEffect(() => {
    void runProbe(false);

    // Re-check when the window regains focus only if offline, so Alt+Tab does not unmount DownloaderApp.
    const onFocus = () => {
      if (statusStateRef.current === "offline") void runProbe(false);
    };
    window.addEventListener("focus", onFocus);

    // Re-probe in the background on reconnect events so DownloaderApp keeps its local UI state.
    const onReconnect = () => {
      void runProbe(statusStateRef.current === "online");
    };
    window.addEventListener("ud:reconnect", onReconnect);

    return () => {
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("ud:reconnect", onReconnect);
    };
  }, [runProbe]);

  if (status.state === "checking") {
    return (
      <div className="flex h-full items-center justify-center p-6">
        <div className="flex flex-col items-center gap-4 text-center">
          <div
            className="h-8 w-8 animate-spin rounded-full border-2 border-[var(--border)] border-t-[var(--accent)]"
            aria-hidden="true"
          />
          <p className="text-[0.9375rem] text-[var(--text2)]">{copy.connecting}</p>
        </div>
      </div>
    );
  }

  if (status.state === "offline") {
    return (
      <div className="flex h-full items-center justify-center p-6">
        <div className="w-full max-w-md rounded-[var(--r-card)] border border-[var(--border)] bg-[var(--surface)] p-6 text-center shadow-[0_18px_50px_-30px_rgba(0,0,0,0.85)]">
          <div className="prism-empty-icon mx-auto mb-3">
            <Unplug className="h-5 w-5" />
          </div>
          <h1 className="text-[1.0625rem] font-semibold tracking-tight text-[var(--text)]">
            {copy.offlineTitle}
          </h1>
          <p className="mt-2.5 text-[0.8125rem] leading-relaxed text-[var(--text2)]">
            {copy.offlineBody}
          </p>
          <p className="mt-1.5 text-[0.75rem] text-[var(--muted)]">{copy.offlineHelp}</p>

          <div className="mt-6 flex flex-col gap-2.5">
            <button
              type="button"
              onClick={() => void runProbe(false)}
              className="btn btn-primary prism-btn-primary w-full justify-center"
            >
              <RefreshCw className="h-4 w-4" />
              {copy.retry}
            </button>

            <a
              href={status.apiBase ?? "http://127.0.0.1:8000"}
              target="_blank"
              rel="noopener noreferrer"
              className="btn btn-ghost w-full justify-center"
            >
              <ExternalLink className="h-4 w-4" />
              {copy.openLocalApp}
            </a>
          </div>
        </div>
      </div>
    );
  }

  return (
    <DownloaderApp
      embedded={embedded}
      activeView={activeView}
      onSelectView={onSelectView}
      onTelemetry={onTelemetry}
      focusUrlSignal={focusUrlSignal}
    />
  );
}
