"use client";

import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import dynamic from "next/dynamic";
import {
  Activity,
  ArrowDown,
  ArrowLeft,
  Clock,
  Copy,
  Cpu,
  Download,
  Gauge,
  Home,
  Layers,
  ListOrdered,
  Minus,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  Plus,
  Search,
  Settings,
  SlidersHorizontal,
  Sparkles,
  Square,
  Sun,
  Upload,
  Wind,
  X,
} from "lucide-react";
import "./x1t-shell.css";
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
import { getCurrentWindow, getTauri, invoke } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";
import appPkg from "../../../package.json";
import { DragSplitter } from "./DragSplitter";
import { ShellCommandPalette } from "./ShellCommandPalette";
import { ShellSettingsDrawer } from "./ShellSettingsDrawer";
import {
  DEFAULT_PANEL_PREFS,
  DEFAULT_UI_PREFS,
  PREF_BOUNDS,
  SHELL_MODULE_GROUPS,
  SHELL_MODULES,
  X1T_UI_PREFS_STORAGE_KEY,
  sanitizeUiPrefs,
  type BentoContainerWidth,
  type X1tUiPrefs,
} from "./shellPrefs";

const APP_VERSION = appPkg.version;

function TabFallback() {
  return (
    <div className="flex h-full items-center justify-center p-6" role="status" aria-label="Loading">
      <div className="flex flex-col items-center gap-2.5">
        <div
          className="h-6 w-6 animate-spin rounded-full border-2 border-[var(--border)] border-t-[var(--accent)]"
          aria-hidden="true"
        />
        <span className="x1t-t-xs text-[var(--muted)]">Loading…</span>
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

const DL_SUBVIEWS: Array<{ id: SidebarView; label: string; Icon: typeof Download }> = [
  { id: "dl", label: "Download", Icon: Download },
  { id: "q", label: "Queue", Icon: ListOrdered },
  { id: "h", label: "History", Icon: Clock },
];

const BENTO_WIDTH_CLASS: Record<BentoContainerWidth, string> = {
  standard: "max-w-[1120px]",
  wide: "max-w-[1380px]",
  full: "max-w-none",
};

const VIDEO_EXTS = /\.(mp4|mkv|mov|webm|avi|m4v|ts)$/i;

function ModuleIcon({
  id,
  className = "h-4 w-4",
}: {
  id: HandoffTarget;
  className?: string;
}) {
  switch (id) {
    case "downloader":
      return <Download className={className} strokeWidth={1.75} />;
    case "checker":
      return <Search className={className} strokeWidth={1.75} />;
    case "fps":
      return <Gauge className={className} strokeWidth={1.75} />;
    case "overlay":
      return <Activity className={className} strokeWidth={1.75} />;
    case "blur":
      return <Wind className={className} strokeWidth={1.75} />;
    case "smooth":
      return <Sparkles className={className} strokeWidth={1.75} />;
  }
}

function formatSpeed(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "0 B/s";
  if (bps < 1024) return `${Math.round(bps)} B/s`;
  if (bps < 1024 * 1024) return `${Math.round(bps / 1024)} KB/s`;
  return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
}

function baseName(filePath: string): string {
  const parts = filePath.split(/[/\\]/);
  return parts[parts.length - 1] || filePath;
}

export function X1tShell() {
  const [tab, setTab] = useState<HandoffTarget>("downloader");
  const [dlView, setDlView] = useState<SidebarView>("dl");
  const [focusUrlSignal, setFocusUrlSignal] = useState(0);
  const [bentoHubOpen, setBentoHubOpen] = useState(true);
  const [visited, setVisited] = useState<Record<HandoffTarget, boolean>>({
    downloader: true,
    checker: false,
    fps: false,
    overlay: false,
    blur: false,
    smooth: false,
  });
  const [hubSettingsOpen, setHubSettingsOpen] = useState(false);
  const [uiSettingsOpen, setUiSettingsOpen] = useState(false);
  const [cmdOpen, setCmdOpen] = useState(false);
  const [queueDrawerOpen, setQueueDrawerOpen] = useState(false);
  const [draggingLeft, setDraggingLeft] = useState(false);
  const [dropActive, setDropActive] = useState(false);
  const [replayToggle, setReplayToggle] = useState<"0" | "1">("0");
  const [toast, setToast] = useState<string | null>(null);
  const toastTimerRef = useRef<number | null>(null);

  const [prefs, setPrefs] = useState<X1tUiPrefs>(DEFAULT_UI_PREFS);
  const prefsLoadedRef = useRef(false);

  const [lang, setLang] = useState<Lang>("th");
  const [overlayActive, setOverlayActive] = useState(false);
  const [appearance, setAppearance] = useState<AppearanceSettings>(DEFAULT_APPEARANCE);
  const [resolvedDark, setResolvedDark] = useState(true);
  const [maximized, setMaximized] = useState(false);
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

  const batchQueue = useBatchQueue(true);
  const updater = useAppUpdate();
  const { update, dismissed, dismiss, installing, progress, installError, installUpdate } = updater;

  const showToast = useCallback((message: string) => {
    setToast(message);
    if (toastTimerRef.current !== null) {
      window.clearTimeout(toastTimerRef.current);
    }
    toastTimerRef.current = window.setTimeout(() => {
      setToast(null);
    }, 2400);
  }, []);

  useEffect(() => {
    return () => {
      if (toastTimerRef.current !== null) {
        window.clearTimeout(toastTimerRef.current);
      }
    };
  }, []);

  // Hydrate & persist production UI preferences in localStorage (x1t_ui_prefs_v1)
  useEffect(() => {
    try {
      const raw = window.localStorage.getItem(X1T_UI_PREFS_STORAGE_KEY);
      if (raw) setPrefs(sanitizeUiPrefs(JSON.parse(raw)));
    } catch {
      // Keep defaults on malformed storage
    } finally {
      prefsLoadedRef.current = true;
    }
  }, []);

  useEffect(() => {
    if (!prefsLoadedRef.current) return;
    try {
      window.localStorage.setItem(X1T_UI_PREFS_STORAGE_KEY, JSON.stringify(prefs));
    } catch {
      // Ignore storage quota errors
    }
  }, [prefs]);

  const updatePref = useCallback(<K extends keyof X1tUiPrefs>(key: K, value: X1tUiPrefs[K]) => {
    setPrefs((prev) => ({ ...prev, [key]: value }));
  }, []);

  const resetPanelSizes = useCallback(() => {
    setPrefs((prev) => ({ ...prev, ...DEFAULT_PANEL_PREFS }));
    showToast("Panel sizes reset to defaults");
  }, [showToast]);

  const resetAllPrefs = useCallback(() => {
    setPrefs(DEFAULT_UI_PREFS);
    showToast("UI settings reset to defaults");
  }, [showToast]);

  const replayStartup = useCallback(() => {
    if (prefs.motionPreset === "off" || !prefs.startupAnimEnabled) {
      showToast("Enable Startup Animation & Motion preset to replay");
      return;
    }
    setReplayToggle((prev) => (prev === "0" ? "1" : "0"));
    showToast("Replaying startup animation");
  }, [prefs.motionPreset, prefs.startupAnimEnabled, showToast]);

  const selectTab = useCallback((next: HandoffTarget) => {
    setTab(next);
    setVisited((prev) => (prev[next] ? prev : { ...prev, [next]: true }));
    setHubSettingsOpen(false);
    setBentoHubOpen(false);
  }, []);

  const selectDlView = useCallback((next: SidebarView) => {
    setTab("downloader");
    setDlView(next);
    setHubSettingsOpen(false);
    setBentoHubOpen(false);
  }, []);

  const handleAddUrl = useCallback(() => {
    setTab("downloader");
    setDlView("dl");
    setHubSettingsOpen(false);
    setBentoHubOpen(false);
    setFocusUrlSignal((n) => n + 1);
  }, []);

  const toggleLang = useCallback(() => {
    persistLang(lang === "th" ? "en" : "th");
  }, [lang]);

  const toggleTheme = useCallback(() => {
    const nextTheme = resolvedDark ? "light" : "dark";
    saveAppearance({ ...appearance, theme: nextTheme });
  }, [appearance, resolvedDark]);

  // Preserve handoff navigation between modules
  useEffect(() => {
    return subscribeHandoffNavigation((target) => {
      selectTab(target);
    });
  }, [selectTab]);

  // Preserve appearance / theme / accent sync with Hub Settings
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

  // Preserve overlay status check
  useEffect(() => {
    invoke<boolean>("overlay_running")
      .then((running) => setOverlayActive(Boolean(running)))
      .catch(() => {});
  }, []);

  // Preserve Tauri window maximize state sync
  useEffect(() => {
    const win = getCurrentWindow();
    if (!win) return;
    let alive = true;
    const syncMax = () => {
      win
        .isMaximized()
        .then((m) => {
          if (alive) setMaximized(Boolean(m));
        })
        .catch(() => {});
    };
    syncMax();
    let unlisten: (() => void) | undefined;
    win
      .onResized(syncMax)
      .then((fn) => {
        if (alive) unlisten = fn;
        else fn();
      })
      .catch(() => {});
    return () => {
      alive = false;
      unlisten?.();
    };
  }, []);

  // Preserve language sync
  useEffect(() => {
    setLang(readStoredLang());
    const onLangChange = (event: Event) => {
      const next = (event as CustomEvent<unknown>).detail;
      if (next === "th" || next === "en") setLang(next);
    };
    window.addEventListener("x1t:lang-change", onLangChange);
    return () => window.removeEventListener("x1t:lang-change", onLangChange);
  }, []);

  // Global keyboard shortcuts: Alt+1..6, Ctrl+K, Ctrl+,, Ctrl+J
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (mod && !e.altKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setCmdOpen((prev) => !prev);
        return;
      }
      if (mod && !e.altKey && e.key === ",") {
        e.preventDefault();
        setUiSettingsOpen((prev) => !prev);
        return;
      }
      if (mod && !e.altKey && e.key.toLowerCase() === "j") {
        e.preventDefault();
        if (prefs.layout === "dock") {
          showToast("Batch Queue dock is always open in Layout C");
        } else {
          setQueueDrawerOpen((prev) => !prev);
        }
        return;
      }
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
  }, [prefs.layout, selectTab, showToast]);

  // Shell-level Tauri file drag-drop -> enqueue videos when active tab has no own drop listener
  const ownDropTab = tab === "fps" || tab === "blur" || tab === "smooth";
  useEffect(() => {
    if (ownDropTab || !getTauri()) return;
    let alive = true;
    let unlisten: (() => void) | undefined;

    const handlePayload = (payload: { type: string; paths?: string[] }) => {
      if (!alive) return;
      if (payload.type === "over" || payload.type === "enter") {
        setDropActive(true);
      } else if (payload.type === "leave" || payload.type === "cancel") {
        setDropActive(false);
      } else if (payload.type === "drop") {
        setDropActive(false);
        const videos = (payload.paths ?? []).filter((p) => VIDEO_EXTS.test(p));
        if (videos.length > 0) {
          batchQueue
            .enqueue(videos)
            .then(() => showToast(`Queued ${videos.length} video(s) into Render Queue`))
            .catch((err) => showToast(err instanceof Error ? err.message : String(err)));
        }
      }
    };

    const t = getTauri();
    if (t?.webview?.getCurrentWebview) {
      t.webview
        .getCurrentWebview()
        .onDragDropEvent((ev) => handlePayload(ev.payload))
        .then((fn) => {
          if (alive) unlisten = fn;
          else fn();
        })
        .catch(() => {});
    } else if (t?.event?.listen) {
      t.event
        .listen<{ type: string; paths?: string[] }>("tauri://drag-drop", (ev) =>
          handlePayload(ev.payload)
        )
        .then((fn) => {
          if (alive) unlisten = fn;
          else fn();
        })
        .catch(() => {});
    }

    return () => {
      alive = false;
      unlisten?.();
    };
  }, [batchQueue, ownDropTab, showToast]);

  const speedText = formatSpeed(telemetry.totalSpeedBps);
  const queueBadgeCount = telemetry.activeCount + telemetry.queuedCount;
  const activeRenderCount = batchQueue.jobs.filter(
    (j) => j.status === "running" || j.status === "pending"
  ).length;
  const runningRenderJobs = batchQueue.jobs.filter((j) => j.status === "running");

  const smoothFreeVramGb =
    batchQueue.gpu?.available &&
    batchQueue.gpu.vram_total_mb !== null &&
    batchQueue.gpu.vram_used_mb !== null &&
    batchQueue.gpu.vram_total_mb > 0
      ? Math.round(
          Math.max(0, (batchQueue.gpu.vram_total_mb - batchQueue.gpu.vram_used_mb) / 1024) * 10
        ) / 10
      : null;

  const currentMeta = useMemo(
    () => SHELL_MODULES.find((m) => m.id === tab) ?? SHELL_MODULES[0],
    [tab]
  );

  const activeContextLabel =
    prefs.layout === "bento" && bentoHubOpen && !hubSettingsOpen
      ? "Bento Hub"
      : tab === "downloader"
        ? dlView === "s"
          ? "Engine Settings"
          : DL_SUBVIEWS.find((v) => v.id === dlView)?.label ?? "Downloader"
        : currentMeta.label;

  const rootStyle = {
    "--x1t-font-scale": String(prefs.fontScale / 100),
    "--motion-speed": String(prefs.motionSpeed),
  } as CSSProperties;

  const showLeftRail = prefs.layout === "dock" || prefs.layout === "studio";
  const showDockRight = prefs.layout === "dock";
  const showStudioInspector = prefs.layout === "studio";
  const showBentoHubOverlay = prefs.layout === "bento" && bentoHubOpen && !hubSettingsOpen;

  const gpuAvailable = Boolean(batchQueue.gpu?.available);
  const gpuUtil = batchQueue.gpu?.gpu_util ?? null;
  const vramUsedGb =
    batchQueue.gpu?.vram_used_mb !== null && batchQueue.gpu?.vram_used_mb !== undefined
      ? (batchQueue.gpu.vram_used_mb / 1024).toFixed(1)
      : null;
  const vramTotalGb =
    batchQueue.gpu?.vram_total_mb !== null && batchQueue.gpu?.vram_total_mb !== undefined
      ? (batchQueue.gpu.vram_total_mb / 1024).toFixed(1)
      : null;
  const vramPct =
    batchQueue.gpu?.vram_total_mb && batchQueue.gpu.vram_total_mb > 0 && batchQueue.gpu.vram_used_mb !== null
      ? Math.min(100, Math.max(0, (batchQueue.gpu.vram_used_mb / batchQueue.gpu.vram_total_mb) * 100))
      : 0;

  return (
    <div
      data-motion={prefs.motionPreset}
      data-density={prefs.density}
      data-startup={prefs.startupAnimEnabled ? "on" : "off"}
      data-replay={replayToggle}
      style={rootStyle}
      className="x1t-shell relative flex h-screen w-screen flex-col overflow-hidden bg-[var(--bg)] text-[var(--text)]"
    >
      {/* Custom Frameless Titlebar (no FloatingLayoutSwitcher, full width) */}
      <header
        data-tauri-drag-region
        style={{ height: "var(--x1t-bar-h)" }}
        className="x1t-intro-1 flex shrink-0 select-none items-center justify-between gap-3 border-b border-[var(--border)] bg-[var(--panel)] px-3"
      >
        <div className="flex min-w-0 items-center gap-2.5">
          <div
            data-tauri-drag-region
            onDoubleClick={() => void getCurrentWindow()?.toggleMaximize()}
            className="flex shrink-0 items-center gap-2"
          >
            <img
              src="/icon.svg"
              alt=""
              width={22}
              height={22}
              className="pointer-events-none h-[22px] w-[22px] shrink-0 rounded-[6px]"
            />
            <span className="pointer-events-none x1t-t-sm hidden font-semibold tracking-tight text-[var(--text)] sm:inline">
              X1T Hub
            </span>
          </div>

          <span className="hidden h-4 w-px shrink-0 bg-[var(--border)] sm:block" aria-hidden="true" />

          <button
            type="button"
            onClick={handleAddUrl}
            className="x1t-t-surface x1t-press x1t-cta x1t-t-xs inline-flex min-h-[30px] shrink-0 items-center gap-1.5 rounded-[8px] bg-[#C8283F] px-2.5 font-semibold text-white hover:bg-[#E5384F]"
          >
            <Plus className="h-3.5 w-3.5" strokeWidth={2} />
            <span className="hidden sm:inline">Add URL</span>
          </button>

          <span
            data-tauri-drag-region
            onDoubleClick={() => void getCurrentWindow()?.toggleMaximize()}
            className="x1t-t-xs min-w-0 truncate font-medium text-[var(--text2)]"
          >
            {activeContextLabel}
          </span>
        </div>

        {/* Drag spacer + Command Palette trigger */}
        <div
          data-tauri-drag-region
          onDoubleClick={() => void getCurrentWindow()?.toggleMaximize()}
          className="flex min-w-[20px] flex-1 items-center justify-center self-stretch"
        >
          <button
            type="button"
            onClick={() => setCmdOpen(true)}
            className="x1t-t-surface x1t-press x1t-t-xs hidden h-8 w-full max-w-[300px] items-center justify-between gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[var(--muted)] hover:border-[var(--border-strong)] hover:text-[var(--text2)] md:flex"
          >
            <span className="flex min-w-0 items-center gap-1.5">
              <Search className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
              <span className="truncate">Command palette…</span>
            </span>
            <kbd className="shrink-0 rounded-[5px] border border-[var(--border)] bg-[var(--panel)] px-1.5 py-0.5 text-[10.5px] text-[var(--text2)]">
              Ctrl+K
            </kbd>
          </button>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          {tab === "downloader" && !showBentoHubOverlay && (
            <button
              type="button"
              onClick={() => selectDlView(dlView === "s" ? "dl" : "s")}
              aria-pressed={dlView === "s"}
              title="Downloader Engine Settings"
              className={`x1t-t-surface x1t-press x1t-t-xs hidden h-7 items-center gap-1.5 rounded-[7px] border px-2 font-medium xl:inline-flex ${
                dlView === "s"
                  ? "border-[#E5384F]/40 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                  : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
              }`}
            >
              <SlidersHorizontal className="h-3.5 w-3.5" strokeWidth={1.75} />
              <span>Engine</span>
            </button>
          )}

          <button
            type="button"
            onClick={() => setCmdOpen(true)}
            aria-label="Open command palette"
            title="Command Palette (Ctrl+K)"
            className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--muted)] hover:bg-[var(--raised)] hover:text-[var(--text)] md:hidden"
          >
            <Search className="h-3.5 w-3.5" />
          </button>

          <button
            type="button"
            onClick={toggleTheme}
            aria-label={resolvedDark ? "Switch to light theme" : "Switch to dark theme"}
            title={resolvedDark ? "Light theme" : "Dark theme"}
            className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--muted)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
          >
            {resolvedDark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
          </button>

          <button
            type="button"
            onClick={toggleLang}
            title="Switch language"
            className="inline-flex h-7 items-center rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2 text-[11px] font-semibold uppercase tracking-wide text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
          >
            {lang}
          </button>

          <button
            type="button"
            onClick={() => setUiSettingsOpen((prev) => !prev)}
            aria-label="UI Settings"
            aria-pressed={uiSettingsOpen}
            title="UI Settings (Ctrl+,)"
            className={`inline-flex h-7 items-center gap-1 rounded-[7px] border px-2 text-[11px] font-medium ${
              uiSettingsOpen
                ? "border-[#E5384F]/45 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)] hover:text-[var(--text)]"
            }`}
          >
            <SlidersHorizontal className="h-3.5 w-3.5" strokeWidth={1.75} />
            <span className="hidden lg:inline">UI</span>
          </button>

          <button
            type="button"
            onClick={() => setHubSettingsOpen((prev) => !prev)}
            aria-label={hubSettingsOpen ? "Close Hub Settings" : "Open Hub Settings"}
            aria-expanded={hubSettingsOpen}
            title="Hub System Settings"
            className={`inline-flex h-7 w-7 items-center justify-center rounded-[7px] ${
              hubSettingsOpen
                ? "bg-[rgba(229,56,79,0.14)] text-[#E5384F]"
                : "text-[var(--muted)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
            }`}
          >
            <Settings className="h-3.5 w-3.5" />
          </button>

          <span className="mx-0.5 h-4 w-px shrink-0 bg-[var(--border)]" aria-hidden="true" />

          <div className="flex items-center gap-0.5" role="group" aria-label="Window controls">
            <button
              type="button"
              onClick={() => void getCurrentWindow()?.minimize()}
              aria-label="Minimize window"
              title="Minimize"
              className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--muted)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
            >
              <Minus className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={() => void getCurrentWindow()?.toggleMaximize()}
              aria-label={maximized ? "Restore window" : "Maximize window"}
              title={maximized ? "Restore" : "Maximize"}
              className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--muted)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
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
              className="inline-flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--muted)] hover:bg-red-500/20 hover:text-[var(--danger)]"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </header>

      {/* Layout B horizontal module nav strip */}
      {prefs.layout === "bento" && (
        <nav
          aria-label="Bento navigation"
          className="x1t-intro-2 x1t-scroll flex shrink-0 items-center gap-1 overflow-x-auto border-b border-[var(--border)] bg-[var(--panel)] px-3 py-1.5"
        >
          <button
            type="button"
            onClick={() => {
              setBentoHubOpen(true);
              setHubSettingsOpen(false);
            }}
            className={`x1t-t-surface x1t-press x1t-t-xs inline-flex min-h-[32px] shrink-0 items-center gap-1.5 rounded-[8px] border px-3 font-medium ${
              bentoHubOpen && !hubSettingsOpen
                ? "border-[#E5384F]/40 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                : "border-transparent text-[var(--text2)] hover:bg-white/[0.05] hover:text-[var(--text)]"
            }`}
          >
            <Home className="h-3.5 w-3.5" strokeWidth={1.75} />
            <span>Hub</span>
          </button>
          {SHELL_MODULES.map((mod) => {
            const active = !bentoHubOpen && !hubSettingsOpen && tab === mod.id;
            return (
              <button
                key={mod.id}
                type="button"
                onClick={() => selectTab(mod.id)}
                className={`x1t-t-surface x1t-press x1t-t-xs inline-flex min-h-[32px] shrink-0 items-center gap-1.5 rounded-[8px] border px-3 font-medium ${
                  active
                    ? "border-[#E5384F]/40 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                    : "border-transparent text-[var(--text2)] hover:bg-white/[0.05] hover:text-[var(--text)]"
                }`}
              >
                <ModuleIcon id={mod.id} className="h-3.5 w-3.5" />
                <span>{mod.shortLabel}</span>
              </button>
            );
          })}
        </nav>
      )}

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

      {/* Main Workspace Flex Row */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        {/* Left Collapsible + Resizable Rail (Layout C Dock + Layout A Studio) */}
        {showLeftRail && (
          <>
            <aside
              style={{ width: prefs.leftRailCollapsed ? 60 : prefs.leftRailWidth }}
              className={[
                "x1t-intro-2 flex shrink-0 select-none flex-col bg-[var(--panel)]",
                draggingLeft ? "" : "x1t-t-rail",
              ].join(" ")}
            >
              <div className="flex shrink-0 items-center justify-between border-b border-[var(--border)] px-2.5 py-2">
                {!prefs.leftRailCollapsed && (
                  <span className="x1t-t-xs pl-1 font-medium text-[var(--muted)]">Workspace</span>
                )}
                <button
                  type="button"
                  onClick={() => updatePref("leftRailCollapsed", !prefs.leftRailCollapsed)}
                  aria-label={prefs.leftRailCollapsed ? "Expand sidebar" : "Collapse sidebar"}
                  className="x1t-t-surface x1t-press flex h-7 w-7 items-center justify-center rounded-[7px] text-[var(--text2)] hover:bg-white/[0.06] hover:text-[var(--text)]"
                >
                  {prefs.leftRailCollapsed ? (
                    <PanelLeftOpen className="h-4 w-4" strokeWidth={1.75} />
                  ) : (
                    <PanelLeftClose className="h-4 w-4" strokeWidth={1.75} />
                  )}
                </button>
              </div>

              <nav
                aria-label="X1T modules"
                className="x1t-scroll flex-1 space-y-4 overflow-y-auto p-2"
              >
                {SHELL_MODULE_GROUPS.map((group) => {
                  const groupModules = SHELL_MODULES.filter((m) => m.group === group);
                  return (
                    <div key={group}>
                      {!prefs.leftRailCollapsed && (
                        <div className="x1t-t-xs mb-1.5 px-2 font-medium text-[var(--muted)]">
                          {group}
                        </div>
                      )}
                      <div className="space-y-1">
                        {groupModules.map((mod) => {
                          const active = tab === mod.id && !hubSettingsOpen;
                          return (
                            <div key={mod.id} className="space-y-0.5">
                              <button
                                type="button"
                                onClick={() => selectTab(mod.id)}
                                title={`${mod.label} (${mod.keyHint})`}
                                aria-current={active ? "page" : undefined}
                                className={[
                                  "x1t-t-surface x1t-press x1t-t-sm relative flex min-h-[var(--x1t-ctrl-h)] w-full items-center gap-2.5 rounded-[9px] px-2.5 text-left",
                                  active
                                    ? "bg-[rgba(229,56,79,0.14)] font-medium text-[var(--text)]"
                                    : "text-[var(--text2)] hover:bg-white/[0.05] hover:text-[var(--text)]",
                                  prefs.leftRailCollapsed ? "justify-center px-0" : "",
                                ].join(" ")}
                              >
                                {active && (
                                  <span
                                    aria-hidden="true"
                                    className="absolute top-2 bottom-2 left-0 w-[2px] rounded-full bg-[#E5384F]"
                                  />
                                )}
                                <ModuleIcon
                                  id={mod.id}
                                  className={`h-4 w-4 shrink-0 ${
                                    active ? "text-[#E5384F]" : "text-[var(--text2)]"
                                  }`}
                                />
                                {!prefs.leftRailCollapsed && (
                                  <>
                                    <span className="truncate">{mod.shortLabel}</span>
                                    {mod.id === "overlay" && overlayActive && (
                                      <span
                                        className="ml-auto h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--success)]"
                                        title="Overlay running"
                                      />
                                    )}
                                    {mod.id === "downloader" && queueBadgeCount > 0 && (
                                      <span className="x1t-num ml-auto rounded-full bg-[rgba(229,56,79,0.18)] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#E5384F]">
                                        {queueBadgeCount}
                                      </span>
                                    )}
                                  </>
                                )}
                              </button>

                              {/* Downloader subviews when expanded & active */}
                              {mod.id === "downloader" &&
                                !prefs.leftRailCollapsed &&
                                tab === "downloader" && (
                                  <div className="ml-4 space-y-0.5 border-l border-[var(--border)] pl-2.5 pt-0.5">
                                    {DL_SUBVIEWS.map(({ id, label, Icon }) => {
                                      const subActive = dlView === id && !hubSettingsOpen;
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
                                          className={`x1t-t-surface x1t-t-xs flex h-7 w-full items-center gap-2 rounded-[7px] px-2 text-left ${
                                            subActive
                                              ? "bg-[var(--raised)] font-medium text-[var(--text)]"
                                              : "text-[var(--muted)] hover:bg-white/[0.04] hover:text-[var(--text2)]"
                                          }`}
                                        >
                                          <Icon className="h-3.5 w-3.5 shrink-0" />
                                          <span className="truncate">{label}</span>
                                          {count !== null && (
                                            <span className="x1t-num ml-auto text-[10.5px] text-[var(--muted)]">
                                              {count}
                                            </span>
                                          )}
                                        </button>
                                      );
                                    })}
                                  </div>
                                )}
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  );
                })}
              </nav>

              {/* Left Rail footer: real download speed summary */}
              {!prefs.leftRailCollapsed && (
                <div className="shrink-0 border-t border-[var(--border)] p-2.5">
                  <div className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-2.5">
                    <div className="flex items-center justify-between text-[10.5px] font-medium text-[var(--muted)]">
                      <span>DL Speed</span>
                      <span
                        className={`h-1.5 w-1.5 rounded-full ${
                          telemetry.bridgeOnline ? "bg-[var(--success)]" : "bg-[var(--muted)]"
                        }`}
                        title={telemetry.bridgeOnline ? "Bridge connected" : "Bridge offline"}
                      />
                    </div>
                    <div className="x1t-num x1t-t-base mt-0.5 font-semibold text-[var(--text)]">
                      {speedText}
                    </div>
                    <div className="x1t-num mt-1 flex items-center justify-between text-[11px] text-[var(--muted)]">
                      <span>Active {telemetry.activeCount}</span>
                      <span>Render {activeRenderCount}</span>
                    </div>
                  </div>
                </div>
              )}
            </aside>

            {!prefs.leftRailCollapsed ? (
              <DragSplitter
                orientation="vertical"
                direction={1}
                value={prefs.leftRailWidth}
                min={PREF_BOUNDS.leftRailWidth.min}
                max={PREF_BOUNDS.leftRailWidth.max}
                step={PREF_BOUNDS.leftRailWidth.step}
                label="Resize Left Rail"
                onChange={(next) => updatePref("leftRailWidth", next)}
                onDraggingChange={setDraggingLeft}
              />
            ) : (
              <div className="w-px shrink-0 bg-[var(--border)]" aria-hidden="true" />
            )}
          </>
        )}

        {/* Center Persistent Stage (ALL 6 real modules stay mounted via hidden) */}
        <main className="x1t-intro-3 relative flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--bg)]">
          {/* Universal Drop overlay when dragging files over shell on non-drop tabs */}
          {dropActive && !ownDropTab && (
            <div className="pointer-events-none fixed inset-0 z-50 flex items-center justify-center bg-[#0B0B0D]/70 backdrop-blur-[2px]">
              <div className="rounded-[14px] border-2 border-dashed border-[#E5384F] bg-[#121216] px-8 py-6 text-center">
                <Upload className="mx-auto h-7 w-7 text-[#E5384F]" strokeWidth={1.75} />
                <div className="x1t-t-base mt-2 font-semibold text-[var(--text)]">
                  Drop videos to enqueue into Render Queue
                </div>
              </div>
            </div>
          )}

          {/* Layout B Bento Hub Home View (100% real data, zero mocks) */}
          {showBentoHubOverlay && (
            <div className="x1t-stage x1t-scroll flex-1 overflow-y-auto p-[var(--x1t-pad)]">
              <div
                className={`mx-auto space-y-[var(--x1t-gap)] ${BENTO_WIDTH_CLASS[prefs.bentoContainerWidth]}`}
              >
                <div className="flex flex-wrap items-end justify-between gap-3">
                  <div>
                    <h1 className="x1t-t-xl font-semibold tracking-tight text-[var(--text)]">
                      X1T Hub Workspace
                    </h1>
                    <p className="x1t-t-sm mt-0.5 text-[var(--text2)]">
                      Jump straight into any real pipeline tool or monitor live hardware and queue status
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => void batchQueue.pickAndEnqueue()}
                    className="x1t-t-surface x1t-press x1t-cta x1t-t-xs inline-flex min-h-[var(--x1t-ctrl-h)] items-center gap-1.5 rounded-[9px] bg-[#C8283F] px-4 font-semibold text-white hover:bg-[#E5384F]"
                  >
                    <Plus className="h-4 w-4" />
                    <span>Pick Videos for Queue</span>
                  </button>
                </div>

                {/* Real Module Launch Grid */}
                <div
                  className={prefs.bentoPresetCols === 2 ? "x1t-cq-bento-2" : "x1t-cq-bento-3"}
                >
                  {SHELL_MODULES.map((mod) => (
                    <button
                      key={mod.id}
                      type="button"
                      onClick={() => selectTab(mod.id)}
                      className="x1t-card-interactive x1t-press flex flex-col justify-between rounded-[14px] border border-[var(--border)] bg-[var(--panel)] p-[var(--x1t-card-pad)] text-left hover:border-[#E5384F]/45"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="flex h-9 w-9 items-center justify-center rounded-[9px] border border-[#E5384F]/30 bg-[rgba(229,56,79,0.14)] text-[#E5384F]">
                          <ModuleIcon id={mod.id} className="h-4 w-4" />
                        </span>
                        <span className="x1t-num rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[10.5px] text-[var(--muted)]">
                          {mod.keyHint}
                        </span>
                      </div>
                      <div className="mt-4">
                        <div className="x1t-t-base font-semibold text-[var(--text)]">
                          {mod.label}
                        </div>
                        <p className="x1t-t-xs mt-1 text-[var(--text2)]">{mod.subtitle}</p>
                      </div>
                      <div className="mt-3 flex items-center justify-between border-t border-[var(--border)] pt-2.5 text-[11px] text-[var(--muted)]">
                        <span>{mod.group}</span>
                        <span className="text-[#E5384F]">
                          {mod.id === "overlay"
                            ? overlayActive
                              ? "Running"
                              : "Stopped"
                            : mod.id === "downloader"
                              ? `${telemetry.activeCount} active`
                              : "Open"}
                        </span>
                      </div>
                    </button>
                  ))}
                </div>

                {/* Real Hardware Telemetry & Active Render Queue */}
                <div className="x1t-cq-bento-telemetry gap-[var(--x1t-gap)]">
                  <div className="x1t-cq-bento-left rounded-[14px] border border-[var(--border)] bg-[var(--panel)] p-[var(--x1t-card-pad)]">
                    <div className="flex items-center justify-between">
                      <div className="flex items-center gap-2">
                        <Cpu className="h-4 w-4 text-[#E5384F]" strokeWidth={1.75} />
                        <span className="x1t-t-sm font-semibold text-[var(--text)]">
                          Live Telemetry
                        </span>
                      </div>
                      <span
                        className={`text-[11px] font-medium ${
                          telemetry.bridgeOnline ? "text-[var(--success)]" : "text-[var(--muted)]"
                        }`}
                      >
                        {telemetry.bridgeOnline ? "Bridge OK" : "Bridge Offline"}
                      </span>
                    </div>

                    <div className="x1t-num mt-4 grid grid-cols-2 gap-2.5">
                      <div className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3">
                        <div className="x1t-t-xs text-[var(--muted)]">Download Speed</div>
                        <div className="x1t-t-lg mt-0.5 font-semibold text-[var(--text)]">
                          {speedText}
                        </div>
                      </div>
                      {gpuAvailable && gpuUtil !== null ? (
                        <div className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3">
                          <div className="x1t-t-xs text-[var(--muted)]">GPU Util</div>
                          <div className="x1t-t-lg mt-0.5 font-semibold text-[var(--text)]">
                            {Math.round(gpuUtil)}%
                          </div>
                        </div>
                      ) : (
                        <div className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3">
                          <div className="x1t-t-xs text-[var(--muted)]">Overlay Status</div>
                          <div className="x1t-t-lg mt-0.5 font-semibold text-[var(--text)]">
                            {overlayActive ? "On" : "Off"}
                          </div>
                        </div>
                      )}
                    </div>

                    {gpuAvailable && vramUsedGb !== null && vramTotalGb !== null && (
                      <div className="mt-4">
                        <div className="x1t-num x1t-t-xs mb-1.5 flex items-center justify-between">
                          <span className="text-[var(--text2)]">VRAM Used</span>
                          <span className="font-medium text-[var(--text)]">
                            {vramUsedGb} / {vramTotalGb} GB
                          </span>
                        </div>
                        <div className="h-2 w-full overflow-hidden rounded-full bg-white/[0.07]">
                          <div
                            className="x1t-t-width h-full rounded-full bg-[#E5384F]"
                            style={{ width: `${vramPct}%` }}
                          />
                        </div>
                      </div>
                    )}
                  </div>

                  <div className="x1t-cq-bento-right rounded-[14px] border border-[var(--border)] bg-[var(--panel)] p-[var(--x1t-card-pad)]">
                    <div className="mb-3 flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <h2 className="x1t-t-sm font-semibold text-[var(--text)]">
                          Render Queue
                        </h2>
                        <span className="x1t-num rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[11px] text-[var(--text2)]">
                          {batchQueue.jobs.length} total
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={() => setQueueDrawerOpen(true)}
                        className="x1t-t-surface x1t-press x1t-t-xs rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1 font-medium text-[var(--text2)] hover:text-[var(--text)]"
                      >
                        Open Drawer
                      </button>
                    </div>

                    {runningRenderJobs.length === 0 ? (
                      <div className="x1t-t-xs rounded-[10px] border border-dashed border-[var(--border)] bg-[var(--raised)]/40 px-4 py-6 text-center text-[var(--muted)]">
                        {batchQueue.jobs.length > 0
                          ? `${batchQueue.jobs.length} job(s) in queue — open drawer to inspect.`
                          : "No active render jobs. Pick videos or drag into FPS/Blur/Smooth tabs."}
                      </div>
                    ) : (
                      <div className="space-y-2">
                        {runningRenderJobs.map((job) => {
                          const pct =
                            batchQueue.activeProgress !== null
                              ? batchQueue.activeProgress
                              : job.progress;
                          return (
                            <div
                              key={job.id}
                              className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3"
                            >
                              <div className="flex items-center justify-between gap-2">
                                <span className="x1t-t-xs truncate font-medium text-[var(--text)]">
                                  {baseName(job.input)}
                                </span>
                                <span className="x1t-num x1t-t-xs shrink-0 text-[var(--text2)]">
                                  {Math.round(pct)}%
                                </span>
                              </div>
                              <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-white/[0.07]">
                                <div
                                  className="x1t-t-width h-full rounded-full bg-[#E5384F]"
                                  style={{ width: `${Math.round(pct)}%` }}
                                />
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>
                </div>
              </div>
            </div>
          )}

          {/* Layout B back-to-hub bar when inside a focused module */}
          {prefs.layout === "bento" && !bentoHubOpen && !hubSettingsOpen && (
            <div className="flex shrink-0 items-center justify-between border-b border-[var(--border)] bg-[var(--panel)]/60 px-4 py-2">
              <button
                type="button"
                onClick={() => setBentoHubOpen(true)}
                className="x1t-t-surface x1t-press x1t-t-xs inline-flex items-center gap-1.5 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1 font-medium text-[var(--text2)] hover:text-[var(--text)]"
              >
                <ArrowLeft className="h-3.5 w-3.5" />
                <span>Back to Bento Hub</span>
              </button>
              <span className="x1t-t-xs text-[var(--muted)]">{currentMeta.subtitle}</span>
            </div>
          )}

          {/* Compact Universal Drop Strip on non-drop tabs inside Layout C Dock */}
          {prefs.layout === "dock" && !ownDropTab && !hubSettingsOpen && (
            <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--panel)]/50 px-3.5 py-1.5">
              <div className="x1t-t-xs flex min-w-0 items-center gap-2 text-[var(--muted)]">
                <Upload className="h-3.5 w-3.5 shrink-0 text-[#E5384F]" strokeWidth={1.75} />
                <span className="truncate">
                  Drop MP4/MKV/MOV anywhere to enqueue into Render Queue
                </span>
              </div>
              <button
                type="button"
                onClick={() => void batchQueue.pickAndEnqueue()}
                className="x1t-t-surface x1t-press x1t-t-xs shrink-0 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1 font-medium text-[var(--text)] hover:border-[#E5384F]/45"
              >
                Pick Videos
              </button>
            </div>
          )}

          {/* Persistent Real Module Stage (keeps all 6 modules mounted safely) */}
          <div className={showBentoHubOverlay ? "hidden" : "relative min-h-0 flex-1 overflow-hidden"}>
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
              <div className={tab === "checker" ? "x1t-stage h-full overflow-y-auto" : "hidden"}>
                <CheckerTab lang={lang} />
              </div>
            )}
            {visited.fps && (
              <div className={tab === "fps" ? "x1t-stage h-full overflow-y-auto" : "hidden"}>
                <FpsTab lang={lang} active={tab === "fps"} />
              </div>
            )}
            {visited.overlay && (
              <div className={tab === "overlay" ? "x1t-stage h-full overflow-y-auto" : "hidden"}>
                <OverlayTab
                  lang={lang}
                  active={tab === "overlay"}
                  onStatusChange={setOverlayActive}
                />
              </div>
            )}
            {visited.blur && (
              <div className={tab === "blur" ? "x1t-stage h-full overflow-y-auto" : "hidden"}>
                <BlurTab lang={lang} active={tab === "blur"} />
              </div>
            )}
            {visited.smooth && (
              <div className={tab === "smooth" ? "x1t-stage h-full overflow-y-auto" : "hidden"}>
                <SmoothFrameTab
                  lang={lang}
                  active={tab === "smooth"}
                  freeVramGb={smoothFreeVramGb}
                />
              </div>
            )}
            <HubSettingsView
              open={hubSettingsOpen}
              lang={lang}
              onClose={() => setHubSettingsOpen(false)}
              onNavigateTab={selectTab}
              updater={updater}
            />
          </div>
        </main>

        {/* Layout C: Permanent Resizable Right Render Queue & Watch Folder Dock */}
        {showDockRight && (
          <>
            <DragSplitter
              orientation="vertical"
              direction={-1}
              value={prefs.dockRightWidth}
              min={PREF_BOUNDS.dockRightWidth.min}
              max={PREF_BOUNDS.dockRightWidth.max}
              step={PREF_BOUNDS.dockRightWidth.step}
              label="Resize Render Queue Dock"
              onChange={(next) => updatePref("dockRightWidth", next)}
              className="hidden lg:flex"
            />
            <aside
              style={{ width: prefs.dockRightWidth }}
              className="x1t-intro-4 hidden shrink-0 flex-col bg-[var(--panel)] lg:flex"
            >
              <BatchQueueDrawer
                mode="dock"
                open={true}
                onClose={() => {}}
                jobs={batchQueue.jobs}
                gpu={batchQueue.gpu}
                activeProgress={batchQueue.activeProgress}
                onPickAndEnqueue={() => void batchQueue.pickAndEnqueue()}
                onPickAndEnqueueTool={(kind) => batchQueue.pickAndEnqueueTool(kind)}
                onCancel={(id) => void batchQueue.cancel(id)}
                onRetry={(id) => void batchQueue.retry(id)}
                onClearDone={() => void batchQueue.clearDone()}
              />
            </aside>
          </>
        )}

        {/* Layout A: Resizable Context Inspector */}
        {showStudioInspector && (
          <>
            <DragSplitter
              orientation="vertical"
              direction={-1}
              value={prefs.studioRightWidth}
              min={PREF_BOUNDS.studioRightWidth.min}
              max={PREF_BOUNDS.studioRightWidth.max}
              step={PREF_BOUNDS.studioRightWidth.step}
              label="Resize Studio Inspector"
              onChange={(next) => updatePref("studioRightWidth", next)}
              className="hidden lg:flex"
            />
            <aside
              style={{ width: prefs.studioRightWidth }}
              className="x1t-intro-4 hidden shrink-0 flex-col bg-[var(--panel)] lg:flex"
            >
              <div className="flex shrink-0 items-center justify-between border-b border-[var(--border)] px-3.5 py-2.5">
                <span className="x1t-t-sm font-semibold text-[var(--text)]">Inspector</span>
                <span className="x1t-t-xs text-[var(--muted)]">{currentMeta.keyHint}</span>
              </div>
              <div className="x1t-scroll flex-1 space-y-4 overflow-y-auto p-3.5">
                <div className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3">
                  <div className="x1t-t-xs font-semibold text-[var(--text)]">
                    {currentMeta.label}
                  </div>
                  <p className="x1t-t-xs mt-1 text-[var(--text2)]">{currentMeta.subtitle}</p>
                </div>

                <div className="space-y-2">
                  <div className="x1t-t-xs font-medium text-[var(--muted)]">Quick Actions</div>
                  <button
                    type="button"
                    onClick={() => void batchQueue.pickAndEnqueue()}
                    className="x1t-t-surface x1t-press x1t-cta x1t-t-xs flex min-h-[var(--x1t-ctrl-h)] w-full items-center justify-center gap-1.5 rounded-[9px] bg-[#C8283F] font-semibold text-white hover:bg-[#E5384F]"
                  >
                    <Plus className="h-3.5 w-3.5" />
                    <span>Add Blur Job</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => void batchQueue.pickAndEnqueueTool({ kind: "smooth_frame" })}
                    className="x1t-t-surface x1t-press x1t-t-xs flex min-h-[var(--x1t-ctrl-h)] w-full items-center justify-center gap-1.5 rounded-[9px] border border-[var(--border)] bg-[var(--raised)] font-medium text-[var(--text)] hover:border-[var(--border-strong)]"
                  >
                    <Sparkles className="h-3.5 w-3.5 text-[#E5384F]" />
                    <span>Add Smooth Frame Job</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setQueueDrawerOpen((prev) => !prev)}
                    className="x1t-t-surface x1t-press x1t-t-xs flex min-h-[var(--x1t-ctrl-h)] w-full items-center justify-between rounded-[9px] border border-[var(--border)] bg-[var(--raised)] px-3 font-medium text-[var(--text2)] hover:text-[var(--text)]"
                  >
                    <span>Toggle Queue Drawer</span>
                    <kbd className="rounded-[4px] border border-[var(--border)] bg-[var(--panel)] px-1.5 py-0.5 text-[10px]">
                      Ctrl+J
                    </kbd>
                  </button>
                </div>

                <div className="space-y-2 border-t border-[var(--border)] pt-3">
                  <div className="x1t-t-xs font-medium text-[var(--muted)]">Hardware</div>
                  <div className="x1t-num rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3 text-[12px] text-[var(--text2)]">
                    <div className="flex justify-between">
                      <span>Status</span>
                      <span className="text-[var(--text)]">{formatGpuBadge(batchQueue.gpu)}</span>
                    </div>
                    <div className="mt-1.5 flex justify-between">
                      <span>Download</span>
                      <span className="text-[var(--text)]">{speedText}</span>
                    </div>
                    <div className="mt-1.5 flex justify-between">
                      <span>Overlay</span>
                      <span className="text-[var(--text)]">{overlayActive ? "Running" : "Stopped"}</span>
                    </div>
                  </div>
                </div>
              </div>
              <div className="shrink-0 space-y-1.5 border-t border-[var(--border)] p-3">
                <button
                  type="button"
                  onClick={() => setUiSettingsOpen(true)}
                  className="x1t-t-surface x1t-press x1t-t-xs flex h-8 w-full items-center justify-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] font-medium text-[var(--text2)] hover:text-[var(--text)]"
                >
                  <SlidersHorizontal className="h-3.5 w-3.5" />
                  <span>UI Settings (Ctrl+,)</span>
                </button>
              </div>
            </aside>
          </>
        )}
      </div>

      {/* Resizable Slide-up Batch Queue Drawer (Layout A / B) */}
      {prefs.layout !== "dock" && queueDrawerOpen && (
        <div
          className="x1t-drawer-up fixed inset-x-0 z-40 flex flex-col px-3"
          style={{
            bottom: "var(--x1t-status-h)",
            height: prefs.drawerHeight,
          }}
          role="region"
          aria-label="Slide-up render queue drawer"
        >
          <DragSplitter
            orientation="horizontal"
            direction={-1}
            value={prefs.drawerHeight}
            min={PREF_BOUNDS.drawerHeight.min}
            max={PREF_BOUNDS.drawerHeight.max}
            step={PREF_BOUNDS.drawerHeight.step}
            label="Resize Render Queue Drawer"
            onChange={(next) => updatePref("drawerHeight", next)}
          />
          <div className="min-h-0 flex-1 overflow-hidden">
            <BatchQueueDrawer
              mode="drawer"
              open={queueDrawerOpen}
              onClose={() => setQueueDrawerOpen(false)}
              jobs={batchQueue.jobs}
              gpu={batchQueue.gpu}
              activeProgress={batchQueue.activeProgress}
              onPickAndEnqueue={() => void batchQueue.pickAndEnqueue()}
              onPickAndEnqueueTool={(kind) => batchQueue.pickAndEnqueueTool(kind)}
              onCancel={(id) => void batchQueue.cancel(id)}
              onRetry={(id) => void batchQueue.retry(id)}
              onClearDone={() => void batchQueue.clearDone()}
            />
          </div>
        </div>
      )}

      {/* Bottom Real Telemetry Status Bar */}
      <footer
        style={{ height: "var(--x1t-status-h)" }}
        className="x1t-intro-5 z-40 flex shrink-0 items-center justify-between gap-3 border-t border-[var(--border)] bg-[var(--panel)] px-3.5 x1t-t-xs text-[var(--muted)]"
      >
        <div className="x1t-num flex min-w-0 items-center gap-2.5">
          <span className="inline-flex items-center gap-1 font-medium text-[#E5384F]">
            <ArrowDown className="h-3 w-3" />
            {speedText}
          </span>
          <span aria-hidden="true">·</span>
          <span className="truncate">
            {telemetry.activeCount} active · {telemetry.queuedCount} queued
          </span>
        </div>

        <div className="x1t-num flex shrink-0 items-center gap-2">
          {prefs.layout !== "dock" && (
            <button
              type="button"
              onClick={() => setQueueDrawerOpen((prev) => !prev)}
              className={`inline-flex h-6 items-center gap-1.5 rounded-[6px] border px-2 text-[11px] font-medium ${
                queueDrawerOpen
                  ? "border-[#E5384F]/40 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                  : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:text-[var(--text)]"
              }`}
            >
              <Layers className="h-3 w-3 text-[#E5384F]" />
              <span>Render {activeRenderCount}</span>
              <span className="hidden text-[var(--muted)] sm:inline">Ctrl+J</span>
            </button>
          )}

          <span className="inline-flex items-center gap-1 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[11px] text-[var(--text2)]">
            <Cpu className="h-3 w-3 text-[#E5384F]" />
            <span>{formatGpuBadge(batchQueue.gpu)}</span>
          </span>

          <span className="hidden md:inline">v{APP_VERSION}</span>
          <span className="hidden md:inline">Overlay {overlayActive ? "On" : "Off"}</span>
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
            <span className="hidden sm:inline">
              {telemetry.bridgeOnline ? "Bridge OK" : "Bridge Offline"}
            </span>
          </span>
        </div>
      </footer>

      <ShellCommandPalette
        open={cmdOpen}
        onClose={() => setCmdOpen(false)}
        onSelectTab={selectTab}
        onSelectDlView={selectDlView}
        onSelectLayout={(layout) => updatePref("layout", layout)}
        onAddUrl={handleAddUrl}
        onPickVideos={() => void batchQueue.pickAndEnqueue()}
        onOpenUiSettings={() => setUiSettingsOpen(true)}
        onOpenHubSettings={() => setHubSettingsOpen(true)}
        onReplayStartup={replayStartup}
        onToggleQueueDrawer={() => {
          if (prefs.layout === "dock") {
            showToast("Batch Queue dock is always open in Layout C");
          } else {
            setQueueDrawerOpen((prev) => !prev);
          }
        }}
        onToggleLang={toggleLang}
        lang={lang}
      />

      <ShellSettingsDrawer
        open={uiSettingsOpen}
        prefs={prefs}
        onUpdatePref={updatePref}
        onReplayStartup={replayStartup}
        onResetPanels={resetPanelSizes}
        onResetAll={resetAllPrefs}
        onOpenHubSettings={() => setHubSettingsOpen(true)}
        onClose={() => setUiSettingsOpen(false)}
      />

      {toast && (
        <div
          role="status"
          aria-live="polite"
          className="x1t-modal-in x1t-t-xs fixed bottom-12 left-1/2 z-[80] -translate-x-1/2 rounded-[10px] border border-[var(--border-strong)] bg-[var(--raised)] px-3.5 py-2 font-medium text-[var(--text)]"
        >
          {toast}
        </div>
      )}
    </div>
  );
}
