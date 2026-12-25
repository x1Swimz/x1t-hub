import type { HandoffTarget } from "@/features/hub/handoff";

export type ShellLayoutId = "dock" | "studio" | "bento";

export type MotionPreset = "off" | "standard" | "fluid" | "expressive";

export type UiDensity = "compact" | "comfortable" | "spacious";

export type BentoContainerWidth = "standard" | "wide" | "full";

export type ShellModuleGroup = "Acquire" | "Video" | "System";

export interface X1tUiPrefs {
  layout: ShellLayoutId;
  leftRailCollapsed: boolean;
  motionPreset: MotionPreset;
  startupAnimEnabled: boolean;
  motionSpeed: number;
  fontScale: number;
  density: UiDensity;
  leftRailWidth: number;
  bentoContainerWidth: BentoContainerWidth;
  bentoPresetCols: 2 | 3;
}

export const X1T_UI_PREFS_STORAGE_KEY = "x1t_ui_prefs_v1";

export const PREF_BOUNDS = {
  motionSpeed: { min: 0.5, max: 1.5, step: 0.1 },
  fontScale: { min: 90, max: 140, step: 5 },
  leftRailWidth: { min: 180, max: 340, step: 4 },
} as const;

export const DEFAULT_PANEL_PREFS = {
  leftRailWidth: 216,
  bentoContainerWidth: "wide" as BentoContainerWidth,
  bentoPresetCols: 3 as 2 | 3,
};

export const DEFAULT_UI_PREFS: X1tUiPrefs = {
  layout: "dock",
  leftRailCollapsed: false,
  motionPreset: "fluid",
  startupAnimEnabled: true,
  motionSpeed: 1.0,
  fontScale: 110,
  density: "spacious",
  ...DEFAULT_PANEL_PREFS,
};

export const SHELL_LAYOUT_OPTIONS: Array<{
  id: ShellLayoutId;
  short: string;
  label: string;
  desc: string;
}> = [
  {
    id: "dock",
    short: "C",
    label: "Sidebar + Workspace",
    desc: "Collapsible left rail + full-width workspace",
  },
  {
    id: "studio",
    short: "A",
    label: "Focused Studio",
    desc: "Left rail + full-width stage (Ctrl+J opens Activity)",
  },
  {
    id: "bento",
    short: "B",
    label: "Bento Hub",
    desc: "Dashboard hub cards opening into focused workspaces",
  },
];

export const MOTION_PRESET_OPTIONS: Array<{
  id: MotionPreset;
  label: string;
  desc: string;
}> = [
  { id: "off", label: "Off / Reduced", desc: "Disable heavy motion" },
  { id: "standard", label: "Standard", desc: "160–200ms ease-out" },
  { id: "fluid", label: "Fluid", desc: "Spring curve + micro-interactions" },
  { id: "expressive", label: "Expressive", desc: "Punchy launch + CTA glow" },
];

export const DENSITY_OPTIONS: Array<{ id: UiDensity; label: string }> = [
  { id: "compact", label: "Compact" },
  { id: "comfortable", label: "Comfortable" },
  { id: "spacious", label: "Spacious" },
];

export const BENTO_WIDTH_OPTIONS: Array<{ id: BentoContainerWidth; label: string }> = [
  { id: "standard", label: "Standard" },
  { id: "wide", label: "Wide" },
  { id: "full", label: "Full" },
];

export interface ShellModuleMeta {
  id: HandoffTarget;
  label: string;
  labelTh?: string;
  shortLabel: string;
  shortLabelTh?: string;
  subtitle: string;
  subtitleTh?: string;
  group: ShellModuleGroup;
  keyHint: string;
}

export const SHELL_MODULE_GROUPS: ShellModuleGroup[] = ["Acquire", "Video", "System"];

export const SHELL_MODULES: ShellModuleMeta[] = [
  {
    id: "downloader",
    label: "Downloader",
    shortLabel: "Downloader",
    subtitle: "yt-dlp 4K/60fps media acquisition & queue",
    group: "Acquire",
    keyHint: "Alt+1",
  },
  {
    id: "checker",
    label: "TikTok Checker",
    shortLabel: "TikTok Check",
    subtitle: "Account inspection, health & best posting windows",
    group: "Acquire",
    keyHint: "Alt+2",
  },
  {
    id: "fps",
    label: "FPS Patcher",
    shortLabel: "FPS Patcher",
    subtitle: "MP4 timing patcher (x1t-haze / x1t-bxd) & watch folder",
    group: "Video",
    keyHint: "Alt+3",
  },
  {
    id: "blur",
    label: "X1T-Blur",
    shortLabel: "Motion Blur",
    subtitle: "RIFE optical-flow motion blur renderer",
    group: "Video",
    keyHint: "Alt+5",
  },
  {
    id: "smooth",
    label: "Smooth Frame",
    shortLabel: "Smooth AI",
    subtitle: "AI frame interpolation (DirectML / ONNX)",
    group: "Video",
    keyHint: "Alt+6",
  },
  {
    id: "compress",
    label: "Target Size Compress",
    shortLabel: "Compress",
    subtitle: "Compress videos under Discord or custom MB limits (NVENC / 2-Pass CPU)",
    subtitleTh: "บีบอัดวิดีโอให้ไม่เกินขนาด Discord หรือ MB ที่กำหนด (NVENC / 2-Pass CPU)",
    group: "Video",
    keyHint: "Alt+7",
  },
  {
    id: "clipfix",
    label: "Clip Fix",
    labelTh: "Clip Fix",
    shortLabel: "Clip Fix",
    shortLabelTh: "Clip Fix",
    subtitle: "HDR-to-SDR tone mapping, 9:16 facecam layout & GIF/WebP/AVIF studio",
    subtitleTh: "แปลงสี HDR เป็น SDR, เลย์เอาต์ 9:16 พร้อม Safe-Zone และส่งออก GIF/WebP/AVIF",
    group: "Video",
    keyHint: "Alt+9",
  },
  {
    id: "tools",
    label: "Video Tools",
    labelTh: "เครื่องมือวิดีโอ",
    shortLabel: "Video Tools",
    shortLabelTh: "เครื่องมือวิดีโอ",
    subtitle: "Loudness (LUFS), lossless trim, 9:16 reframe, subtitles & watch chain",
    subtitleTh: "ปรับเสียง LUFS, ตัดไฟล์, จัดเฟรม 9:16, ซับไตเติล และ Watch Chain",
    group: "Video",
    keyHint: "Alt+8",
  },
  {
    id: "activity",
    label: "Activity",
    labelTh: "กิจกรรม / คิวงาน",
    shortLabel: "Activity",
    shortLabelTh: "กิจกรรม / คิวงาน",
    subtitle: "Live render & compress queue, GPU usage, size delta & outputs",
    subtitleTh: "ติดตามคิวงานเรนเดอร์และบีบอัด การใช้ GPU และไฟล์ผลลัพธ์",
    group: "System",
    keyHint: "Ctrl+J",
  },
  {
    id: "overlay",
    label: "X1T Overlay",
    shortLabel: "Overlay",
    subtitle: "In-game hardware telemetry HUD & profiles",
    group: "System",
    keyHint: "Alt+4",
  },
];

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function readNum(raw: unknown, fallback: number, bounds: { min: number; max: number }): number {
  if (typeof raw !== "number" || !Number.isFinite(raw)) return fallback;
  return clamp(raw, bounds.min, bounds.max);
}

export function sanitizeUiPrefs(raw: unknown): X1tUiPrefs {
  if (!raw || typeof raw !== "object") return DEFAULT_UI_PREFS;
  const obj = raw as Record<string, unknown>;
  const layouts: ShellLayoutId[] = ["dock", "studio", "bento"];
  const motions: MotionPreset[] = ["off", "standard", "fluid", "expressive"];
  const densities: UiDensity[] = ["compact", "comfortable", "spacious"];
  const widths: BentoContainerWidth[] = ["standard", "wide", "full"];

  return {
    layout: layouts.includes(obj.layout as ShellLayoutId)
      ? (obj.layout as ShellLayoutId)
      : DEFAULT_UI_PREFS.layout,
    leftRailCollapsed:
      typeof obj.leftRailCollapsed === "boolean"
        ? obj.leftRailCollapsed
        : DEFAULT_UI_PREFS.leftRailCollapsed,
    motionPreset: motions.includes(obj.motionPreset as MotionPreset)
      ? (obj.motionPreset as MotionPreset)
      : DEFAULT_UI_PREFS.motionPreset,
    startupAnimEnabled:
      typeof obj.startupAnimEnabled === "boolean"
        ? obj.startupAnimEnabled
        : DEFAULT_UI_PREFS.startupAnimEnabled,
    motionSpeed: Number(
      readNum(obj.motionSpeed, DEFAULT_UI_PREFS.motionSpeed, PREF_BOUNDS.motionSpeed).toFixed(1)
    ),
    fontScale: Math.round(
      readNum(obj.fontScale, DEFAULT_UI_PREFS.fontScale, PREF_BOUNDS.fontScale)
    ),
    density: densities.includes(obj.density as UiDensity)
      ? (obj.density as UiDensity)
      : DEFAULT_UI_PREFS.density,
    leftRailWidth: Math.round(
      readNum(obj.leftRailWidth, DEFAULT_UI_PREFS.leftRailWidth, PREF_BOUNDS.leftRailWidth)
    ),
    bentoContainerWidth: widths.includes(obj.bentoContainerWidth as BentoContainerWidth)
      ? (obj.bentoContainerWidth as BentoContainerWidth)
      : DEFAULT_UI_PREFS.bentoContainerWidth,
    bentoPresetCols:
      obj.bentoPresetCols === 2 || obj.bentoPresetCols === 3
        ? obj.bentoPresetCols
        : DEFAULT_UI_PREFS.bentoPresetCols,
  };
}
