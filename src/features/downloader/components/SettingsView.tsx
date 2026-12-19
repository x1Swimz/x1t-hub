import React, { useEffect, useRef, useState } from "react";
import {
  AppSettings,
  AUDIO_FILENAME_TEMPLATES,
  AudioFilenameTemplate,
  checkPlatformHealth,
  CookieBrowser,
  getYtDlpStatus,
  PlatformHealthResult,
  updateYtDlp,
  YtDlpStatus,
} from "../api";
import { SettingRow } from "./SettingRow";
import { Segmented, SegmentOption } from "./Segmented";
import { Icon } from "./Icons";
import { Switch } from "./Switch";
import { useAppPrefs } from "@/features/system/useAppPrefs";
import { readStoredLang, setLang } from "@/features/system/lang";
import type { Lang } from "@/lib/theme";
import {
  AccentColor,
  AppearanceSettings,
  Density,
  normalizeHex,
  FontScale,
  ThemeMode,
  UiScale,
} from "../appearance";
import appPkg from "../../../../package.json";

const APP_VERSION = appPkg.version;

const THEME_OPTIONS: SegmentOption[] = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
  { value: "system", label: "System" },
];

const ACCENT_OPTIONS: Array<{ value: AccentColor; label: string; hex: string }> = [
  { value: "prism", label: "Prism", hex: "#6366f1" },
  { value: "crimson", label: "Crimson", hex: "#c8283f" },
  { value: "violet", label: "Violet", hex: "#7c3aed" },
  { value: "cyan", label: "Cyan", hex: "#0e7490" },
  { value: "emerald", label: "Emerald", hex: "#047857" },
  { value: "amber", label: "Amber", hex: "#b45309" },
];

const SCALE_OPTIONS: SegmentOption[] = [
  { value: "100", label: "100%" },
  { value: "115", label: "115%" },
  { value: "125", label: "125%" },
  { value: "150", label: "150%" },
];

const FONT_OPTIONS: SegmentOption[] = [
  { value: "90", label: "90%" },
  { value: "100", label: "100%" },
  { value: "110", label: "110%" },
  { value: "125", label: "125%" },
  { value: "140", label: "140%" },
  { value: "150", label: "150%" },
];

const CONCURRENCY_OPTIONS: SegmentOption[] = [1, 2, 3, 4, 5].map((value) => ({
  value: String(value),
  label: String(value),
}));

const AUDIO_TEMPLATE_OPTIONS: SegmentOption[] = AUDIO_FILENAME_TEMPLATES.map(
  (template) => ({ value: template, label: template })
);

const LANG_OPTIONS: SegmentOption[] = [
  { value: "th", label: "ไทย" },
  { value: "en", label: "English" },
];

type SettingsSection = "appearance" | "downloads" | "window" | "about";

const SECTIONS: Array<{ id: SettingsSection; label: string }> = [
  { id: "appearance", label: "Appearance" },
  { id: "downloads", label: "Downloads" },
  { id: "window", label: "Window" },
  { id: "about", label: "About" },
];

export interface SettingsViewProps {
  settings: AppSettings;
  appearance: AppearanceSettings;
  active: boolean;
  onUpdate: (patch: Partial<AppSettings>) => void;
  onUpdateAppearance: (patch: Partial<AppearanceSettings>) => void;
  onPickFolder: () => void;
  onOpenFolder: () => void;
  onPickCookiesFile: () => void;
}

export const SettingsView = React.memo(function SettingsView({
  settings,
  appearance,
  active,
  onUpdate,
  onUpdateAppearance,
  onPickFolder,
  onOpenFolder,
  onPickCookiesFile,
}: SettingsViewProps) {
  const [section, setSection] = useState<SettingsSection>("appearance");
  const [lang, setLangState] = useState<Lang>(readStoredLang);
  const [accentDraft, setAccentDraft] = useState(appearance.customAccent ?? "");
  const [ytDlpStatus, setYtDlpStatus] = useState<YtDlpStatus | null>(null);
  const [updating, setUpdating] = useState(false);
  const [checkingLatest, setCheckingLatest] = useState(false);
  const [updateMessage, setUpdateMessage] = useState("");
  const [platformHealth, setPlatformHealth] = useState<PlatformHealthResult[] | null>(null);
  const [checkingPlatforms, setCheckingPlatforms] = useState(false);
  const [platformHealthFailed, setPlatformHealthFailed] = useState(false);
  const [extractorFailed, setExtractorFailed] = useState(false);
  const [confirmCookiesClear, setConfirmCookiesClear] = useState(false);
  const cookiesClearTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (cookiesClearTimerRef.current !== null) {
        window.clearTimeout(cookiesClearTimerRef.current);
      }
    };
  }, []);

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

  const extractorLoadedRef = useRef(false);

  useEffect(() => {
    setAccentDraft(appearance.customAccent ?? "");
  }, [appearance.customAccent]);

  useEffect(() => {
    const onLangChange = (event: Event) => {
      const next = (event as CustomEvent<unknown>).detail;
      if (next === "th" || next === "en") setLangState(next);
    };
    window.addEventListener("x1t:lang-change", onLangChange);
    return () => window.removeEventListener("x1t:lang-change", onLangChange);
  }, []);

  useEffect(() => {
    if (!active) return;
    let mounted = true;
    const refreshStatus = () => {
      getYtDlpStatus()
        .then((status) => {
          if (!mounted) return;
          setYtDlpStatus(status);
          setExtractorFailed(false);
        })
        .catch(() => {
          if (mounted) setExtractorFailed(true);
        });
    };
    if (!extractorLoadedRef.current) {
      extractorLoadedRef.current = true;
      refreshStatus();
    }
    const isPolling = updating || Boolean(ytDlpStatus?.updating);
    const timer = isPolling ? window.setInterval(refreshStatus, 500) : null;
    return () => {
      mounted = false;
      if (timer !== null) window.clearInterval(timer);
    };
  }, [active, updating, ytDlpStatus?.updating]);

  const handleCheckLatestYtDlp = async () => {
    setCheckingLatest(true);
    setUpdateMessage("");
    try {
      const fresh = await getYtDlpStatus(true);
      setYtDlpStatus(fresh);
      setExtractorFailed(false);
      if (!fresh.latest_version) {
        setUpdateMessage(
          lang === "th"
            ? "ไม่สามารถเช็กเวอร์ชันล่าสุดจาก GitHub ได้ในขณะนี้"
            : "Could not reach GitHub to check the latest yt-dlp version."
        );
      } else if (fresh.update_available) {
        setUpdateMessage(
          lang === "th"
            ? `พบเวอร์ชันใหม่ ${fresh.latest_version}`
            : `New version available: ${fresh.latest_version}`
        );
      } else {
        setUpdateMessage(
          lang === "th"
            ? `เป็นเวอร์ชันล่าสุดแล้ว (${fresh.version || fresh.latest_version})`
            : `Up to date (${fresh.version || fresh.latest_version}).`
        );
      }
    } catch (error: unknown) {
      setUpdateMessage(
        error instanceof Error
          ? error.message
          : lang === "th"
            ? "ตรวจสอบเวอร์ชัน yt-dlp ไม่สำเร็จ"
            : "Failed to check yt-dlp version"
      );
    } finally {
      setCheckingLatest(false);
    }
  };

  const handleUpdateYtDlp = async () => {
    if (updating) return;
    setUpdating(true);
    setUpdateMessage("");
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
      } else {
        setYtDlpStatus({
          installed: true,
          version: res.version,
          latest_version: res.version,
          update_available: false,
          source: "managed",
          path: res.path,
          updating: false,
          progress_pct: 100,
          last_error: null,
        });
      }
      setExtractorFailed(false);
      setUpdateMessage(
        lang === "th"
          ? `อัปเดต yt-dlp เป็น ${res.version} แล้ว`
          : `Updated yt-dlp to ${res.version}.`
      );
    } catch (error: unknown) {
      const fresh = await getYtDlpStatus().catch(() => null);
      if (fresh) setYtDlpStatus(fresh);
      setUpdateMessage(
        error instanceof Error
          ? error.message
          : lang === "th"
            ? "อัปเดต yt-dlp ไม่สำเร็จ"
            : "yt-dlp update failed"
      );
    } finally {
      setUpdating(false);
    }
  };

  const handleCheckPlatforms = async () => {
    setCheckingPlatforms(true);
    setPlatformHealthFailed(false);
    try {
      setPlatformHealth(await checkPlatformHealth());
    } catch {
      setPlatformHealth([]);
      setPlatformHealthFailed(true);
    } finally {
      setCheckingPlatforms(false);
    }
  };

  const handleLangChange = (next: Lang) => {
    setLangState(next);
    setLang(next);
  };

  const activeAccentHex =
    appearance.customAccent ??
    ACCENT_OPTIONS.find((option) => option.value === appearance.accent)?.hex ??
    "#6366f1";

  const handleCustomColor = (value: string) => {
    const hex = normalizeHex(value);
    if (!hex) return;
    setAccentDraft(hex);
    onUpdateAppearance({ customAccent: hex });
  };

  const handleHexDraft = (value: string) => {
    setAccentDraft(value);
    if (/^#?[0-9a-f]{6}$/i.test(value.trim())) {
      const hex = normalizeHex(value);
      if (hex) onUpdateAppearance({ customAccent: hex });
    }
  };

  const resetCustomAccent = () => {
    setAccentDraft("");
    onUpdateAppearance({ customAccent: null });
  };

  const sourceLabelMap: Record<YtDlpStatus["source"], string> = {
    managed: "Managed",
    bundled: "Bundled",
    path: "PATH",
    missing: lang === "th" ? "ไม่พบไฟล์" : "Missing",
  };

  const ytDlpSourceBadge = ytDlpStatus ? sourceLabelMap[ytDlpStatus.source] : null;
  const isYtDlpUpdating = updating || Boolean(ytDlpStatus?.updating);
  const ytDlpPct = ytDlpStatus?.progress_pct ?? (updating ? 0 : null);
  const extractorSubtitle = ytDlpStatus
    ? isYtDlpUpdating
      ? `${lang === "th" ? "กำลังดาวน์โหลด yt-dlp.exe" : "Downloading yt-dlp.exe"}${
          ytDlpPct != null ? ` (${ytDlpPct}%)` : "…"
        }`
      : ytDlpStatus.installed
        ? `yt-dlp ${ytDlpStatus.version || (lang === "th" ? "ติดตั้งแล้ว" : "installed")}${
            ytDlpStatus.latest_version && ytDlpStatus.latest_version !== ytDlpStatus.version
              ? ` → ${ytDlpStatus.latest_version}`
              : ""
          }${ytDlpStatus.path ? ` · ${ytDlpStatus.path}` : ""}`
        : ytDlpStatus.last_error ||
          (lang === "th" ? "ยังไม่ได้ติดตั้ง yt-dlp" : "yt-dlp is not installed yet")
    : extractorFailed
      ? lang === "th"
        ? "ไม่สามารถเชื่อมต่อ engine"
        : "Engine not reachable"
      : lang === "th"
        ? "กำลังตรวจสอบเวอร์ชัน…"
        : "Checking installed version…";

  return (
    <>
      <div className="page-head">
        <div className="cap">Settings</div>
        <h2>Preferences &amp; engine</h2>
      </div>

      <div className="settings-shell">
        <nav className="settings-rail" aria-label="Settings sections">
          {SECTIONS.map((item) => (
            <button
              key={item.id}
              type="button"
              className="settings-rail-btn"
              aria-pressed={section === item.id}
              onClick={() => setSection(item.id)}
            >
              {item.label}
            </button>
          ))}
        </nav>

        <div className="settings-content">
          {section === "appearance" && (
            <div className="group" aria-label="Appearance">
              <SettingRow title="Theme" subtitle="Dark, light, or follow Windows">
                <Segmented
                  label="Theme"
                  options={THEME_OPTIONS}
                  value={appearance.theme}
                  onChange={(theme) =>
                    onUpdateAppearance({ theme: theme as ThemeMode })
                  }
                  maxWidth={270}
                />
              </SettingRow>

              <SettingRow
                title="Accent color"
                subtitle="Buttons, navigation, focus rings, and progress"
              >
                <div className="swatches" role="group" aria-label="Accent color">
                  {ACCENT_OPTIONS.map((option) => (
                    <button
                      key={option.value}
                      type="button"
                      className="swatch"
                      data-accent={option.value}
                      aria-label={`${option.label} accent`}
                      aria-pressed={
                        !appearance.customAccent &&
                        appearance.accent === option.value
                      }
                      title={option.label}
                      onClick={() => {
                        setAccentDraft("");
                        onUpdateAppearance({
                          accent: option.value,
                          customAccent: null,
                        });
                      }}
                    >
                      <span className="swatch-dot" aria-hidden="true" />
                    </button>
                  ))}
                </div>
              </SettingRow>

              <SettingRow
                title="Custom accent"
                subtitle="Pick any color or paste a hex"
              >
                <div className="accent-custom">
                  <input
                    type="color"
                    className="accent-color"
                    aria-label="Custom accent color"
                    value={activeAccentHex}
                    onChange={(event) => handleCustomColor(event.target.value)}
                  />
                  <input
                    type="text"
                    className="accent-hex"
                    aria-label="Custom accent hex value"
                    placeholder="#6366f1"
                    spellCheck={false}
                    value={accentDraft}
                    maxLength={7}
                    onChange={(event) => handleHexDraft(event.target.value)}
                    onBlur={() => {
                      const hex = normalizeHex(accentDraft);
                      if (hex) {
                        setAccentDraft(hex);
                        onUpdateAppearance({ customAccent: hex });
                      } else {
                        setAccentDraft(appearance.customAccent ?? "");
                      }
                    }}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") event.currentTarget.blur();
                    }}
                  />
                  {appearance.customAccent && (
                    <button
                      type="button"
                      className="btn sm"
                      onClick={resetCustomAccent}
                    >
                      Reset to preset
                    </button>
                  )}
                </div>
              </SettingRow>

              <SettingRow title="UI scale" subtitle="115% suits 1080p and up">
                <Segmented
                  label="UI scale"
                  options={SCALE_OPTIONS}
                  value={appearance.scale}
                  onChange={(scale) =>
                    onUpdateAppearance({ scale: scale as UiScale })
                  }
                />
              </SettingRow>

              <SettingRow
                stack
                title="Text size"
                subtitle="Grows type only; layout boxes stay put"
              >
                <Segmented
                  label="Text size"
                  options={FONT_OPTIONS}
                  value={appearance.fontScale}
                  onChange={(fontScale) =>
                    onUpdateAppearance({ fontScale: fontScale as FontScale })
                  }
                />
              </SettingRow>

              <SettingRow
                title="Compact history & queue rows"
                subtitle="Fit more finished and active downloads on screen"
              >
                <Switch
                  checked={appearance.density === "compact"}
                  onChange={(compact) =>
                    onUpdateAppearance({
                      density: (compact
                        ? "compact"
                        : "comfortable") as Density,
                    })
                  }
                  ariaLabel="Compact history and queue rows"
                />
              </SettingRow>

              <SettingRow
                title="Reduce glass blur & motion"
                subtitle="Lower GPU use while streaming or gaming"
              >
                <Switch
                  checked={appearance.reduceEffects}
                  onChange={(reduceEffects) =>
                    onUpdateAppearance({ reduceEffects })
                  }
                  ariaLabel="Reduce glass blur and motion"
                />
              </SettingRow>
            </div>
          )}

          {section === "downloads" && (
            <div className="group" aria-label="Downloads and auth">
              <SettingRow title="Save folder" subtitle={settings.saveFolder}>
                <span className="row-actions">
                  <button type="button" className="btn sm" onClick={onOpenFolder}>
                    Open
                  </button>
                  <button type="button" className="btn sm" onClick={onPickFolder}>
                    Change
                  </button>
                </span>
              </SettingRow>

              <SettingRow title="Max concurrent downloads">
                <Segmented
                  label="Max concurrent downloads"
                  options={CONCURRENCY_OPTIONS}
                  value={String(settings.maxConcurrent)}
                  onChange={(value) =>
                    onUpdate({
                      maxConcurrent: Number(value) as 1 | 2 | 3 | 4 | 5,
                    })
                  }
                />
              </SettingRow>

              <SettingRow
                title="Audio filename template"
                subtitle={settings.audioFilenameTemplate}
              >
                <select
                  aria-label="Audio filename template"
                  value={settings.audioFilenameTemplate}
                  onChange={(event) =>
                    onUpdate({
                      audioFilenameTemplate:
                        event.target.value as AudioFilenameTemplate,
                    })
                  }
                >
                  {AUDIO_TEMPLATE_OPTIONS.map((option) => (
                    <option key={option.value} value={option.value}>
                      {option.label}
                    </option>
                  ))}
                </select>
              </SettingRow>

              <SettingRow
                title="Social media bypass"
                subtitle="H.264 CFR 30 fps and clean metadata for TikTok / Reels"
              >
                <Switch
                  checked={settings.socialBypass}
                  onChange={(val) => onUpdate({ socialBypass: val })}
                  ariaLabel="Social media bypass"
                />
              </SettingRow>

              <SettingRow
                title="Browser cookies"
                subtitle="Use a signed-in browser for private or age-gated posts"
              >
                <select
                  aria-label="Browser cookies"
                  value={settings.cookiesFromBrowser}
                  onChange={(event) =>
                    onUpdate({
                      cookiesFromBrowser: event.target.value as CookieBrowser,
                    })
                  }
                >
                  <option value="none">Off</option>
                  <option value="chrome">Chrome</option>
                  <option value="edge">Edge</option>
                  <option value="brave">Brave</option>
                  <option value="firefox">Firefox</option>
                </select>
              </SettingRow>

              <SettingRow
                title="Cookies file"
                subtitle={settings.cookiesFile || "Optional Netscape cookies.txt"}
              >
                <span className="row-actions">
                  {settings.cookiesFile && (
                    <button
                      type="button"
                      className="btn sm"
                      onClick={() => {
                        if (!confirmCookiesClear) {
                          setConfirmCookiesClear(true);
                          if (cookiesClearTimerRef.current !== null) {
                            window.clearTimeout(cookiesClearTimerRef.current);
                          }
                          cookiesClearTimerRef.current = window.setTimeout(() => {
                            cookiesClearTimerRef.current = null;
                            setConfirmCookiesClear(false);
                          }, 3000);
                          return;
                        }
                        if (cookiesClearTimerRef.current !== null) {
                          window.clearTimeout(cookiesClearTimerRef.current);
                          cookiesClearTimerRef.current = null;
                        }
                        setConfirmCookiesClear(false);
                        onUpdate({ cookiesFile: "" });
                      }}
                    >
                      {confirmCookiesClear ? "Confirm" : "Clear"}
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn sm"
                    onClick={onPickCookiesFile}
                  >
                    Choose
                  </button>
                </span>
              </SettingRow>

              <SettingRow
                title={lang === "th" ? "ตัวดึงลิงก์ (yt-dlp)" : "Extractor engine"}
                subtitle={extractorSubtitle}
              >
                <span className="row-actions">
                  {ytDlpSourceBadge && (
                    <span className="chip">{ytDlpSourceBadge}</span>
                  )}
                  <button
                    type="button"
                    className="btn sm"
                    onClick={handleCheckLatestYtDlp}
                    disabled={checkingLatest || isYtDlpUpdating}
                  >
                    {checkingLatest
                      ? lang === "th"
                        ? "กำลังเช็ก…"
                        : "Checking…"
                      : lang === "th"
                        ? "เช็กเวอร์ชัน"
                        : "Check latest"}
                  </button>
                  <button
                    type="button"
                    className="btn sm"
                    onClick={handleUpdateYtDlp}
                    disabled={isYtDlpUpdating}
                  >
                    {isYtDlpUpdating
                      ? ytDlpPct != null
                        ? `${lang === "th" ? "กำลังอัปเดต" : "Updating"} (${ytDlpPct}%)…`
                        : lang === "th"
                          ? "กำลังอัปเดต…"
                          : "Updating…"
                      : ytDlpStatus?.installed
                        ? lang === "th"
                          ? "อัปเดต yt-dlp"
                          : "Update yt-dlp"
                        : lang === "th"
                          ? "ติดตั้ง yt-dlp"
                          : "Install yt-dlp"}
                  </button>
                </span>
              </SettingRow>
              {isYtDlpUpdating && (
                <div className="settings-note" role="status" style={{ display: "flex", alignItems: "center", gap: 10 }}>
                  <div style={{ flex: 1, height: 6, borderRadius: 999, background: "var(--surface)", overflow: "hidden" }}>
                    <div
                      style={{
                        width: `${ytDlpPct != null ? Math.min(100, ytDlpPct) : 25}%`,
                        height: "100%",
                        background: "var(--accent-light)",
                        transition: "width 150ms ease-out",
                      }}
                    />
                  </div>
                  <span style={{ fontVariantNumeric: "tabular-nums", minWidth: 36, textAlign: "right" }}>
                    {ytDlpPct != null ? `${ytDlpPct}%` : "…"}
                  </span>
                </div>
              )}
              {(updateMessage || ytDlpStatus?.last_error) && (
                <div className="settings-note" role="status">
                  {updateMessage || ytDlpStatus?.last_error}
                </div>
              )}
            </div>
          )}

          {section === "window" && (
            <div className="group" aria-label="Window behavior">
              <SettingRow
                title="Close to tray"
                subtitle="Keep running in the tray when the window closes"
              >
                <Switch
                  checked={prefs.close_to_tray}
                  onChange={setCloseToTray}
                  ariaLabel="Close to tray"
                  disabled={!prefsAvailable || prefsBusy}
                />
              </SettingRow>
              <SettingRow
                title="Start with Windows"
                subtitle="Launch minimized when you sign in to Windows"
              >
                <Switch
                  checked={prefs.start_with_windows}
                  onChange={setStartWithWindows}
                  ariaLabel="Start with Windows"
                  disabled={!prefsAvailable || prefsBusy}
                />
              </SettingRow>
              <SettingRow
                title="Always on top"
                subtitle="Keep the X1T Hub window above other apps"
              >
                <Switch
                  checked={prefs.always_on_top}
                  onChange={setAlwaysOnTop}
                  ariaLabel="Always on top"
                  disabled={!prefsAvailable || prefsBusy}
                />
              </SettingRow>
              <SettingRow
                title="Start minimized on launch"
                subtitle="Open straight to the notification area on the next launch"
              >
                <Switch
                  checked={prefs.start_minimized}
                  onChange={setStartMinimized}
                  ariaLabel="Start minimized on launch"
                  disabled={!prefsAvailable || prefsBusy}
                />
              </SettingRow>
              {prefsError && (
                <div className="settings-note" role="alert">
                  {prefsError}
                </div>
              )}
            </div>
          )}

          {section === "about" && (
            <>
              <div className="group" aria-label="Language">
                <SettingRow
                  title="Language"
                  subtitle="Interface language for tabs and guidance"
                >
                  <Segmented
                    label="Language"
                    options={LANG_OPTIONS}
                    value={lang}
                    onChange={(next) => handleLangChange(next as Lang)}
                    maxWidth={200}
                  />
                </SettingRow>
              </div>

              <div className="group" aria-label="Version and engine status">
                <SettingRow title="X1T Hub version" subtitle="Installed build">
                  <span className="settings-value">v{APP_VERSION}</span>
                </SettingRow>
                <SettingRow
                  title="Extractor status"
                  subtitle={extractorSubtitle}
                >
                  <span
                    className={`settings-value ${
                      extractorFailed || (ytDlpStatus && !ytDlpStatus.installed)
                        ? "is-bad"
                        : ""
                    }`}
                  >
                    {ytDlpStatus?.updating
                      ? "Updating…"
                      : ytDlpStatus?.installed
                        ? `Ready (${sourceLabelMap[ytDlpStatus.source]})`
                        : extractorFailed || ytDlpStatus
                          ? "Unavailable"
                          : "Checking…"}
                  </span>
                </SettingRow>
              </div>

              <div className="group" aria-label="Platform health">
                <SettingRow
                  title="Platform health"
                  subtitle="Probe TikTok, Instagram and YouTube without downloading"
                >
                  <button
                    type="button"
                    className="btn sm"
                    onClick={handleCheckPlatforms}
                    disabled={checkingPlatforms}
                  >
                    {checkingPlatforms ? "Testing…" : "Test platforms"}
                  </button>
                </SettingRow>
                {platformHealthFailed && (
                  <div className="settings-note" role="alert">
                    Platform check failed. Try again.
                  </div>
                )}
                {platformHealth && platformHealth.length > 0 && (
                  <ul className="health-list" aria-live="polite">
                    {platformHealth.map((item) => (
                      <li key={item.platform} className={item.ok ? "ok" : "bad"}>
                        <Icon name={item.ok ? "ok" : "alert"} />
                        <span>{item.platform}</span>
                        <span style={{ fontVariantNumeric: "tabular-nums" }}>
                          {item.ok
                            ? `${item.duration_ms ?? 0} ms`
                            : item.error_code || "failed"}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </>
          )}
        </div>
      </div>
    </>
  );
});
