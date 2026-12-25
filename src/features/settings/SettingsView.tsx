"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  Activity,
  Check,
  Copy,
  Download,
  ExternalLink,
  Gauge,
  RefreshCw,
  SlidersHorizontal,
  Sparkles,
  Wrench,
  X,
} from "lucide-react";
import {
  APPEARANCE_CHANGE_EVENT,
  normalizeHex,
  readAppearance,
  saveAppearance,
  type AccentColor,
  type AppearanceSettings,
  type Density,
  type FontScale,
  type ThemeMode,
  type UiScale,
} from "@/features/downloader/appearance";
import { getYtDlpStatus, updateYtDlp, type YtDlpStatus } from "@/features/downloader/api";
import {
  getClipFixSettings,
  getDiagnosticsMarkdown,
  getHardwareDiagnostics,
  pickGifskiBinary,
  refreshHardwareDiagnostics,
  setClipFixSettings,
  type HardwareProfile,
} from "@/features/clip-fix/types";
import {
  AUTO_QUEUE_CHANGE_EVENT,
  AUTO_QUEUE_PLATFORMS,
  readAutoQueueConfig,
  saveAutoQueueConfig,
  type AutoQueueConfig,
} from "@/features/hub/autoQueue";
import type { HandoffTarget } from "@/features/hub/handoff";
import { setLang } from "@/features/system/lang";
import { useAppPrefs } from "@/features/system/useAppPrefs";
import type { useAppUpdate } from "@/features/update/useAppUpdate";
import { invoke } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";
import appPkg from "../../../package.json";

const APP_VERSION = appPkg.version;

type SectionId = "general" | "updates" | "tools";

const ACCENT_PRESETS: Array<{ value: AccentColor; label: string; hex: string }> = [
  { value: "prism", label: "Prism", hex: "#6366f1" },
  { value: "crimson", label: "Crimson", hex: "#c8283f" },
  { value: "violet", label: "Violet", hex: "#7c3aed" },
  { value: "cyan", label: "Cyan", hex: "#0e7490" },
  { value: "emerald", label: "Emerald", hex: "#047857" },
  { value: "amber", label: "Amber", hex: "#b45309" },
];

const SCALE_OPTIONS: UiScale[] = ["100", "115", "125", "150"];
const FONT_OPTIONS: FontScale[] = ["90", "100", "110", "125", "140", "150"];

const COPY = {
  en: {
    title: "Hub Settings",
    subtitle: "Window behavior, appearance, updates, and tool configuration",
    close: "Close settings",
    sections: {
      general: "General & Window",
      updates: "Updates & Diagnostics",
      tools: "Tool Settings",
    },
    general: {
      language: "Language",
      languageSub: "Interface language across Hub tabs and messages",
      theme: "Theme",
      themeSub: "Dark, light, or follow Windows",
      themeDark: "Dark",
      themeLight: "Light",
      themeSystem: "System",
      accent: "Accent color",
      accentSub: "Buttons, focus rings, and active highlights",
      customHex: "Custom hex",
      reset: "Preset",
      uiScale: "UI scale",
      uiScaleSub: "115% fits 1080p displays well",
      textSize: "Text size",
      textSizeSub: "Scales typography without shifting layout",
      compact: "Compact queue & history rows",
      compactSub: "Show more items at once",
      reduceEffects: "Reduce glass blur & motion",
      reduceEffectsSub: "Lower GPU usage while gaming or recording",
      windowSection: "Window & Startup",
      closeToTray: "Minimize to tray on close",
      closeToTraySub: "Keep X1T Hub running in the notification area",
      startWithWindows: "Launch on Windows startup",
      startWithWindowsSub: "Start minimized when you sign in to Windows",
      alwaysOnTop: "Always on top",
      alwaysOnTopSub: "Keep X1T Hub above other windows",
      startMinimized: "Start minimized on launch",
      startMinimizedSub: "Open straight to tray on the next launch",
      desktopOnly: "Window preferences require the desktop app.",
    },
    updates: {
      appVersion: "Installed version",
      channel: "Release channel",
      channelValue: "Stable",
      checkBtn: "Check for updates",
      checkingBtn: "Checking…",
      upToDate: "You are on the latest release",
      availablePrefix: "Update available:",
      installBtn: "Update & Restart",
      downloading: "Downloading update",
      installing: "Installing & restarting",
      openReleases: "Open Releases",
      diagnosticsTitle: "Diagnostics",
      diagnosticsSub: "Copy local state and tool versions as JSON (zero telemetry)",
      copyBtn: "Copy Diagnostics",
      copiedBtn: "Copied JSON",
      copyFailed: "Could not access clipboard.",
    },
    tools: {
      downloaderTitle: "Downloader & yt-dlp",
      openTool: "Open tab",
      ytDlpLabel: "Extractor engine (yt-dlp)",
      ytDlpMissing: "yt-dlp.exe not installed yet",
      ytDlpOffline: "Engine unreachable (open Downloader to connect)",
      ytDlpChecking: "Checking version…",
      ytDlpDownloading: "Downloading yt-dlp.exe",
      checkLatest: "Check latest",
      checkingLatest: "Checking…",
      updateYtDlp: "Update yt-dlp",
      installYtDlp: "Install yt-dlp",
      updatingYtDlp: "Updating…",
      latestReachError: "Could not reach GitHub for latest yt-dlp release.",
      latestNew: "New yt-dlp available:",
      latestCurrent: "yt-dlp is up to date",
      autoQueueTitle: "Auto-queue completed videos to FPS Patcher",
      autoQueueSub: "Automatically queue finished .mp4 / .mov downloads without switching tabs",
      autoQueuePlatforms: "Platform filter",
      autoQueueAll: "All",
      autoQueueFolder: "Folder filter (optional)",
      autoQueueFolderHint: "e.g. Downloads\\TikTok",
      fpsTitle: "FPS Patcher",
      fpsSub: "Explorer integration and container defaults",
      explorerMenu: "Explorer right-click Quick Patch",
      explorerMenuSub: "Add X1T Quick Patch to Windows Explorer video context menu",
      overlayTitle: "Performance Overlay",
      overlayRunning: "Overlay is running",
      overlayStopped: "Overlay is stopped",
    },
  },
  th: {
    title: "ตั้งค่า X1T Hub",
    subtitle: "จัดการหน้าต่าง ธีม อัปเดต และการตั้งค่าเครื่องมือทั้งหมดในที่เดียว",
    close: "ปิดหน้าต่างตั้งค่า",
    sections: {
      general: "ทั่วไปและหน้าต่าง",
      updates: "อัปเดตและวินิจฉัย",
      tools: "ตั้งค่าเครื่องมือ",
    },
    general: {
      language: "ภาษา",
      languageSub: "ภาษาที่ใช้แสดงผลทุกแท็บใน X1T Hub",
      theme: "ธีมสี",
      themeSub: "โหมดมืด โหมดสว่าง หรือตามระบบ Windows",
      themeDark: "มืด",
      themeLight: "สว่าง",
      themeSystem: "ตามระบบ",
      accent: "สีหลัก",
      accentSub: "ปุ่ม เส้นโฟกัส และแถบสถานะ",
      customHex: "กำหนดรหัสสีเอง",
      reset: "ใช้ค่าตั้งต้น",
      uiScale: "ขนาดอินเทอร์เฟซ",
      uiScaleSub: "แนะนำ 115% สำหรับจอ 1080p",
      textSize: "ขนาดตัวอักษร",
      textSizeSub: "ขยายเฉพาะข้อความโดยไม่ดันกรอบ",
      compact: "โหมดแถวกระชับ",
      compactSub: "แสดงรายการคิวและประวัติได้มากขึ้น",
      reduceEffects: "ลดเอฟเฟกต์เบลอและแอนิเมชัน",
      reduceEffectsSub: "ลดภาระ GPU ขณะเล่นเกมหรืออัดหน้าจอ",
      windowSection: "หน้าต่างและการเปิดเครื่อง",
      closeToTray: "ย่อลงถาดระบบเมื่อกดปิด",
      closeToTraySub: "ให้ X1T Hub ทำงานต่อในแถบแจ้งเตือนมุมขวาล่าง",
      startWithWindows: "เปิดอัตโนมัติเมื่อเข้า Windows",
      startWithWindowsSub: "เริ่มทำงานแบบย่อหน้าต่างเมื่อเข้าสู่ระบบ",
      alwaysOnTop: "ปักหมุดให้อยู่ด้านบนเสมอ",
      alwaysOnTopSub: "แสดงหน้าต่าง X1T Hub ทับหน้าต่างอื่น",
      startMinimized: "เริ่มแบบย่อหน้าต่าง",
      startMinimizedSub: "เปิดลงถาดระบบทันทีในครั้งถัดไป",
      desktopOnly: "การตั้งค่าหน้าต่างใช้งานได้บนแอปเดสก์ท็อปเท่านั้น",
    },
    updates: {
      appVersion: "เวอร์ชันที่ติดตั้ง",
      channel: "ช่องทางอัปเดต",
      channelValue: "Stable",
      checkBtn: "ตรวจหาอัปเดต",
      checkingBtn: "กำลังตรวจสอบ…",
      upToDate: "ใช้งานเวอร์ชันล่าสุดอยู่แล้ว",
      availablePrefix: "พบเวอร์ชันใหม่:",
      installBtn: "อัปเดตและรีสตาร์ต",
      downloading: "กำลังดาวน์โหลดอัปเดต",
      installing: "กำลังติดตั้งและรีสตาร์ต",
      openReleases: "เปิดหน้าดาวน์โหลด",
      diagnosticsTitle: "ข้อมูลวินิจฉัย",
      diagnosticsSub: "คัดลอกสถานะและเวอร์ชันภายในเครื่องเป็น JSON (ไม่ส่งข้อมูลออก)",
      copyBtn: "คัดลอก Diagnostics",
      copiedBtn: "คัดลอก JSON แล้ว",
      copyFailed: "ไม่สามารถคัดลอกลงคลิปบอร์ดได้",
    },
    tools: {
      downloaderTitle: "Downloader และ yt-dlp",
      openTool: "เปิดแท็บ",
      ytDlpLabel: "ตัวดึงลิงก์ (yt-dlp)",
      ytDlpMissing: "ยังไม่ได้ติดตั้ง yt-dlp.exe",
      ytDlpOffline: "ยังเชื่อมต่อ engine ไม่ได้ (เปิดแท็บ Downloader เพื่อเชื่อมต่อ)",
      ytDlpChecking: "กำลังตรวจสอบเวอร์ชัน…",
      ytDlpDownloading: "กำลังดาวน์โหลด yt-dlp.exe",
      checkLatest: "เช็กเวอร์ชัน",
      checkingLatest: "กำลังเช็ก…",
      updateYtDlp: "อัปเดต yt-dlp",
      installYtDlp: "ติดตั้ง yt-dlp",
      updatingYtDlp: "กำลังอัปเดต…",
      latestReachError: "ไม่สามารถเช็กเวอร์ชันล่าสุดจาก GitHub ได้ในขณะนี้",
      latestNew: "พบเวอร์ชันใหม่:",
      latestCurrent: "yt-dlp เป็นเวอร์ชันล่าสุดแล้ว",
      autoQueueTitle: "ส่งวิดีโอที่โหลดเสร็จเข้าคิว FPS Patcher อัตโนมัติ",
      autoQueueSub: "เพิ่มไฟล์ .mp4 / .mov ที่โหลดเสร็จเข้าคิวเบื้องหลังโดยไม่สลับแท็บ",
      autoQueuePlatforms: "กรองตามแพลตฟอร์ม",
      autoQueueAll: "ทั้งหมด",
      autoQueueFolder: "กรองโฟลเดอร์ปลายทาง (ไม่บังคับ)",
      autoQueueFolderHint: "เช่น Downloads\\TikTok",
      fpsTitle: "FPS Patcher",
      fpsSub: "การเชื่อมเมนูคลิกขวา Explorer และสถานะ",
      explorerMenu: "เมนูคลิกขวา Quick Patch ใน Explorer",
      explorerMenuSub: "เพิ่ม X1T Quick Patch ในเมนูคลิกขวาของไฟล์วิดีโอ",
      overlayTitle: "Performance Overlay",
      overlayRunning: "กำลังทำงาน",
      overlayStopped: "หยุดทำงาน",
    },
  },
} as const;

export interface HubSettingsViewProps {
  open: boolean;
  lang: Lang;
  onClose: () => void;
  onNavigateTab: (target: HandoffTarget) => void;
  updater: ReturnType<typeof useAppUpdate>;
}

function ToggleSwitch({
  checked,
  disabled,
  ariaLabel,
  onChange,
}: {
  checked: boolean;
  disabled?: boolean;
  ariaLabel: string;
  onChange: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border transition-colors duration-150 ease-[cubic-bezier(0.2,0,0,1)] disabled:cursor-not-allowed disabled:opacity-50 ${
        checked
          ? "border-[var(--accent-dim-border)] bg-[var(--accent)]"
          : "border-[var(--border)] bg-[var(--bg)]"
      }`}
    >
      <span
        aria-hidden="true"
        className={`inline-block h-4 w-4 rounded-full bg-white shadow-sm transition-transform duration-150 ease-[cubic-bezier(0.2,0,0,1)] ${
          checked ? "translate-x-[22px]" : "translate-x-[3px]"
        }`}
      />
    </button>
  );
}

export function HubSettingsView({
  open,
  lang,
  onClose,
  onNavigateTab,
  updater,
}: HubSettingsViewProps) {
  const t = COPY[lang];
  const [section, setSection] = useState<SectionId>("general");
  const [appearance, setAppearance] = useState<AppearanceSettings>(readAppearance);
  const [accentDraft, setAccentDraft] = useState(() => readAppearance().customAccent ?? "");

  const {
    prefs,
    available: prefsAvailable,
    busy: prefsBusy,
    error: prefsError,
    setCloseToTray,
    setStartWithWindows,
    setAlwaysOnTop,
    setStartMinimized,
  } = useAppPrefs();

  const [ytDlpStatus, setYtDlpStatus] = useState<YtDlpStatus | null>(null);
  const [ytDlpReachFailed, setYtDlpReachFailed] = useState(false);
  const [ytDlpUpdating, setYtDlpUpdating] = useState(false);
  const [ytDlpCheckingLatest, setYtDlpCheckingLatest] = useState(false);
  const [ytDlpNote, setYtDlpNote] = useState<string>("");

  const [explorerMenuEnabled, setExplorerMenuEnabled] = useState(false);
  const [explorerMenuBusy, setExplorerMenuBusy] = useState(false);
  const [explorerMenuError, setExplorerMenuError] = useState<string | null>(null);
  const [overlayRunning, setOverlayRunning] = useState(false);

  const [diagCopied, setDiagCopied] = useState(false);
  const [diagError, setDiagError] = useState<string | null>(null);
  const diagTimerRef = useRef<number | null>(null);
  const [autoQueue, setAutoQueue] = useState<AutoQueueConfig>(readAutoQueueConfig);

  const [hwProfile, setHwProfile] = useState<HardwareProfile | null>(null);
  const [hwBusy, setHwBusy] = useState(false);
  const [hwMdCopied, setHwMdCopied] = useState(false);
  const [gifskiCustomPath, setGifskiCustomPath] = useState("");
  const [gifskiNote, setGifskiNote] = useState<string | null>(null);

  useEffect(() => {
    return () => {
      if (diagTimerRef.current !== null) {
        window.clearTimeout(diagTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    const sync = (event: Event) => {
      const detail = (event as CustomEvent<AppearanceSettings>).detail;
      if (detail) {
        setAppearance(detail);
        setAccentDraft(detail.customAccent ?? "");
      } else {
        const next = readAppearance();
        setAppearance(next);
        setAccentDraft(next.customAccent ?? "");
      }
    };
    window.addEventListener(APPEARANCE_CHANGE_EVENT, sync);
    const syncAutoQueue = (event: Event) => {
      const detail = (event as CustomEvent<AutoQueueConfig>).detail;
      setAutoQueue(detail ?? readAutoQueueConfig());
    };
    window.addEventListener(AUTO_QUEUE_CHANGE_EVENT, syncAutoQueue);
    return () => {
      window.removeEventListener(APPEARANCE_CHANGE_EVENT, sync);
      window.removeEventListener(AUTO_QUEUE_CHANGE_EVENT, syncAutoQueue);
    };
  }, []);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  useEffect(() => {
    if (!open || section !== "tools") return;
    let active = true;

    invoke<boolean>("fps_explorer_menu_status")
      .then((enabled) => {
        if (active) setExplorerMenuEnabled(Boolean(enabled));
      })
      .catch(() => {});

    invoke<boolean>("overlay_running")
      .then((running) => {
        if (active) setOverlayRunning(Boolean(running));
      })
      .catch(() => {});

    const refreshYtDlp = () => {
      getYtDlpStatus()
        .then((status) => {
          if (!active) return;
          setYtDlpStatus(status);
          setYtDlpReachFailed(false);
        })
        .catch(() => {
          if (active) setYtDlpReachFailed(true);
        });
    };

    refreshYtDlp();
    const shouldPoll = ytDlpUpdating || Boolean(ytDlpStatus?.updating);
    const timer = shouldPoll ? window.setInterval(refreshYtDlp, 500) : null;

    return () => {
      active = false;
      if (timer !== null) window.clearInterval(timer);
    };
  }, [open, section, ytDlpUpdating, ytDlpStatus?.updating]);

  useEffect(() => {
    if (!open || section !== "updates") return;
    let active = true;
    getHardwareDiagnostics()
      .then((profile) => {
        if (active) setHwProfile(profile);
      })
      .catch(() => {});
    getClipFixSettings()
      .then((cfg) => {
        if (active) setGifskiCustomPath(cfg.customGifskiPath ?? "");
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [open, section]);

  const handleRefreshHw = async () => {
    setHwBusy(true);
    setDiagError(null);
    try {
      const profile = await refreshHardwareDiagnostics();
      setHwProfile(profile);
    } catch (err) {
      setDiagError(err instanceof Error ? err.message : String(err));
    } finally {
      setHwBusy(false);
    }
  };

  const handleCopyHwMarkdown = async () => {
    setDiagError(null);
    try {
      const md = await getDiagnosticsMarkdown(false);
      await navigator.clipboard.writeText(md);
      setHwMdCopied(true);
      window.setTimeout(() => setHwMdCopied(false), 2200);
    } catch (err) {
      setDiagError(err instanceof Error ? err.message : t.updates.copyFailed);
    }
  };

  const handleSaveGifskiPath = async (nextPath: string | null) => {
    setGifskiNote(null);
    try {
      const saved = await setClipFixSettings({ customGifskiPath: nextPath });
      setGifskiCustomPath(saved.customGifskiPath ?? "");
      const refreshed = await refreshHardwareDiagnostics();
      setHwProfile(refreshed);
      setGifskiNote(
        refreshed.gifski_path
          ? lang === "th"
            ? "ตรวจพบ gifski พร้อมใช้งานแล้ว"
            : "gifski detected and ready."
          : nextPath
            ? lang === "th"
              ? "ไม่สามารถรัน gifski จาก path ที่ระบุได้"
              : "Could not execute gifski at specified path."
            : lang === "th"
              ? "ล้างค่า path ของ gifski แล้ว"
              : "Cleared custom gifski path."
      );
    } catch (err) {
      setGifskiNote(err instanceof Error ? err.message : String(err));
    }
  };

  const updateAppearance = useCallback((patch: Partial<AppearanceSettings>) => {
    setAppearance((prev) => saveAppearance({ ...prev, ...patch }));
  }, []);

  const updateAutoQueue = useCallback((patch: Partial<AutoQueueConfig>) => {
    setAutoQueue((prev) => saveAutoQueueConfig({ ...prev, ...patch }));
  }, []);

  const toggleAutoQueuePlatform = useCallback(
    (platform: string) => {
      setAutoQueue((prev) => {
        const exists = prev.platforms.includes(platform);
        const nextPlatforms = exists
          ? prev.platforms.filter((item) => item !== platform)
          : [...prev.platforms, platform];
        return saveAutoQueueConfig({ ...prev, platforms: nextPlatforms });
      });
    },
    []
  );

  const handleCheckLatestYtDlp = async () => {
    setYtDlpCheckingLatest(true);
    setYtDlpNote("");
    try {
      const fresh = await getYtDlpStatus(true);
      setYtDlpStatus(fresh);
      setYtDlpReachFailed(false);
      if (!fresh.latest_version) {
        setYtDlpNote(t.tools.latestReachError);
      } else if (fresh.update_available) {
        setYtDlpNote(`${t.tools.latestNew} ${fresh.latest_version}`);
      } else {
        setYtDlpNote(`${t.tools.latestCurrent} (${fresh.version || fresh.latest_version})`);
      }
    } catch (error) {
      setYtDlpReachFailed(true);
      setYtDlpNote(error instanceof Error ? error.message : t.tools.ytDlpOffline);
    } finally {
      setYtDlpCheckingLatest(false);
    }
  };

  const handleUpdateYtDlp = async () => {
    if (ytDlpUpdating) return;
    setYtDlpUpdating(true);
    setYtDlpNote("");
    try {
      const res = await updateYtDlp();
      const fresh = await getYtDlpStatus().catch(() => null);
      if (fresh) {
        setYtDlpStatus({
          ...fresh,
          installed: true,
          version: fresh.version || res.version,
          latest_version: fresh.latest_version || res.version,
          update_available: false,
          updating: false,
          progress_pct: 100,
          last_error: null,
        });
      }
      setYtDlpReachFailed(false);
      setYtDlpNote(
        lang === "th"
          ? `อัปเดต yt-dlp เป็น ${res.version} แล้ว`
          : `Updated yt-dlp to ${res.version}.`
      );
    } catch (error) {
      setYtDlpNote(
        error instanceof Error
          ? error.message
          : lang === "th"
            ? "อัปเดต yt-dlp ไม่สำเร็จ"
            : "yt-dlp update failed"
      );
    } finally {
      setYtDlpUpdating(false);
    }
  };

  const handleToggleExplorerMenu = async (next: boolean) => {
    setExplorerMenuBusy(true);
    setExplorerMenuError(null);
    try {
      const saved = await invoke<boolean>("fps_explorer_menu_set", { enabled: next });
      setExplorerMenuEnabled(Boolean(saved));
    } catch (error) {
      setExplorerMenuError(error instanceof Error ? error.message : String(error));
    } finally {
      setExplorerMenuBusy(false);
    }
  };

  const handleCopyDiagnostics = async () => {
    setDiagError(null);
    try {
      const [ytDlp, overlayState, explorerState] = await Promise.all([
        getYtDlpStatus().catch(() => null),
        invoke<boolean>("overlay_running").catch(() => false),
        invoke<boolean>("fps_explorer_menu_status").catch(() => false),
      ]);
      const snapshot = {
        appVersion: APP_VERSION,
        lang,
        appearance,
        windowPrefs: prefsAvailable ? prefs : null,
        ytDlp: ytDlp
          ? {
              installed: ytDlp.installed,
              version: ytDlp.version,
              latest_version: ytDlp.latest_version ?? null,
              source: ytDlp.source,
            }
          : null,
        overlayRunning: Boolean(overlayState),
        explorerQuickPatch: Boolean(explorerState),
        userAgent: typeof navigator !== "undefined" ? navigator.userAgent : null,
        capturedAt: new Date().toISOString(),
      };
      await navigator.clipboard.writeText(JSON.stringify(snapshot, null, 2));
      setDiagCopied(true);
      if (diagTimerRef.current !== null) window.clearTimeout(diagTimerRef.current);
      diagTimerRef.current = window.setTimeout(() => {
        setDiagCopied(false);
        diagTimerRef.current = null;
      }, 2500);
    } catch {
      setDiagError(t.updates.copyFailed);
    }
  };

  if (!open) return null;

  const activeUpdate = updater.update ?? updater.latestCheck;
  const updatePct =
    updater.progress && updater.progress.total && updater.progress.total > 0
      ? Math.min(100, Math.round((updater.progress.downloaded / updater.progress.total) * 100))
      : null;

  const isYtDlpUpdating = ytDlpUpdating || Boolean(ytDlpStatus?.updating);
  const ytDlpPct = ytDlpStatus?.progress_pct ?? (ytDlpUpdating ? 0 : null);
  const ytDlpSummary = ytDlpStatus
    ? isYtDlpUpdating
      ? `${t.tools.ytDlpDownloading}${ytDlpPct != null ? ` (${ytDlpPct}%)` : "…"}`
      : ytDlpStatus.installed
        ? `yt-dlp ${ytDlpStatus.version || ""}${
            ytDlpStatus.latest_version && ytDlpStatus.latest_version !== ytDlpStatus.version
              ? ` -> ${ytDlpStatus.latest_version}`
              : ""
          }${ytDlpStatus.path ? ` · ${ytDlpStatus.path}` : ""}`
        : ytDlpStatus.last_error || t.tools.ytDlpMissing
    : ytDlpReachFailed
      ? t.tools.ytDlpOffline
      : t.tools.ytDlpChecking;

  const sections: Array<{ id: SectionId; label: string; Icon: typeof SlidersHorizontal }> = [
    { id: "general", label: t.sections.general, Icon: SlidersHorizontal },
    { id: "updates", label: t.sections.updates, Icon: Sparkles },
    { id: "tools", label: t.sections.tools, Icon: Wrench },
  ];

  return (
    <div
      className="fixed inset-0 z-40 flex justify-end bg-black/60 backdrop-blur-[2px]"
      onClick={onClose}
      role="dialog"
      aria-modal="true"
      aria-label={t.title}
    >
      <div
        className="x1t-drawer-in flex h-full w-full max-w-[780px] xl:max-w-[880px] 2xl:max-w-[960px] flex-col border-l border-[var(--border)] bg-[var(--surface)] shadow-[-16px_0_48px_rgba(0,0,0,0.45)]"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="flex shrink-0 items-center justify-between gap-4 border-b border-[var(--border)] px-5 py-4">
          <div className="min-w-0">
            <h2 className="text-base font-semibold tracking-tight text-[var(--text)]">
              {t.title}
            </h2>
            <p className="mt-0.5 truncate text-xs text-[var(--muted)]">{t.subtitle}</p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t.close}
            className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-[8px] border border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] transition-[border-color,color,transform] duration-150 ease-[cubic-bezier(0.2,0,0,1)] hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.97]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex min-h-0 flex-1 flex-col sm:flex-row">
          <nav
            className="flex shrink-0 gap-1 overflow-x-auto border-b border-[var(--border)] bg-[var(--bg)]/50 p-2.5 sm:w-[210px] sm:flex-col sm:border-b-0 sm:border-r"
            aria-label="Hub settings sections"
          >
            {sections.map(({ id, label, Icon }) => {
              const selected = section === id;
              return (
                <button
                  key={id}
                  type="button"
                  onClick={() => setSection(id)}
                  aria-current={selected ? "page" : undefined}
                  className={`inline-flex shrink-0 items-center gap-2 rounded-[8px] px-3 py-2 text-left text-xs font-medium transition-[background-color,color] duration-150 ease-[cubic-bezier(0.2,0,0,1)] ${
                    selected
                      ? "bg-[var(--raised)] text-[var(--text)] ring-1 ring-[var(--border)]"
                      : "text-[var(--muted)] hover:bg-[var(--raised)]/60 hover:text-[var(--text)]"
                  }`}
                >
                  <Icon className="h-3.5 w-3.5 shrink-0" />
                  <span className="truncate">{label}</span>
                </button>
              );
            })}
          </nav>

          <div className="min-h-0 flex-1 overflow-y-auto p-5">
            {section === "general" && (
              <div className="flex flex-col gap-4">
                <section className="rounded-[12px] border border-[var(--border)] bg-[var(--bg)]/55 p-4">
                  <div className="flex flex-col divide-y divide-[var(--border)]">
                    <div className="flex items-center justify-between gap-4 pb-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.language}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.languageSub}</div>
                      </div>
                      <div className="inline-flex rounded-[8px] border border-[var(--border)] bg-[var(--surface)] p-0.5">
                        {(["th", "en"] as const).map((code) => (
                          <button
                            key={code}
                            type="button"
                            onClick={() => setLang(code)}
                            aria-pressed={lang === code}
                            className={`rounded-[6px] px-3 py-1 text-xs font-medium transition-colors ${
                              lang === code
                                ? "bg-[var(--accent)] text-white"
                                : "text-[var(--muted)] hover:text-[var(--text)]"
                            }`}
                          >
                            {code === "th" ? "ไทย" : "English"}
                          </button>
                        ))}
                      </div>
                    </div>

                    <div className="flex items-center justify-between gap-4 py-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.theme}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.themeSub}</div>
                      </div>
                      <div className="inline-flex rounded-[8px] border border-[var(--border)] bg-[var(--surface)] p-0.5">
                        {(
                          [
                            { id: "dark", label: t.general.themeDark },
                            { id: "light", label: t.general.themeLight },
                            { id: "system", label: t.general.themeSystem },
                          ] as Array<{ id: ThemeMode; label: string }>
                        ).map((opt) => (
                          <button
                            key={opt.id}
                            type="button"
                            onClick={() => updateAppearance({ theme: opt.id })}
                            aria-pressed={appearance.theme === opt.id}
                            className={`rounded-[6px] px-2.5 py-1 text-xs font-medium transition-colors ${
                              appearance.theme === opt.id
                                ? "bg-[var(--raised)] text-[var(--text)] ring-1 ring-[var(--border)]"
                                : "text-[var(--muted)] hover:text-[var(--text)]"
                            }`}
                          >
                            {opt.label}
                          </button>
                        ))}
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-4 py-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.accent}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.accentSub}</div>
                      </div>
                      <div className="flex flex-wrap items-center gap-2">
                        {ACCENT_PRESETS.map((preset) => {
                          const pressed =
                            !appearance.customAccent && appearance.accent === preset.value;
                          return (
                            <button
                              key={preset.value}
                              type="button"
                              aria-label={preset.label}
                              aria-pressed={pressed}
                              title={preset.label}
                              onClick={() => {
                                setAccentDraft("");
                                updateAppearance({ accent: preset.value, customAccent: null });
                              }}
                              className="swatch"
                              style={{ backgroundColor: preset.hex }}
                            />
                          );
                        })}
                        <input
                          type="text"
                          value={accentDraft}
                          maxLength={7}
                          placeholder="#6366f1"
                          aria-label={t.general.customHex}
                          spellCheck={false}
                          onChange={(e) => {
                            const next = e.target.value;
                            setAccentDraft(next);
                            if (/^#?[0-9a-f]{6}$/i.test(next.trim())) {
                              const hex = normalizeHex(next);
                              if (hex) updateAppearance({ customAccent: hex });
                            }
                          }}
                          className="h-7 w-20 rounded-[6px] border border-[var(--border)] bg-[var(--surface)] px-2 text-xs tabular-nums text-[var(--text)]"
                        />
                        {appearance.customAccent && (
                          <button
                            type="button"
                            onClick={() => {
                              setAccentDraft("");
                              updateAppearance({ customAccent: null });
                            }}
                            className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-1 text-[0.6875rem] text-[var(--text2)] hover:text-[var(--text)]"
                          >
                            {t.general.reset}
                          </button>
                        )}
                      </div>
                    </div>

                    <div className="flex items-center justify-between gap-4 py-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.uiScale}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.uiScaleSub}</div>
                      </div>
                      <div className="inline-flex rounded-[8px] border border-[var(--border)] bg-[var(--surface)] p-0.5">
                        {SCALE_OPTIONS.map((scale) => (
                          <button
                            key={scale}
                            type="button"
                            onClick={() => updateAppearance({ scale })}
                            aria-pressed={appearance.scale === scale}
                            className={`rounded-[6px] px-2 py-1 text-xs tabular-nums font-medium transition-colors ${
                              appearance.scale === scale
                                ? "bg-[var(--raised)] text-[var(--text)] ring-1 ring-[var(--border)]"
                                : "text-[var(--muted)] hover:text-[var(--text)]"
                            }`}
                          >
                            {scale}%
                          </button>
                        ))}
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-3 py-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.textSize}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.textSizeSub}</div>
                      </div>
                      <div className="inline-flex flex-wrap rounded-[8px] border border-[var(--border)] bg-[var(--surface)] p-0.5">
                        {FONT_OPTIONS.map((fontScale) => (
                          <button
                            key={fontScale}
                            type="button"
                            onClick={() => updateAppearance({ fontScale })}
                            aria-pressed={appearance.fontScale === fontScale}
                            className={`rounded-[6px] px-2 py-1 text-xs tabular-nums font-medium transition-colors ${
                              appearance.fontScale === fontScale
                                ? "bg-[var(--raised)] text-[var(--text)] ring-1 ring-[var(--border)]"
                                : "text-[var(--muted)] hover:text-[var(--text)]"
                            }`}
                          >
                            {fontScale}%
                          </button>
                        ))}
                      </div>
                    </div>

                    <div className="flex items-center justify-between gap-4 py-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.compact}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.compactSub}</div>
                      </div>
                      <ToggleSwitch
                        checked={appearance.density === "compact"}
                        ariaLabel={t.general.compact}
                        onChange={(compact) =>
                          updateAppearance({ density: (compact ? "compact" : "comfortable") as Density })
                        }
                      />
                    </div>

                    <div className="flex items-center justify-between gap-4 pt-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.reduceEffects}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.reduceEffectsSub}</div>
                      </div>
                      <ToggleSwitch
                        checked={appearance.reduceEffects}
                        ariaLabel={t.general.reduceEffects}
                        onChange={(reduceEffects) => updateAppearance({ reduceEffects })}
                      />
                    </div>
                  </div>
                </section>

                <section className="rounded-[12px] border border-[var(--border)] bg-[var(--bg)]/55 p-4">
                  <h3 className="mb-2 text-xs font-semibold uppercase tracking-wider text-[var(--muted)]">
                    {t.general.windowSection}
                  </h3>
                  <div className="flex flex-col divide-y divide-[var(--border)]">
                    <div className="flex items-center justify-between gap-4 py-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.closeToTray}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.closeToTraySub}</div>
                      </div>
                      <ToggleSwitch
                        checked={prefs.close_to_tray}
                        disabled={!prefsAvailable || prefsBusy}
                        ariaLabel={t.general.closeToTray}
                        onChange={setCloseToTray}
                      />
                    </div>
                    <div className="flex items-center justify-between gap-4 py-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">
                          {t.general.startWithWindows}
                        </div>
                        <div className="text-xs text-[var(--muted)]">
                          {t.general.startWithWindowsSub}
                        </div>
                      </div>
                      <ToggleSwitch
                        checked={prefs.start_with_windows}
                        disabled={!prefsAvailable || prefsBusy}
                        ariaLabel={t.general.startWithWindows}
                        onChange={setStartWithWindows}
                      />
                    </div>
                    <div className="flex items-center justify-between gap-4 py-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.alwaysOnTop}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.alwaysOnTopSub}</div>
                      </div>
                      <ToggleSwitch
                        checked={prefs.always_on_top}
                        disabled={!prefsAvailable || prefsBusy}
                        ariaLabel={t.general.alwaysOnTop}
                        onChange={setAlwaysOnTop}
                      />
                    </div>
                    <div className="flex items-center justify-between gap-4 pt-3">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">{t.general.startMinimized}</div>
                        <div className="text-xs text-[var(--muted)]">{t.general.startMinimizedSub}</div>
                      </div>
                      <ToggleSwitch
                        checked={prefs.start_minimized}
                        disabled={!prefsAvailable || prefsBusy}
                        ariaLabel={t.general.startMinimized}
                        onChange={setStartMinimized}
                      />
                    </div>
                  </div>
                  {!prefsAvailable && !prefsError && (
                    <p className="mt-2 text-xs text-[var(--muted)]">{t.general.desktopOnly}</p>
                  )}
                  {prefsError && (
                    <p className="mt-2 text-xs text-[var(--danger)]" role="alert">
                      {prefsError}
                    </p>
                  )}
                </section>
              </div>
            )}

            {section === "updates" && (
              <div className="flex flex-col gap-4">
                <section className="rounded-[12px] border border-[var(--border)] bg-[var(--bg)]/55 p-4">
                  <div className="flex flex-col divide-y divide-[var(--border)]">
                    <div className="flex items-center justify-between gap-4 pb-3">
                      <div>
                        <div className="text-sm font-medium text-[var(--text)]">
                          {t.updates.appVersion}
                        </div>
                        <div className="text-xs text-[var(--muted)]">
                          {t.updates.channel}: {t.updates.channelValue}
                        </div>
                      </div>
                      <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2.5 py-1 text-xs font-semibold tabular-nums text-[var(--text)]">
                        v{APP_VERSION}
                      </span>
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-3 pt-3">
                      <div className="min-w-0 text-xs text-[var(--text2)]">
                        {activeUpdate ? (
                          activeUpdate.available ? (
                            <span className="font-medium text-[var(--accent-light)]">
                              {t.updates.availablePrefix} {activeUpdate.latest_version}
                            </span>
                          ) : (
                            <span>
                              {t.updates.upToDate} ({activeUpdate.current_version})
                            </span>
                          )
                        ) : (
                          <span>v{APP_VERSION}</span>
                        )}
                      </div>

                      <div className="flex flex-wrap items-center gap-2">
                        <button
                          type="button"
                          disabled={updater.checking || updater.installing}
                          onClick={() => void updater.checkNow()}
                          className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs font-medium text-[var(--text)] transition hover:border-[var(--muted)] active:scale-[0.98] disabled:opacity-55"
                        >
                          <RefreshCw
                            className={`h-3.5 w-3.5 ${updater.checking ? "animate-spin" : ""}`}
                          />
                          {updater.checking ? t.updates.checkingBtn : t.updates.checkBtn}
                        </button>

                        {updater.update?.available && updater.update.can_install && (
                          <button
                            type="button"
                            disabled={updater.installing}
                            onClick={() => void updater.installUpdate()}
                            className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--accent-dim-border)] bg-[var(--accent)] px-3 text-xs font-semibold text-white transition hover:bg-[var(--accent-hover)] active:scale-[0.98] disabled:opacity-60"
                          >
                            <Download className="h-3.5 w-3.5" />
                            {updater.installing
                              ? updater.progress?.stage === "installing"
                                ? t.updates.installing
                                : t.updates.downloading
                              : t.updates.installBtn}
                          </button>
                        )}

                        {updater.update?.available && updater.update.fallback_url && (
                          <button
                            type="button"
                            onClick={() => {
                              void invoke("open_update_page", {
                                url: updater.update?.fallback_url,
                              }).catch(() => {});
                            }}
                            className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--surface)] px-2.5 text-xs text-[var(--text2)] hover:text-[var(--text)]"
                          >
                            <ExternalLink className="h-3.5 w-3.5" />
                            {t.updates.openReleases}
                          </button>
                        )}
                      </div>
                    </div>
                  </div>

                  {updater.installing && (
                    <div className="mt-3 flex items-center gap-2.5">
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--surface)]">
                        <div
                          className="h-full rounded-full bg-[var(--accent-light)] transition-[width] duration-150 ease-out"
                          style={{ width: `${updatePct ?? 25}%` }}
                        />
                      </div>
                      <span className="w-10 text-right text-xs tabular-nums text-[var(--text2)]">
                        {updatePct !== null ? `${updatePct}%` : "…"}
                      </span>
                    </div>
                  )}

                  {(updater.checkError || updater.installError) && (
                    <p className="mt-2.5 text-xs text-[var(--danger)]" role="alert">
                      {updater.installError || updater.checkError}
                    </p>
                  )}
                </section>

                <section className="rounded-[12px] border border-[var(--border)] bg-[var(--bg)]/55 p-4">
                  <div className="flex flex-wrap items-center justify-between gap-4">
                    <div className="min-w-0">
                      <div className="text-sm font-medium text-[var(--text)]">
                        {t.updates.diagnosticsTitle}
                      </div>
                      <div className="text-xs text-[var(--muted)]">{t.updates.diagnosticsSub}</div>
                    </div>
                    <button
                      type="button"
                      onClick={() => void handleCopyDiagnostics()}
                      className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs font-medium text-[var(--text)] transition hover:border-[var(--muted)] active:scale-[0.98]"
                    >
                      {diagCopied ? (
                        <Check className="h-3.5 w-3.5 text-[var(--success)]" />
                      ) : (
                        <Copy className="h-3.5 w-3.5" />
                      )}
                      {diagCopied ? t.updates.copiedBtn : t.updates.copyBtn}
                    </button>
                  </div>
                  {diagError && (
                    <p className="mt-2 text-xs text-[var(--danger)]" role="alert">
                      {diagError}
                    </p>
                  )}
                </section>

                <section className="rounded-[12px] border border-[var(--border)] bg-[var(--bg)]/55 p-4 space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="text-sm font-medium text-[var(--text)]">
                        {lang === "th"
                          ? "Hardware & FFmpeg Diagnostics"
                          : "Hardware & FFmpeg Diagnostics"}
                      </div>
                      <div className="text-xs text-[var(--muted)]">
                        {lang === "th"
                          ? "ข้อมูล GPU/FFmpeg แบบปลอดภัย (ไม่ใส่ชื่อผู้ใช้หรือ file path) สำหรับคัดลอกลง GitHub Issues"
                          : "Privacy-safe Markdown report (no usernames or paths) for GitHub Issues."}
                      </div>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-2">
                      <button
                        type="button"
                        disabled={hwBusy}
                        onClick={() => void handleRefreshHw()}
                        className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs font-medium text-[var(--text)] hover:border-[var(--muted)] disabled:opacity-55"
                      >
                        <RefreshCw className={`h-3.5 w-3.5 ${hwBusy ? "animate-spin" : ""}`} />
                        <span>{lang === "th" ? "สแกนใหม่" : "Refresh Probe"}</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleCopyHwMarkdown()}
                        className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[#ee455c]/45 bg-[#ee455c]/15 px-3 text-xs font-medium text-[#ff6b7e] hover:border-[#ee455c]"
                      >
                        {hwMdCopied ? (
                          <Check className="h-3.5 w-3.5 text-emerald-300" />
                        ) : (
                          <Copy className="h-3.5 w-3.5" />
                        )}
                        <span>
                          {hwMdCopied
                            ? lang === "th"
                              ? "คัดลอก Markdown แล้ว"
                              : "Copied Markdown"
                            : lang === "th"
                              ? "Copy Markdown Report"
                              : "Copy Markdown Report"}
                        </span>
                      </button>
                    </div>
                  </div>

                  {hwProfile && (
                    <div className="x1t-num grid grid-cols-1 gap-2 rounded-[9px] border border-[var(--border)] bg-[var(--surface)]/70 p-3 text-[11.5px] sm:grid-cols-2">
                      <div>
                        <span className="text-[var(--muted)]">OS: </span>
                        <span className="text-[var(--text)]">{hwProfile.os_version}</span>
                      </div>
                      <div>
                        <span className="text-[var(--muted)]">RAM: </span>
                        <span className="text-[var(--text)]">{hwProfile.total_ram_mb} MB</span>
                      </div>
                      <div className="sm:col-span-2">
                        <span className="text-[var(--muted)]">CPU: </span>
                        <span className="text-[var(--text)]">
                          {hwProfile.cpu_model} ({hwProfile.logical_cores} threads)
                        </span>
                      </div>
                      <div className="sm:col-span-2">
                        <span className="text-[var(--muted)]">GPU: </span>
                        <span className="text-[var(--text)]">
                          {hwProfile.gpus.length > 0
                            ? hwProfile.gpus
                                .map(
                                  (g) =>
                                    `${g.name} (${g.vendor}${
                                      g.vram_total_mb ? `, ${g.vram_total_mb} MB` : ""
                                    })`
                                )
                                .join(" · ")
                            : "None detected"}
                        </span>
                      </div>
                      <div>
                        <span className="text-[var(--muted)]">FFmpeg: </span>
                        <span className="text-[var(--text)]">
                          {hwProfile.ffmpeg.version ?? "Missing"}
                        </span>
                      </div>
                      <div>
                        <span className="text-[var(--muted)]">Caps: </span>
                        <span className="text-[var(--text2)]">
                          libplacebo:{hwProfile.ffmpeg.filters.libplacebo ? "Y" : "N"} · zscale:
                          {hwProfile.ffmpeg.filters.zscale ? "Y" : "N"} · avif:
                          {hwProfile.ffmpeg.muxers.avif ? "Y" : "N"} · webp:
                          {hwProfile.ffmpeg.encoders.libwebp ? "Y" : "N"}
                        </span>
                      </div>
                    </div>
                  )}

                  <div className="space-y-1.5 border-t border-[var(--border)] pt-3">
                    <label
                      htmlFor="x1t-gifski-path"
                      className="block text-xs font-medium text-[var(--text)]"
                    >
                      {lang === "th"
                        ? "gifski.exe (ไม่บังคับ — ผู้ใช้เลือกไฟล์เอง)"
                        : "Optional gifski.exe Path (external binary)"}
                    </label>
                    <div className="flex flex-wrap items-center gap-2">
                      <input
                        id="x1t-gifski-path"
                        type="text"
                        value={gifskiCustomPath}
                        onChange={(e) => setGifskiCustomPath(e.target.value)}
                        placeholder={
                          lang === "th"
                            ? "เว้นว่างเพื่อค้นหาจาก PATH"
                            : "Leave blank to search PATH"
                        }
                        className="h-8 min-w-[200px] flex-1 rounded-[7px] border border-[var(--border)] bg-[var(--surface)] px-2.5 text-xs text-[var(--text)]"
                      />
                      <button
                        type="button"
                        onClick={() => {
                          void pickGifskiBinary().then((p) => {
                            if (p) void handleSaveGifskiPath(p);
                          });
                        }}
                        className="h-8 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs font-medium text-[var(--text)] hover:border-[var(--muted)]"
                      >
                        {lang === "th" ? "เลือกไฟล์" : "Browse"}
                      </button>
                      <button
                        type="button"
                        onClick={() =>
                          void handleSaveGifskiPath(gifskiCustomPath.trim() || null)
                        }
                        className="h-8 rounded-[7px] border border-[#ee455c]/45 bg-[#ee455c]/15 px-2.5 text-xs font-medium text-[#ff6b7e] hover:border-[#ee455c]"
                      >
                        {lang === "th" ? "บันทึก" : "Save"}
                      </button>
                    </div>
                    {gifskiNote && (
                      <p className="text-[11.5px] text-[var(--text2)]">{gifskiNote}</p>
                    )}
                  </div>
                </section>
              </div>
            )}

            {section === "tools" && (
              <div className="flex flex-col gap-4">
                <section className="rounded-[12px] border border-[var(--border)] bg-[var(--bg)]/55 p-4">
                  <div className="mb-3 flex items-center justify-between gap-3">
                    <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
                      <Download className="h-4 w-4 text-[var(--accent-light)]" />
                      {t.tools.downloaderTitle}
                    </div>
                    <button
                      type="button"
                      onClick={() => onNavigateTab("downloader")}
                      className="inline-flex h-7 items-center gap-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)] hover:border-[var(--muted)] hover:text-[var(--text)]"
                    >
                      {t.tools.openTool}
                    </button>
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--border)] pt-3">
                    <div className="min-w-0 flex-1">
                      <div className="text-sm font-medium text-[var(--text)]">
                        {t.tools.ytDlpLabel}
                      </div>
                      <div className="truncate text-xs tabular-nums text-[var(--muted)]">
                        {ytDlpSummary}
                      </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-2">
                      <button
                        type="button"
                        disabled={ytDlpCheckingLatest || isYtDlpUpdating}
                        onClick={() => void handleCheckLatestYtDlp()}
                        className="inline-flex h-8 items-center rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs font-medium text-[var(--text)] hover:border-[var(--muted)] disabled:opacity-55"
                      >
                        {ytDlpCheckingLatest ? t.tools.checkingLatest : t.tools.checkLatest}
                      </button>
                      <button
                        type="button"
                        disabled={isYtDlpUpdating}
                        onClick={() => void handleUpdateYtDlp()}
                        className="inline-flex h-8 items-center rounded-[8px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-3 text-xs font-medium text-[var(--accent-light)] hover:border-[var(--accent-light)] disabled:opacity-55"
                      >
                        {isYtDlpUpdating
                          ? ytDlpPct != null
                            ? `${t.tools.updatingYtDlp} (${ytDlpPct}%)`
                            : t.tools.updatingYtDlp
                          : ytDlpStatus?.installed
                            ? t.tools.updateYtDlp
                            : t.tools.installYtDlp}
                      </button>
                    </div>
                  </div>

                  {isYtDlpUpdating && (
                    <div className="mt-3 flex items-center gap-2.5">
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--surface)]">
                        <div
                          className="h-full rounded-full bg-[var(--accent-light)] transition-[width] duration-150 ease-out"
                          style={{ width: `${ytDlpPct != null ? Math.min(100, ytDlpPct) : 25}%` }}
                        />
                      </div>
                      <span className="w-10 text-right text-xs tabular-nums text-[var(--text2)]">
                        {ytDlpPct != null ? `${ytDlpPct}%` : "…"}
                      </span>
                    </div>
                  )}

                  {(ytDlpNote || ytDlpStatus?.last_error) && (
                    <p className="mt-2 text-xs text-[var(--text2)]" role="status">
                      {ytDlpNote || ytDlpStatus?.last_error}
                    </p>
                  )}

                  <div className="mt-4 flex flex-col gap-3 border-t border-[var(--border)] pt-3">
                    <div className="flex items-center justify-between gap-4">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[var(--text)]">
                          {t.tools.autoQueueTitle}
                        </div>
                        <div className="text-xs text-[var(--muted)]">{t.tools.autoQueueSub}</div>
                      </div>
                      <ToggleSwitch
                        checked={autoQueue.enabled}
                        ariaLabel={t.tools.autoQueueTitle}
                        onChange={(enabled) => updateAutoQueue({ enabled })}
                      />
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="text-xs text-[var(--muted)]">
                        {t.tools.autoQueuePlatforms}
                      </span>
                      <div className="flex flex-wrap items-center gap-1.5">
                        <button
                          type="button"
                          onClick={() => updateAutoQueue({ platforms: [] })}
                          aria-pressed={autoQueue.platforms.length === 0}
                          className={`rounded-full border px-2.5 py-0.5 text-[0.6875rem] font-medium transition-colors ${
                            autoQueue.platforms.length === 0
                              ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                              : "border-[var(--border)] bg-[var(--surface)] text-[var(--muted)] hover:text-[var(--text)]"
                          }`}
                        >
                          {t.tools.autoQueueAll}
                        </button>
                        {AUTO_QUEUE_PLATFORMS.map((platform) => {
                          const selected = autoQueue.platforms.includes(platform);
                          const label =
                            platform === "tiktok"
                              ? "TikTok"
                              : platform === "instagram"
                                ? "Instagram"
                                : platform === "youtube"
                                  ? "YouTube"
                                  : platform === "x"
                                    ? "X"
                                    : "Facebook";
                          return (
                            <button
                              key={platform}
                              type="button"
                              onClick={() => toggleAutoQueuePlatform(platform)}
                              aria-pressed={selected}
                              className={`rounded-full border px-2.5 py-0.5 text-[0.6875rem] font-medium transition-colors ${
                                selected
                                  ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                                  : "border-[var(--border)] bg-[var(--surface)] text-[var(--muted)] hover:text-[var(--text)]"
                              }`}
                            >
                              {label}
                            </button>
                          );
                        })}
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <label
                        htmlFor="x1t-autoqueue-folder"
                        className="text-xs text-[var(--muted)]"
                      >
                        {t.tools.autoQueueFolder}
                      </label>
                      <input
                        id="x1t-autoqueue-folder"
                        type="text"
                        value={autoQueue.folderFilter}
                        placeholder={t.tools.autoQueueFolderHint}
                        onChange={(event) =>
                          updateAutoQueue({ folderFilter: event.target.value })
                        }
                        className="h-7 w-52 rounded-[6px] border border-[var(--border)] bg-[var(--surface)] px-2.5 text-xs text-[var(--text)] placeholder:text-[var(--muted)]/70"
                      />
                    </div>
                  </div>
                </section>

                <section className="rounded-[12px] border border-[var(--border)] bg-[var(--bg)]/55 p-4">
                  <div className="mb-3 flex items-center justify-between gap-3">
                    <div>
                      <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
                        <Gauge className="h-4 w-4 text-[var(--accent-light)]" />
                        {t.tools.fpsTitle}
                      </div>
                      <p className="text-xs text-[var(--muted)]">{t.tools.fpsSub}</p>
                    </div>
                    <button
                      type="button"
                      onClick={() => onNavigateTab("fps")}
                      className="inline-flex h-7 items-center gap-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)] hover:border-[var(--muted)] hover:text-[var(--text)]"
                    >
                      {t.tools.openTool}
                    </button>
                  </div>

                  <div className="flex items-center justify-between gap-4 border-t border-[var(--border)] pt-3">
                    <div className="min-w-0">
                      <div className="text-sm font-medium text-[var(--text)]">
                        {t.tools.explorerMenu}
                      </div>
                      <div className="text-xs text-[var(--muted)]">{t.tools.explorerMenuSub}</div>
                    </div>
                    <ToggleSwitch
                      checked={explorerMenuEnabled}
                      disabled={explorerMenuBusy}
                      ariaLabel={t.tools.explorerMenu}
                      onChange={(next) => void handleToggleExplorerMenu(next)}
                    />
                  </div>
                  {explorerMenuError && (
                    <p className="mt-2 text-xs text-[var(--danger)]" role="alert">
                      {explorerMenuError}
                    </p>
                  )}
                </section>

                <section className="rounded-[12px] border border-[var(--border)] bg-[var(--bg)]/55 p-4">
                  <div className="flex items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
                        <Activity className="h-4 w-4 text-[var(--accent-light)]" />
                        {t.tools.overlayTitle}
                      </div>
                      <p className="mt-0.5 flex items-center gap-1.5 text-xs text-[var(--muted)]">
                        <span
                          className={`inline-block h-1.5 w-1.5 rounded-full ${
                            overlayRunning ? "bg-[var(--success)]" : "bg-[var(--muted)]"
                          }`}
                        />
                        {overlayRunning ? t.tools.overlayRunning : t.tools.overlayStopped}
                      </p>
                    </div>
                    <button
                      type="button"
                      onClick={() => onNavigateTab("overlay")}
                      className="inline-flex h-7 items-center gap-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)] hover:border-[var(--muted)] hover:text-[var(--text)]"
                    >
                      {t.tools.openTool}
                    </button>
                  </div>
                </section>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
