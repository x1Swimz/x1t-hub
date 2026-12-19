"use client";

import { useCallback, useEffect, useMemo, useState } from "react";
import dynamic from "next/dynamic";
import {
  Activity,
  ArrowDown,
  Clock,
  Copy,
  Download,
  Gauge,
  ListOrdered,
  Minus,
  Moon,
  Plus,
  Search,
  Settings,
  SlidersHorizontal,
  Sparkles,
  Square,
  Sun,
  Wind,
  X,
} from "lucide-react";
import { BridgeGate, type DownloaderTelemetry } from "@/features/downloader/BridgeGate";
import {
  APPEARANCE_CHANGE_EVENT,
  applyAppearance,
  DEFAULT_APPEARANCE,
  readAppearance,
  resolveTheme,
  saveAppearance,
  type AppearanceSettings,
} from "@/features/downloader/appearance";
import type { SidebarView } from "@/features/downloader/components/Sidebar";
import { type HandoffTarget, subscribeHandoffNavigation } from "@/features/hub/handoff";
import {
  BatchQueueDrawer,
  formatGpuBadge,
  useBatchQueue,
} from "@/features/hub/BatchQueueDrawer";
import { HubSettingsView } from "@/features/settings/SettingsView";
import { readStoredLang, setLang as persistLang } from "@/features/system/lang";
import { UpdateBanner } from "@/features/update/UpdateBanner";
import { useAppUpdate } from "@/features/update/useAppUpdate";
import { getCurrentWindow, invoke } from "@/lib/tauri";
import { type Lang } from "@/lib/theme";
import appPkg from "../../package.json";

const APP_VERSION = appPkg.version;

function TabFallback() {
  return (
    <div className="flex h-full items-center justify-center p-6" role="status" aria-label="Loading">
      <div className="flex flex-col items-center gap-2.5">
        <div
          className="h-6 w-6 animate-spin rounded-full border-2 border-[var(--border)] border-t-[var(--accent)]"
          aria-hidden="true"
        />
        <span className="text-xs text-[var(--muted)]">Loading…</span>
      </div>
    </div>
  );
}

const CheckerTab = dynamic(
  () => import("@/features/checker/CheckerTab").then((m) => m.CheckerTab),
  { ssr: false, loading: TabFallback }
);
const FpsTab = dynamic(
  () => import("@/features/fps/FpsTab").then((m) => m.FpsTab),
  { ssr: false, loading: TabFallback }
);
const OverlayTab = dynamic(
  () => import("@/features/overlay/OverlayTab").then((m) => m.OverlayTab),
  { ssr: false, loading: TabFallback }
);
const BlurTab = dynamic(
  () => import("@/features/blur/BlurTab").then((m) => m.BlurTab),
  { ssr: false, loading: TabFallback }
);
const SmoothFrameTab = dynamic(
  () => import("@/features/smooth/SmoothFrameTab").then((m) => m.SmoothFrameTab),
  { ssr: false, loading: TabFallback }
);

const DL_ITEMS: Array<{ id: SidebarView; label: string; Icon: typeof Download }> = [
  { id: "dl", label: "Download", Icon: Download },
  { id: "q", label: "Queue", Icon: ListOrdered },
  { id: "h", label: "History", Icon: Clock },
];

const TOOL_ITEMS: Array<{
  id: Exclude<HandoffTarget, "downloader">;
  label: string;
  keyHint: string;
  Icon: typeof Search;
}> = [
  { id: "checker", label: "TikTok Checker", keyHint: "Alt+2", Icon: Search },
  { id: "fps", label: "FPS Patcher", keyHint: "Alt+3", Icon: Gauge },
  { id: "overlay", label: "X1T Overlay", keyHint: "Alt+4", Icon: Activity },
  { id: "blur", label: "X1T-Blur", keyHint: "Alt+5", Icon: Wind },
  { id: "smooth", label: "Smooth Frame", keyHint: "Alt+6", Icon: Sparkles },
];

function formatSpeed(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "0 B/s";
  if (bps < 1024) return `${Math.round(bps)} B/s`;
  if (bps < 1024 * 1024) return `${Math.round(bps / 1024)} KB/s`;
  return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
}

export default function HubPage() {
  const [tab, setTab] = useState<HandoffTarget>("downloader");
  const [dlView, setDlView] = useState<SidebarView>("dl");
  const [focusUrlSignal, setFocusUrlSignal] = useState(0);
  const [visited, setVisited] = useState<Record<HandoffTarget, boolean>>({
    downloader: true,
    checker: false,
    fps: false,
    overlay: false,
    blur: false,
    smooth: false,
  });
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [lang, setLang] = useState<Lang>("th");
  const [overlayActive, setOverlayActive] = useState(false);
  const [appearance, setAppearance] = useState<AppearanceSettings>(DEFAULT_APPEARANCE);
  const [resolvedDark, setResolvedDark] = useState(true);
  const [maximized, setMaximized] = useState(false);
  const [isMobile, setIsMobile] = useState(false);
  const [batchQueueOpen, setBatchQueueOpen] = useState(false);
  const batchQueue = useBatchQueue(!isMobile);
  const [telemetry, setTelemetry] = useState<DownloaderTelemetry>({
    bridgeOnline: false,
    activeCount: 0,
    queuedCount: 0,
    completedCount: 0,
    failedCount: 0,
    historyCount: 0,
    totalSpeedBps: 0,
    maxConcurrent: 3,
  });

  const updater = useAppUpdate();
  const { update, dismissed, dismiss, installing, progress, installError, installUpdate } =
    updater;

  const selectTab = useCallback((next: HandoffTarget) => {
    setTab(next);
    setVisited((prev) => (prev[next] ? prev : { ...prev, [next]: true }));
    setSettingsOpen(false);
  }, []);

  const selectDlView = useCallback((next: SidebarView) => {
    setTab("downloader");
    setDlView(next);
    setSettingsOpen(false);
  }, []);

  const handleAddUrl = useCallback(() => {
    setTab("downloader");
    setDlView("dl");
    setSettingsOpen(false);
    setFocusUrlSignal((n) => n + 1);
  }, []);

  useEffect(() => {
    return subscribeHandoffNavigation((target) => {
      selectTab(target);
    });
  }, [selectTab]);

  useEffect(() => {
    let current = readAppearance();
    applyAppearance(current);
    setAppearance(current);
    setResolvedDark(resolveTheme(current.theme) === "dark");

    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const onAppearanceChange = (event: Event) => {
      current = (event as CustomEvent<AppearanceSettings>).detail ?? readAppearance();
      applyAppearance(current);
      setAppearance(current);
      setResolvedDark(resolveTheme(current.theme) === "dark");
    };
    const onSystemThemeChange = () => {
      if (current.theme === "system") {
        applyAppearance(current);
        setResolvedDark(resolveTheme(current.theme) === "dark");
      }
    };

    window.addEventListener(APPEARANCE_CHANGE_EVENT, onAppearanceChange);
    media.addEventListener("change", onSystemThemeChange);
    return () => {
      window.removeEventListener(APPEARANCE_CHANGE_EVENT, onAppearanceChange);
      media.removeEventListener("change", onSystemThemeChange);
    };
  }, []);

  useEffect(() => {
    invoke<boolean>("overlay_running")
      .then((running) => setOverlayActive(Boolean(running)))
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (isMobile && (tab === "overlay" || tab === "blur" || tab === "smooth")) {
      setTab("downloader");
    }
  }, [isMobile, tab]);

  useEffect(() => {
    const win = getCurrentWindow();
    if (!win) return;
    let alive = true;
    const syncMax = () => {
      win.isMaximized().then((m) => {
        if (alive) setMaximized(Boolean(m));
      }).catch(() => {});
    };
    syncMax();
    let unlisten: (() => void) | undefined;
    win.onResized(syncMax).then((fn) => {
      if (alive) unlisten = fn;
      else fn();
    }).catch(() => {});
    return () => {
      alive = false;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    setLang(readStoredLang());

    const onLangChange = (event: Event) => {
      const next = (event as CustomEvent<unknown>).detail;
      if (next === "th" || next === "en") setLang(next);
    };
    window.addEventListener("x1t:lang-change", onLangChange);
    return () => window.removeEventListener("x1t:lang-change", onLangChange);
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      const map: Record<string, HandoffTarget> = {
        "1": "downloader",
        "2": "checker",
        "3": "fps",
        "4": "overlay",
        "5": "blur",
        "6": "smooth",
      };
      const target = map[e.key];
      if (target) {
        e.preventDefault();
        selectTab(target);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectTab]);

  const toggleTheme = useCallback(() => {
    const nextTheme = resolvedDark ? "light" : "dark";
    saveAppearance({ ...appearance, theme: nextTheme });
  }, [appearance, resolvedDark]);

  const visibleToolItems = useMemo(
    () =>
      isMobile
        ? TOOL_ITEMS.filter(
            (item) => item.id !== "overlay" && item.id !== "blur" && item.id !== "smooth"
          )
        : TOOL_ITEMS,
    [isMobile]
  );

  const speedText = formatSpeed(telemetry.totalSpeedBps);
  const speedPct = Math.min(
    100,
    Math.max(0, (telemetry.totalSpeedBps / (25 * 1024 * 1024)) * 100)
  );
  const queueBadgeCount = telemetry.activeCount + telemetry.queuedCount;
  const smoothFreeVramGb =
    batchQueue.gpu?.available &&
    batchQueue.gpu.vram_total_mb !== null &&
    batchQueue.gpu.vram_used_mb !== null &&
    batchQueue.gpu.vram_total_mb > 0
      ? Math.round(
          Math.max(0, (batchQueue.gpu.vram_total_mb - batchQueue.gpu.vram_used_mb) / 1024) * 10
        ) / 10
      : null;

  const activeContextLabel =
    tab === "downloader"
      ? dlView === "s"
        ? "Engine Settings"
        : DL_ITEMS.find((item) => item.id === dlView)?.label ?? "Downloader"
      : TOOL_ITEMS.find((item) => item.id === tab)?.label ?? "X1T Hub";

  return (
    <div className="relative flex h-screen w-screen overflow-hidden bg-[var(--bg)] text-[var(--text)]">
      {!appearance.reduceEffects && (
        <div
          aria-hidden="true"
          className="pointer-events-none fixed inset-0 z-0"
          style={{
            background:
              "radial-gradient(360px 280px at 0% 0%, var(--glow), transparent 72%)",
          }}
        />
      )}

      {/* Unified Prism Left Sidebar */}
      <aside className="relative z-10 flex w-[228px] shrink-0 select-none flex-col px-3 py-3.5">
        <div
          data-tauri-drag-region
          onDoubleClick={() => void getCurrentWindow()?.toggleMaximize()}
          className="mb-4 flex cursor-default items-center gap-2.5 px-2 py-0.5"
        >
          <img
            src="/icon.svg"
            alt=""
            width={22}
            height={22}
            className="pointer-events-none h-[22px] w-[22px] shrink-0 rounded-[6px]"
          />
          <span className="pointer-events-none text-[14px] font-semibold tracking-[-0.015em] text-[var(--text)]">
            X1T Hub
          </span>
        </div>

        <div className="space-y-5 overflow-y-auto pr-0.5">
          <div>
            <div className="mb-1.5 px-2.5 text-[10px] font-semibold tracking-[0.08em] text-[var(--muted)]">
              DOWNLOADER
            </div>
            <nav className="space-y-0.5" aria-label="Downloader views">
              {DL_ITEMS.map(({ id, label, Icon }) => {
                const active = tab === "downloader" && dlView === id;
                const count =
                  id === "q"
                    ? queueBadgeCount
                    : id === "h"
                      ? telemetry.historyCount
                      : null;
                return (
                  <button
                    key={id}
                    type="button"
                    onClick={() => selectDlView(id)}
                    aria-current={active ? "page" : undefined}
                    className={`flex h-8 w-full items-center gap-2.5 rounded-[8px] px-2.5 text-left text-[12.5px] font-medium transition-[background-color,color] duration-150 ease-[var(--ease-out)] ${
                      active
                        ? "bg-[var(--surface)] text-[var(--text)] ring-1 ring-[var(--border)]"
                        : "text-[var(--muted)] hover:bg-[var(--surface)]/50 hover:text-[var(--text2)]"
                    }`}
                  >
                    <Icon
                      className={`h-3.5 w-3.5 shrink-0 ${
                        active ? "text-[var(--accent-light)]" : "opacity-75"
                      }`}
                    />
                    <span className="truncate">{label}</span>
                    {count !== null && (
                      <span
                        className={`ml-auto text-[11px] tabular-nums ${
                          id === "q" && count > 0
                            ? "rounded-full bg-[var(--accent-dim)] px-1.5 py-0.5 font-semibold text-[var(--accent-light)]"
                            : "text-[var(--muted)]"
                        }`}
                      >
                        {count}
                      </span>
                    )}
                  </button>
                );
              })}
            </nav>
          </div>

          <div>
            <div className="mb-1.5 px-2.5 text-[10px] font-semibold tracking-[0.08em] text-[var(--muted)]">
              TOOLS
            </div>
            <nav className="space-y-0.5" aria-label="Hub tools">
              {TOOL_ITEMS.map(({ id, label, keyHint, Icon }) => {
                const active = tab === id;
                return (
                  <button
                    key={id}
                    type="button"
                    title={`${label} (${keyHint})`}
                    onClick={() => selectTab(id)}
                    aria-current={active ? "page" : undefined}
                    className={`flex h-8 w-full items-center gap-2.5 rounded-[8px] px-2.5 text-left text-[12.5px] font-medium transition-[background-color,color] duration-150 ease-[var(--ease-out)] ${
                      active
                        ? "bg-[var(--surface)] text-[var(--text)] ring-1 ring-[var(--border)]"
                        : "text-[var(--muted)] hover:bg-[var(--surface)]/50 hover:text-[var(--text2)]"
                    }`}
                  >
                    <Icon
                      className={`h-3.5 w-3.5 shrink-0 ${
                        active ? "text-[var(--accent-light)]" : "opacity-75"
                      }`}
                    />
                    <span className="truncate">{label}</span>
                    {id === "overlay" && overlayActive && (
                      <span
                        className="ml-auto h-1.5 w-1.5 rounded-full bg-[var(--success)]"
                        title="Overlay running"
                      />
                    )}
                  </button>
                );
              })}
            </nav>
          </div>
        </div>

        <div className="flex-1" />

        {/* Bottom-left Prism Speed Telemetry Card */}
        <div className="mb-2.5 rounded-[10px] border border-[var(--border)] bg-[var(--panel)]/85 p-3">
          <div className="text-[10px] font-semibold tracking-[0.08em] text-[var(--muted)]">
            TOTAL SPEED
          </div>
          <div className="mt-1 text-[19px] font-semibold leading-tight tracking-tight tabular-nums text-[var(--text)]">
            {speedText}
          </div>
          <div className="mt-2.5 h-[2px] w-full overflow-hidden rounded-full bg-[var(--border)]">
            <div
              className="h-full rounded-full bg-[var(--accent)] transition-[width] duration-300 ease-[var(--ease-out)]"
              style={{ width: `${telemetry.totalSpeedBps > 0 ? Math.max(8, speedPct) : 0}%` }}
            />
          </div>
          <div className="mt-2 flex items-center justify-between text-[11px] tabular-nums text-[var(--muted)]">
            <span>Active {telemetry.activeCount}</span>
            <span>Overlay {overlayActive ? "On" : "Off"}</span>
          </div>
        </div>

        {/* Sidebar Footer Bar */}
        <div className="flex items-center justify-between gap-2 px-1 pt-0.5">
          <div className="flex min-w-0 items-center gap-1.5 text-[11.5px]">
            <span
              className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                telemetry.bridgeOnline ? "bg-[var(--success)]" : "bg-[var(--muted)]"
              }`}
            />
            <span
              className={`truncate font-medium ${
                telemetry.bridgeOnline ? "text-[var(--success)]" : "text-[var(--muted)]"
              }`}
            >
              {telemetry.bridgeOnline ? "Bridge connected" : "Bridge offline"}
            </span>
          </div>

          <div className="flex shrink-0 items-center gap-1">
            <button
              type="button"
              onClick={toggleTheme}
              aria-label={resolvedDark ? "Switch to light theme" : "Switch to dark theme"}
              title={resolvedDark ? "Light theme" : "Dark theme"}
              className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--muted)] transition-colors hover:bg-[var(--surface)] hover:text-[var(--text)]"
            >
              {resolvedDark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
            </button>
            <button
              type="button"
              onClick={() => setSettingsOpen((prev) => !prev)}
              aria-label={settingsOpen ? "Close settings" : "Open settings"}
              aria-expanded={settingsOpen}
              title="Hub Settings"
              className={`inline-flex h-7 w-7 items-center justify-center rounded-[7px] transition-colors ${
                settingsOpen
                  ? "bg-[var(--accent-dim)] text-[var(--accent-light)]"
                  : "text-[var(--muted)] hover:bg-[var(--surface)] hover:text-[var(--text)]"
              }`}
            >
              <Settings className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </aside>

      {/* Inset Rounded Obsidian Workspace Frame */}
      <div className="relative z-10 flex min-w-0 flex-1 flex-col p-[7px] pl-0">
        <div className="flex h-full w-full flex-col overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--panel)] shadow-[0_14px_42px_-18px_rgba(0,0,0,0.75)]">
          {/* Top Contextual Toolbar & Frameless Window Controls */}
          <header
            data-tauri-drag-region
            className="flex h-[48px] shrink-0 select-none items-center justify-between gap-3 border-b border-[var(--border)] bg-[var(--surface)]/55 pl-4 pr-2.5"
          >
            <div className="flex min-w-0 items-center gap-3">
              <button
                type="button"
                onClick={handleAddUrl}
                className="prism-btn-primary inline-flex h-8 shrink-0 items-center gap-1.5 rounded-[8px] bg-[var(--accent)] px-3 text-xs font-semibold text-white transition-[background-color,transform] duration-150 ease-[var(--ease-out)] hover:bg-[var(--accent-hover)] active:scale-[0.97]"
              >
                <Plus className="h-3.5 w-3.5" />
                <span>Add URL</span>
              </button>

              <span className="h-4 w-px shrink-0 bg-[var(--border)]" aria-hidden="true" />

              <span
                data-tauri-drag-region
                onDoubleClick={() => void getCurrentWindow()?.toggleMaximize()}
                className="truncate text-xs font-medium text-[var(--text2)]"
              >
                {activeContextLabel}
              </span>
            </div>

            <div
              data-tauri-drag-region
              onDoubleClick={() => void getCurrentWindow()?.toggleMaximize()}
              className="min-w-[24px] flex-1 self-stretch"
            />

            <div className="flex shrink-0 items-center gap-1.5">
              {tab === "downloader" && (
                <button
                  type="button"
                  onClick={() => selectDlView(dlView === "s" ? "dl" : "s")}
                  aria-pressed={dlView === "s"}
                  className={`inline-flex h-7 items-center gap-1.5 rounded-[7px] border px-2.5 text-[11.5px] font-medium transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] active:scale-[0.97] ${
                    dlView === "s"
                      ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                      : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
                  }`}
                >
                  <SlidersHorizontal className="h-3.5 w-3.5" />
                  <span>Engine Settings</span>
                </button>
              )}
              <button
                type="button"
                onClick={() => persistLang(lang === "th" ? "en" : "th")}
                title="Switch language"
                className="inline-flex h-7 items-center rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2 text-[11px] font-semibold uppercase tracking-wide text-[var(--text2)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--text)]"
              >
                {lang}
              </button>

              <span className="mx-1 h-4 w-px shrink-0 bg-[var(--border)]" aria-hidden="true" />

              <div className="flex items-center gap-0.5" role="group" aria-label="Window controls">
                <button
                  type="button"
                  onClick={() => void getCurrentWindow()?.minimize()}
                  aria-label="Minimize window"
                  title="Minimize"
                  className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--muted)] transition-colors hover:bg-[var(--raised)] hover:text-[var(--text)]"
                >
                  <Minus className="h-3.5 w-3.5" />
                </button>
                <button
                  type="button"
                  onClick={() => void getCurrentWindow()?.toggleMaximize()}
                  aria-label={maximized ? "Restore window" : "Maximize window"}
                  title={maximized ? "Restore" : "Maximize"}
                  className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--muted)] transition-colors hover:bg-[var(--raised)] hover:text-[var(--text)]"
                >
                  {maximized ? (
                    <Copy className="h-3 w-3 -scale-x-100" />
                  ) : (
                    <Square className="h-3 w-3" />
                  )}
                </button>
                <button
                  type="button"
                  onClick={() => void getCurrentWindow()?.close()}
                  aria-label="Close window"
                  title="Close"
                  className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--muted)] transition-colors hover:bg-red-500/20 hover:text-[var(--danger)]"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          </header>

          {update && !dismissed && (
            <UpdateBanner
              update={update}
              lang={lang}
              installing={installing}
              progress={progress}
              installError={installError}
              onInstall={installUpdate}
              onDismiss={dismiss}
            />
          )}

          {/* Main Workspace Area */}
          <main className="relative min-h-0 flex-1 overflow-hidden">
            <div className={tab === "downloader" ? "hub-dl h-full w-full" : "hidden"}>
              <BridgeGate
                lang={lang}
                embedded
                activeView={dlView}
                onSelectView={selectDlView}
                onTelemetry={setTelemetry}
                focusUrlSignal={focusUrlSignal}
              />
            </div>
            {visited.checker && (
              <div className={tab === "checker" ? "h-full overflow-y-auto" : "hidden"}>
                <CheckerTab lang={lang} />
              </div>
            )}
            {visited.fps && (
              <div className={tab === "fps" ? "h-full overflow-y-auto" : "hidden"}>
                <FpsTab lang={lang} active={tab === "fps"} />
              </div>
            )}
            {visited.overlay && (
              <div className={tab === "overlay" ? "h-full overflow-y-auto" : "hidden"}>
                <OverlayTab
                  lang={lang}
                  active={tab === "overlay"}
                  onStatusChange={setOverlayActive}
                />
              </div>
            )}
            {!isMobile && visited.blur && (
              <div className={tab === "blur" ? "h-full overflow-y-auto" : "hidden"}>
                <BlurTab lang={lang} active={tab === "blur"} />
              </div>
            )}
            {!isMobile && visited.smooth && (
              <div className={tab === "smooth" ? "h-full overflow-y-auto" : "hidden"}>
                <SmoothFrameTab
                  lang={lang}
                  active={tab === "smooth"}
                  freeVramGb={smoothFreeVramGb}
                />
              </div>
            )}
            <HubSettingsView
              open={settingsOpen}
              lang={lang}
              onClose={() => setSettingsOpen(false)}
              onNavigateTab={selectTab}
              updater={updater}
            />
          </main>

          {/* Bottom Prism Telemetry Status Bar */}
          <footer className="flex h-[30px] shrink-0 items-center justify-between gap-3 border-t border-[var(--border)] bg-[var(--surface)]/75 px-4 text-[11px] tabular-nums text-[var(--muted)]">
            <div className="flex min-w-0 items-center gap-2.5">
              <span className="inline-flex items-center gap-1 font-medium text-[var(--accent-light)]">
                <ArrowDown className="h-3 w-3" />
                {speedText}
              </span>
              <span aria-hidden="true">·</span>
              <span>
                {telemetry.activeCount} active · {telemetry.queuedCount} queued
              </span>
            </div>

            <div className="flex shrink-0 items-center gap-2.5">
              <button
                type="button"
                onClick={() => setBatchQueueOpen((prev) => !prev)}
                className={`inline-flex items-center gap-1.5 rounded-[5px] border px-2 py-0.5 text-[10.5px] font-medium transition-colors ${
                  batchQueueOpen
                    ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                    : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
                }`}
              >
                <ListOrdered className="h-3 w-3" />
                <span>
                  Render{" "}
                  {batchQueue.jobs.filter(
                    (j) => j.status === "running" || j.status === "pending"
                  ).length}
                </span>
                <span aria-hidden="true">·</span>
                <span>{formatGpuBadge(batchQueue.gpu)}</span>
              </button>
              <span aria-hidden="true">·</span>
              <span>v{APP_VERSION}</span>
              <span aria-hidden="true">·</span>
              <span>Overlay {overlayActive ? "On" : "Off"}</span>
              <span aria-hidden="true">·</span>
              <span
                className={`inline-flex items-center gap-1 font-medium ${
                  telemetry.bridgeOnline ? "text-[var(--success)]" : "text-[var(--muted)]"
                }`}
              >
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    telemetry.bridgeOnline ? "bg-[var(--success)]" : "bg-[var(--muted)]"
                  }`}
                />
                {telemetry.bridgeOnline ? "Bridge OK" : "Bridge Offline"}
              </span>
            </div>
          </footer>
          {!isMobile && (
            <BatchQueueDrawer
              open={batchQueueOpen}
              onClose={() => setBatchQueueOpen(false)}
              jobs={batchQueue.jobs}
              gpu={batchQueue.gpu}
              activeProgress={batchQueue.activeProgress}
              onPickAndEnqueue={() => void batchQueue.pickAndEnqueue()}
              onPickAndEnqueueTool={(kind) => batchQueue.pickAndEnqueueTool(kind)}
              onCancel={(id) => void batchQueue.cancel(id)}
              onRetry={(id) => void batchQueue.retry(id)}
              onClearDone={() => void batchQueue.clearDone()}
            />
          )}
        </div>
      </div>
    </div>
  );
}
