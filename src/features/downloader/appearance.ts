"use client";

export type ThemeMode = "dark" | "light" | "system";
export type AccentColor = "prism" | "crimson" | "violet" | "cyan" | "emerald" | "amber";
export type Density = "comfortable" | "compact";
export type UiScale = "100" | "115" | "125" | "150";
export type FontScale = "90" | "100" | "110" | "125" | "140" | "150";

export interface AppearanceSettings {
  theme: ThemeMode;
  accent: AccentColor;
  density: Density;
  reduceEffects: boolean;
  scale: UiScale;
  fontScale: FontScale;
  customAccent: string | null;
}

export const APPEARANCE_STORAGE_KEY = "ud_appearance_v1";
export const APPEARANCE_CHANGE_EVENT = "x1t:appearance-change";
const PRISM_MIGRATION_KEY = "x1t-prism-theme-v1";

export const DEFAULT_APPEARANCE: AppearanceSettings = {
  theme: "dark",
  accent: "prism",
  density: "comfortable",
  reduceEffects: false,
  scale: "115",
  fontScale: "110",
  customAccent: null,
};

const THEMES: ThemeMode[] = ["dark", "light", "system"];
const ACCENTS: AccentColor[] = ["prism", "crimson", "violet", "cyan", "emerald", "amber"];
const DENSITIES: Density[] = ["comfortable", "compact"];
const SCALES: UiScale[] = ["100", "115", "125", "150"];
const FONTS: FontScale[] = ["90", "100", "110", "125", "140", "150"];

const STRICT_HEX = /^#[0-9a-f]{6}$/i;
const LOOSE_HEX = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i;

/** Normalizes `#rgb` / `#rrggbb` (with or without `#`) to lowercase `#rrggbb`. */
export function normalizeHex(value: string): string | null {
  if (typeof value !== "string") return null;
  const match = LOOSE_HEX.exec(value.trim());
  if (!match) return null;
  const raw = match[1].toLowerCase();
  const expanded =
    raw.length === 3
      ? raw
          .split("")
          .map((char) => char + char)
          .join("")
      : raw;
  return `#${expanded}`;
}

function parseStoredAccent(value: unknown): string | null {
  if (typeof value !== "string" || !STRICT_HEX.test(value)) return null;
  return value.toLowerCase();
}

export function readAppearance(): AppearanceSettings {
  if (typeof window === "undefined") return DEFAULT_APPEARANCE;
  try {
    const parsed = JSON.parse(
      window.localStorage.getItem(APPEARANCE_STORAGE_KEY) || "{}"
    ) as Partial<AppearanceSettings>;
    const customAccent = parseStoredAccent(parsed.customAccent);
    let accent: AccentColor = ACCENTS.includes(parsed.accent as AccentColor)
      ? (parsed.accent as AccentColor)
      : DEFAULT_APPEARANCE.accent;

    if (!window.localStorage.getItem(PRISM_MIGRATION_KEY)) {
      if (accent === "crimson" && !customAccent) {
        accent = "prism";
        const migrated = { ...parsed, accent: "prism" };
        window.localStorage.setItem(APPEARANCE_STORAGE_KEY, JSON.stringify(migrated));
        window.localStorage.setItem("x1t-accent", "prism");
      }
      window.localStorage.setItem(PRISM_MIGRATION_KEY, "1");
    }

    return {
      theme: THEMES.includes(parsed.theme as ThemeMode)
        ? (parsed.theme as ThemeMode)
        : DEFAULT_APPEARANCE.theme,
      accent,
      density: DENSITIES.includes(parsed.density as Density)
        ? (parsed.density as Density)
        : DEFAULT_APPEARANCE.density,
      reduceEffects: parsed.reduceEffects === true,
      scale: SCALES.includes(parsed.scale as UiScale)
        ? (parsed.scale as UiScale)
        : DEFAULT_APPEARANCE.scale,
      fontScale: FONTS.includes(parsed.fontScale as FontScale)
        ? (parsed.fontScale as FontScale)
        : DEFAULT_APPEARANCE.fontScale,
      customAccent,
    };
  } catch {
    return DEFAULT_APPEARANCE;
  }
}

export function resolveTheme(theme: ThemeMode): "dark" | "light" {
  if (theme !== "system") return theme;
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

interface Hsl {
  h: number;
  s: number;
  l: number;
}

function hexToRgb(hex: string): [number, number, number] {
  const value = hex.slice(1);
  return [
    parseInt(value.slice(0, 2), 16),
    parseInt(value.slice(2, 4), 16),
    parseInt(value.slice(4, 6), 16),
  ];
}

function rgbToHsl(r: number, g: number, b: number): Hsl {
  const red = r / 255;
  const green = g / 255;
  const blue = b / 255;
  const max = Math.max(red, green, blue);
  const min = Math.min(red, green, blue);
  const delta = max - min;
  const l = (max + min) / 2;
  if (delta === 0) return { h: 0, s: 0, l: l * 100 };
  const s = delta / (1 - Math.abs(2 * l - 1));
  let h: number;
  if (max === red) {
    h = ((green - blue) / delta) % 6;
  } else if (max === green) {
    h = (blue - red) / delta + 2;
  } else {
    h = (red - green) / delta + 4;
  }
  h *= 60;
  if (h < 0) h += 360;
  return { h, s: s * 100, l: l * 100 };
}

function hslToHex({ h, s, l }: Hsl): string {
  const hue = ((h % 360) + 360) % 360;
  const sat = Math.min(100, Math.max(0, s)) / 100;
  const light = Math.min(100, Math.max(0, l)) / 100;
  const c = (1 - Math.abs(2 * light - 1)) * sat;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = light - c / 2;
  let rgb: [number, number, number];
  if (hue < 60) rgb = [c, x, 0];
  else if (hue < 120) rgb = [x, c, 0];
  else if (hue < 180) rgb = [0, c, x];
  else if (hue < 240) rgb = [0, x, c];
  else if (hue < 300) rgb = [x, 0, c];
  else rgb = [c, 0, x];
  return `#${rgb
    .map((channel) => Math.round((channel + m) * 255).toString(16).padStart(2, "0"))
    .join("")}`;
}

function shift(base: Hsl, deltaLight: number, deltaSat = 0): string {
  return hslToHex({
    h: base.h,
    s: base.s + deltaSat,
    l: base.l + deltaLight,
  });
}

const CUSTOM_ACCENT_VARS = [
  "--accent",
  "--accent-hover",
  "--accent-light",
  "--accent-dim",
  "--accent-dim-border",
  "--brand-a",
  "--brand-b",
  "--glow",
  "--glow-soft",
] as const;

function deriveCustomAccent(base: string, theme: "dark" | "light"): Record<string, string> {
  const rgb = hexToRgb(base);
  const hsl = rgbToHsl(rgb[0], rgb[1], rgb[2]);
  const glow = (alpha: number) => `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, ${alpha})`;
  const isLight = theme === "light";

  return {
    "--accent": base,
    "--accent-hover": shift(hsl, -8, 2),
    "--accent-light": isLight ? shift(hsl, -8, 2) : shift(hsl, 28, 8),
    "--accent-dim": isLight ? shift(hsl, 48, 4) : shift(hsl, -33, 4),
    "--accent-dim-border": isLight ? shift(hsl, 33, -10) : shift(hsl, -17, -10),
    "--brand-a": shift(hsl, 9, 8),
    "--brand-b": shift(hsl, -12),
    "--glow": glow(isLight ? 0.12 : 0.22),
    "--glow-soft": glow(isLight ? 0.06 : 0.1),
  };
}

export function applyAppearance(appearance: AppearanceSettings) {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  const theme = resolveTheme(appearance.theme);
  root.dataset.theme = theme;
  root.dataset.accent = appearance.accent;
  root.dataset.density = appearance.density;
  root.dataset.reduceEffects = String(appearance.reduceEffects);
  root.dataset.scale = appearance.scale;
  root.dataset.font = appearance.fontScale;
  root.style.colorScheme = theme;

  const base = normalizeHex(appearance.customAccent ?? "");
  if (base) {
    const values = deriveCustomAccent(base, theme);
    for (const name of CUSTOM_ACCENT_VARS) {
      root.style.setProperty(name, values[name]);
    }
  } else {
    for (const name of CUSTOM_ACCENT_VARS) {
      root.style.removeProperty(name);
    }
  }
}

export function saveAppearance(next: AppearanceSettings): AppearanceSettings {
  applyAppearance(next);
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem(APPEARANCE_STORAGE_KEY, JSON.stringify(next));
      window.localStorage.setItem("x1t-accent", next.accent);
    } catch {}
    window.dispatchEvent(
      new CustomEvent<AppearanceSettings>(APPEARANCE_CHANGE_EVENT, { detail: next })
    );
  }
  return next;
}
