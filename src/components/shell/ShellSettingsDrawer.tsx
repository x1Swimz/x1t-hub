"use client";

import {
  LayoutGrid,
  Play,
  RotateCcw,
  Settings,
  SlidersHorizontal,
  Sparkles,
  Type,
  X,
} from "lucide-react";
import {
  BENTO_WIDTH_OPTIONS,
  DENSITY_OPTIONS,
  MOTION_PRESET_OPTIONS,
  PREF_BOUNDS,
  SHELL_LAYOUT_OPTIONS,
  type X1tUiPrefs,
} from "./shellPrefs";

interface ShellSettingsDrawerProps {
  open: boolean;
  prefs: X1tUiPrefs;
  onUpdatePref: <K extends keyof X1tUiPrefs>(key: K, value: X1tUiPrefs[K]) => void;
  onReplayStartup: () => void;
  onResetPanels: () => void;
  onResetAll: () => void;
  onOpenHubSettings: () => void;
  onClose: () => void;
}

function RangeRow({
  label,
  valueLabel,
  value,
  min,
  max,
  step,
  onChange,
}: {
  label: string;
  valueLabel: string;
  value: number;
  min: number;
  max: number;
  step: number;
  onChange: (next: number) => void;
}) {
  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between gap-2">
        <span className="x1t-t-xs text-[var(--text2)]">{label}</span>
        <span className="x1t-num x1t-t-xs rounded-[6px] border border-[var(--border)] bg-[var(--panel)] px-1.5 py-0.5 font-medium text-[var(--text)]">
          {valueLabel}
        </span>
      </div>
      <div className="flex items-center gap-2">
        <span className="x1t-num text-[10.5px] text-[var(--muted)]">{min}</span>
        <input
          type="range"
          min={min}
          max={max}
          step={step}
          value={value}
          onChange={(e) => onChange(Number(e.target.value))}
          className="x1t-slider flex-1"
        />
        <span className="x1t-num text-[10.5px] text-[var(--muted)]">{max}</span>
      </div>
    </div>
  );
}

export function ShellSettingsDrawer({
  open,
  prefs,
  onUpdatePref,
  onReplayStartup,
  onResetPanels,
  onResetAll,
  onOpenHubSettings,
  onClose,
}: ShellSettingsDrawerProps) {
  if (!open) return null;

  return (
    <div
      className="fixed inset-0 z-[65] flex justify-end bg-[#0B0B0D]/40"
      role="dialog"
      aria-modal="true"
      aria-label="X1T UI settings"
      onClick={onClose}
    >
      <div
        className="x1t-drawer-right flex h-full w-[420px] max-w-[94vw] flex-col border-l border-[var(--border-strong)] bg-[var(--panel)]"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="flex shrink-0 items-center justify-between border-b border-[var(--border)] px-4 py-3">
          <div className="flex items-center gap-2.5">
            <span className="flex h-8 w-8 items-center justify-center rounded-[8px] border border-[#E5384F]/35 bg-[rgba(229,56,79,0.14)] text-[#E5384F]">
              <SlidersHorizontal className="h-4 w-4" strokeWidth={1.75} />
            </span>
            <div>
              <h2 className="x1t-t-base font-semibold text-[var(--text)]">UI Settings</h2>
              <p className="x1t-t-xs text-[var(--muted)]">Live preview • Saved automatically</p>
            </div>
          </div>
          <div className="flex items-center gap-2">
            <kbd className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--text2)]">
              Ctrl+,
            </kbd>
            <button
              type="button"
              onClick={onClose}
              aria-label="Close UI settings"
              className="x1t-t-surface x1t-press flex h-8 w-8 items-center justify-center rounded-[8px] text-[var(--text2)] hover:bg-white/[0.06] hover:text-[var(--text)]"
            >
              <X className="h-4 w-4" strokeWidth={1.75} />
            </button>
          </div>
        </div>

        <div className="x1t-scroll flex-1 space-y-4 overflow-y-auto p-4">
          {/* Layout Mode */}
          <section className="space-y-2.5 rounded-[12px] border border-[var(--border)] bg-[var(--raised)] p-3.5">
            <div className="flex items-center gap-2">
              <LayoutGrid className="h-4 w-4 text-[#E5384F]" strokeWidth={1.75} />
              <h3 className="x1t-t-sm font-semibold text-[var(--text)]">Layout Mode</h3>
            </div>
            <div className="space-y-1.5">
              {SHELL_LAYOUT_OPTIONS.map((opt) => {
                const active = prefs.layout === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    onClick={() => onUpdatePref("layout", opt.id)}
                    className={[
                      "x1t-t-surface x1t-press flex w-full items-center justify-between gap-2 rounded-[9px] border px-3 py-2 text-left",
                      active
                        ? "border-[#E5384F]/50 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                        : "border-[var(--border)] bg-[var(--panel)] text-[var(--text2)] hover:border-[var(--border-strong)]",
                    ].join(" ")}
                  >
                    <div className="min-w-0">
                      <div className="x1t-t-xs font-semibold text-[var(--text)]">
                        {opt.short} · {opt.label}
                      </div>
                      <div className="truncate text-[11px] text-[var(--muted)]">{opt.desc}</div>
                    </div>
                    {active ? (
                      <span className="h-2 w-2 shrink-0 rounded-full bg-[#E5384F]" />
                    ) : null}
                  </button>
                );
              })}
            </div>
          </section>

          {/* Animation & Startup Motion */}
          <section className="space-y-3 rounded-[12px] border border-[var(--border)] bg-[var(--raised)] p-3.5">
            <div className="flex items-center gap-2">
              <Sparkles className="h-4 w-4 text-[#E5384F]" strokeWidth={1.75} />
              <h3 className="x1t-t-sm font-semibold text-[var(--text)]">
                Animation &amp; Startup Motion
              </h3>
            </div>

            <div className="grid grid-cols-2 gap-1.5">
              {MOTION_PRESET_OPTIONS.map((opt) => {
                const active = prefs.motionPreset === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    onClick={() => onUpdatePref("motionPreset", opt.id)}
                    className={[
                      "x1t-t-surface x1t-press rounded-[9px] border px-2.5 py-2 text-left",
                      active
                        ? "border-[#E5384F]/50 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                        : "border-[var(--border)] bg-[var(--panel)] text-[var(--text2)] hover:border-[var(--border-strong)]",
                    ].join(" ")}
                  >
                    <div className="x1t-t-xs font-semibold text-[var(--text)]">{opt.label}</div>
                    <div className="mt-0.5 text-[11px] text-[var(--muted)]">{opt.desc}</div>
                  </button>
                );
              })}
            </div>

            <div className="flex items-center justify-between gap-2 rounded-[9px] border border-[var(--border)] bg-[var(--panel)] px-3 py-2">
              <div>
                <div className="x1t-t-xs font-medium text-[var(--text)]">Startup Animation</div>
                <div className="text-[11px] text-[var(--muted)]">
                  Staggered intro reveal across shell zones
                </div>
              </div>
              <button
                type="button"
                role="switch"
                aria-checked={prefs.startupAnimEnabled}
                onClick={() => onUpdatePref("startupAnimEnabled", !prefs.startupAnimEnabled)}
                className={[
                  "x1t-t-surface relative h-6 w-11 shrink-0 rounded-full border p-0.5",
                  prefs.startupAnimEnabled
                    ? "border-[#E5384F]/60 bg-[#C8283F]"
                    : "border-[var(--border-strong)] bg-[var(--raised)]",
                ].join(" ")}
              >
                <span
                  className={[
                    "x1t-t-surface block h-[18px] w-[18px] rounded-full bg-white",
                    prefs.startupAnimEnabled ? "translate-x-[20px]" : "translate-x-0",
                  ].join(" ")}
                />
              </button>
            </div>

            <button
              type="button"
              onClick={onReplayStartup}
              className="x1t-t-surface x1t-press x1t-cta x1t-t-xs flex min-h-[38px] w-full items-center justify-center gap-2 rounded-[9px] border border-[#E5384F]/40 bg-[rgba(229,56,79,0.14)] px-3 font-semibold text-[var(--text)] hover:bg-[#C8283F] hover:text-white"
            >
              <Play className="h-3.5 w-3.5 fill-current" strokeWidth={1.75} />
              <span>Replay Startup Animation</span>
            </button>

            <RangeRow
              label="Animation Speed"
              valueLabel={`${prefs.motionSpeed.toFixed(1)}x`}
              value={prefs.motionSpeed}
              min={PREF_BOUNDS.motionSpeed.min}
              max={PREF_BOUNDS.motionSpeed.max}
              step={PREF_BOUNDS.motionSpeed.step}
              onChange={(next) => onUpdatePref("motionSpeed", Number(next.toFixed(1)))}
            />
          </section>

          {/* Font Size & UI Scale */}
          <section className="space-y-3 rounded-[12px] border border-[var(--border)] bg-[var(--raised)] p-3.5">
            <div className="flex items-center gap-2">
              <Type className="h-4 w-4 text-[#E5384F]" strokeWidth={1.75} />
              <h3 className="x1t-t-sm font-semibold text-[var(--text)]">
                Font Size &amp; UI Scale
              </h3>
            </div>

            <RangeRow
              label="Font Size Scale"
              valueLabel={`${prefs.fontScale}%`}
              value={prefs.fontScale}
              min={PREF_BOUNDS.fontScale.min}
              max={PREF_BOUNDS.fontScale.max}
              step={PREF_BOUNDS.fontScale.step}
              onChange={(next) => onUpdatePref("fontScale", next)}
            />

            <div className="space-y-1.5">
              <span className="x1t-t-xs block text-[var(--text2)]">UI Density</span>
              <div className="grid grid-cols-3 gap-1 rounded-[9px] border border-[var(--border)] bg-[var(--panel)] p-1">
                {DENSITY_OPTIONS.map((opt) => {
                  const active = prefs.density === opt.id;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      onClick={() => onUpdatePref("density", opt.id)}
                      className={[
                        "x1t-t-surface x1t-press h-8 rounded-[7px] border text-[12px] font-medium",
                        active
                          ? "border-[#E5384F]/45 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                          : "border-transparent text-[var(--text2)] hover:text-[var(--text)]",
                      ].join(" ")}
                    >
                      {opt.label}
                    </button>
                  );
                })}
              </div>
            </div>
          </section>

          {/* Resizable Panels */}
          <section className="space-y-3 rounded-[12px] border border-[var(--border)] bg-[var(--raised)] p-3.5">
            <div className="flex items-center justify-between gap-2">
              <h3 className="x1t-t-sm font-semibold text-[var(--text)]">Resizable Panels</h3>
              <button
                type="button"
                onClick={onResetPanels}
                className="x1t-t-surface x1t-press flex items-center gap-1 rounded-[7px] border border-[var(--border)] bg-[var(--panel)] px-2 py-1 text-[11px] font-medium text-[var(--text2)] hover:text-[var(--text)]"
              >
                <RotateCcw className="h-3 w-3" strokeWidth={1.75} />
                <span>Reset Panel Sizes</span>
              </button>
            </div>

            <RangeRow
              label="Left Rail width (Dock / Studio)"
              valueLabel={`${prefs.leftRailWidth}px`}
              value={prefs.leftRailWidth}
              min={PREF_BOUNDS.leftRailWidth.min}
              max={PREF_BOUNDS.leftRailWidth.max}
              step={PREF_BOUNDS.leftRailWidth.step}
              onChange={(next) => onUpdatePref("leftRailWidth", next)}
            />
            <RangeRow
              label="Right Render Queue Dock width (Layout C)"
              valueLabel={`${prefs.dockRightWidth}px`}
              value={prefs.dockRightWidth}
              min={PREF_BOUNDS.dockRightWidth.min}
              max={PREF_BOUNDS.dockRightWidth.max}
              step={PREF_BOUNDS.dockRightWidth.step}
              onChange={(next) => onUpdatePref("dockRightWidth", next)}
            />
            <RangeRow
              label="Right Inspector width (Layout A)"
              valueLabel={`${prefs.studioRightWidth}px`}
              value={prefs.studioRightWidth}
              min={PREF_BOUNDS.studioRightWidth.min}
              max={PREF_BOUNDS.studioRightWidth.max}
              step={PREF_BOUNDS.studioRightWidth.step}
              onChange={(next) => onUpdatePref("studioRightWidth", next)}
            />
            <RangeRow
              label="Queue Drawer height (Layout A / B)"
              valueLabel={`${prefs.drawerHeight}px`}
              value={prefs.drawerHeight}
              min={PREF_BOUNDS.drawerHeight.min}
              max={PREF_BOUNDS.drawerHeight.max}
              step={PREF_BOUNDS.drawerHeight.step}
              onChange={(next) => onUpdatePref("drawerHeight", next)}
            />

            <div className="space-y-2 border-t border-[var(--border)] pt-2.5">
              <div className="flex items-center justify-between gap-2">
                <span className="x1t-t-xs text-[var(--text2)]">Bento Container</span>
                <div className="flex gap-1 rounded-[8px] border border-[var(--border)] bg-[var(--panel)] p-0.5">
                  {BENTO_WIDTH_OPTIONS.map((opt) => (
                    <button
                      key={opt.id}
                      type="button"
                      onClick={() => onUpdatePref("bentoContainerWidth", opt.id)}
                      className={[
                        "x1t-t-surface rounded-[6px] px-2 py-1 text-[11px] font-medium",
                        prefs.bentoContainerWidth === opt.id
                          ? "bg-[rgba(229,56,79,0.18)] text-[var(--text)]"
                          : "text-[var(--text2)] hover:text-[var(--text)]",
                      ].join(" ")}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="x1t-t-xs text-[var(--text2)]">Bento Columns</span>
                <div className="flex gap-1 rounded-[8px] border border-[var(--border)] bg-[var(--panel)] p-0.5">
                  {([2, 3] as const).map((cols) => (
                    <button
                      key={cols}
                      type="button"
                      onClick={() => onUpdatePref("bentoPresetCols", cols)}
                      className={[
                        "x1t-t-surface x1t-num rounded-[6px] px-2.5 py-1 text-[11px] font-medium",
                        prefs.bentoPresetCols === cols
                          ? "bg-[rgba(229,56,79,0.18)] text-[var(--text)]"
                          : "text-[var(--text2)] hover:text-[var(--text)]",
                      ].join(" ")}
                    >
                      {cols} cols
                    </button>
                  ))}
                </div>
              </div>
            </div>
          </section>

          {/* Shortcut to full Hub System Settings */}
          <button
            type="button"
            onClick={() => {
              onClose();
              onOpenHubSettings();
            }}
            className="x1t-t-surface x1t-press flex w-full items-center justify-between rounded-[11px] border border-[var(--border)] bg-[var(--raised)] px-3.5 py-3 text-left hover:border-[var(--border-strong)]"
          >
            <div className="flex items-center gap-2.5">
              <Settings className="h-4 w-4 text-[var(--text2)]" strokeWidth={1.75} />
              <div>
                <div className="x1t-t-xs font-semibold text-[var(--text)]">
                  Hub System Settings
                </div>
                <div className="text-[11px] text-[var(--muted)]">
                  Close-to-tray, startup with Windows, theme &amp; updater
                </div>
              </div>
            </div>
            <span className="x1t-t-xs text-[#E5384F]">Open</span>
          </button>
        </div>

        {/* Footer */}
        <div className="flex shrink-0 items-center justify-between border-t border-[var(--border)] bg-[var(--surface)] px-4 py-3">
          <button
            type="button"
            onClick={onResetAll}
            className="x1t-t-surface x1t-press x1t-t-xs flex h-9 items-center gap-1.5 rounded-[9px] border border-[var(--border-strong)] bg-[var(--raised)] px-3 font-medium text-[var(--text)] hover:border-[#E5384F]/45 hover:bg-[rgba(229,56,79,0.14)]"
          >
            <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.75} />
            <span>Reset to Defaults</span>
          </button>
          <span className="text-[11px] text-[var(--muted)]">x1t_ui_prefs_v1</span>
        </div>
      </div>
    </div>
  );
}
