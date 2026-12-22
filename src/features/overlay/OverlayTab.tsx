"use client";

import { useEffect, useState } from "react";
import {
  Activity,
  ChevronDown,
  FolderOpen,
  Keyboard,
  Play,
  RotateCcw,
  Save,
  ShieldCheck,
  SlidersHorizontal,
  Square,
} from "lucide-react";
import { invoke } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";
import { OverlayProfilesBar } from "./OverlayProfilesBar";

type AnchorKey =
  | "top-left"
  | "top-center"
  | "top-right"
  | "middle-left"
  | "middle-center"
  | "middle-right"
  | "bottom-left"
  | "bottom-center"
  | "bottom-right";

export interface OverlayConfig {
  pos_x: number;
  pos_y: number;
  anchor: AnchorKey;
  bg: "solid" | "translucent" | "none";
  layout: "single" | "multiline";
  font_size: number;
  text_color: string;
  show_fps: boolean;
  show_1pct: boolean;
  show_01pct: boolean;
  show_graph: boolean;
  show_cpu: boolean;
  show_cpu_temp: boolean;
  show_cpu_power: boolean;
  show_gpu: boolean;
  show_gpu_temp: boolean;
  show_gpu_power: boolean;
  show_ram: boolean;
  rtss_shm: boolean;
  cpu_temp_source: "auto" | "acpi";
  hotkey_toggle: string;
  hotkey_quit: string;
  hotkey_panel: string;
  ini_path?: string;
}

const DEFAULTS: OverlayConfig = {
  pos_x: 12,
  pos_y: 12,
  anchor: "top-left",
  bg: "translucent",
  layout: "single",
  font_size: 15,
  text_color: "FFFFFF",
  show_fps: true,
  show_1pct: true,
  show_01pct: true,
  show_graph: false,
  show_cpu: true,
  show_cpu_temp: true,
  show_cpu_power: true,
  show_gpu: true,
  show_gpu_temp: true,
  show_gpu_power: true,
  show_ram: true,
  rtss_shm: true,
  cpu_temp_source: "auto",
  hotkey_toggle: "ctrl+alt+o",
  hotkey_quit: "ctrl+alt+q",
  hotkey_panel: "ctrl+alt+p",
};

const ANCHORS: AnchorKey[] = [
  "top-left",
  "top-center",
  "top-right",
  "middle-left",
  "middle-center",
  "middle-right",
  "bottom-left",
  "bottom-center",
  "bottom-right",
];

const COLOR_SWATCHES = ["FFFFFF", "FF5A70", "4ADE80", "67E8F9", "FCD34D", "A78BFA"];

const COPY = {
  en: {
    title: "X1T Overlay",
    sub: "Always-on-top PresentMon OSD — configure layout, metrics, sensors, and hotkeys.",
    running: "Running",
    stopped: "Stopped",
    start: "Start Overlay",
    startPanel: "Start + Panel",
    stop: "Stop",
    save: "Save Config",
    saveRestart: "Save & Restart",
    reset: "Reset",
    revealIni: "Open INI",
    saved: "Saved x1t-overlay.ini",
    switchedProfile: "Switched to {name} and updated x1t-overlay.ini.",
    switchedProfileRestart: "Switched to {name}. Click Save & Restart to reload live OSD.",
    preview: "Live Preview",
    anchor: "Screen Anchor & Offset",
    style: "Appearance",
    layout: "Layout",
    single: "Single line",
    multiline: "Multiline",
    bg: "Backdrop",
    translucent: "Translucent",
    solid: "Solid",
    none: "None",
    fontSize: "Font size",
    textColor: "Text color",
    metrics: "Metrics (11 toggles)",
    sensors: "Sensors & Integration",
    rtss: "Publish RTSSSharedMemoryV2 (MSI AB / HWiNFO / CapFrameX)",
    cpuTemp: "CPU temp source",
    tempAuto: "Auto (HWiNFO)",
    tempAcpi: "ACPI Zone",
    hotkeys: "Hotkeys",
    hkToggle: "Toggle OSD",
    hkPanel: "Toggle Settings panel",
    hkQuit: "Quit Overlay",
    noteTitle: "Safety & capture notes",
    noteBody:
      "Triggers UAC for PresentMon ETW capture. Does not inject into games (anti-cheat safe), works on borderless/windowed games, and continues running if X1T Hub closes.",
  },
  th: {
    title: "X1T Overlay",
    sub: "OSD แสดง FPS, 1% low, CPU/GPU และ RAM ผ่าน PresentMon พร้อมตัวแก้ไขค่า x1t-overlay.ini",
    running: "กำลังทำงาน",
    stopped: "หยุดอยู่",
    start: "เปิด Overlay",
    startPanel: "เปิด + Panel",
    stop: "ปิด Overlay",
    save: "บันทึกค่า",
    saveRestart: "บันทึก & รีสตาร์ท OSD",
    reset: "รีเซ็ต",
    revealIni: "เปิดไฟล์ INI",
    saved: "บันทึก x1t-overlay.ini แล้ว",
    switchedProfile: "สลับไปโปรไฟล์ {name} และอัปเดต x1t-overlay.ini แล้ว",
    switchedProfileRestart: "สลับไปโปรไฟล์ {name} แล้ว กด บันทึก & รีสตาร์ท OSD เพื่ออัปเดตหน้าจอ",
    preview: "ตัวอย่าง OSD",
    anchor: "ตำแหน่งมุมจอและระยะห่าง",
    style: "รูปแบบการแสดงผล",
    layout: "จัดวางบรรทัด",
    single: "บรรทัดเดียว",
    multiline: "หลายบรรทัด",
    bg: "พื้นหลัง",
    translucent: "โปร่งแสง",
    solid: "ทึบ",
    none: "โปร่งใส",
    fontSize: "ขนาดตัวอักษร",
    textColor: "สีข้อความ",
    metrics: "ค่าที่แสดงผล (11 รายการ)",
    sensors: "เซนเซอร์และการเชื่อมต่อ",
    rtss: "เปิด RTSSSharedMemoryV2 (แชร์ค่าให้ MSI AB / HWiNFO / CapFrameX)",
    cpuTemp: "แหล่งอุณหภูมิ CPU",
    tempAuto: "Auto (HWiNFO)",
    tempAcpi: "ACPI Zone",
    hotkeys: "คีย์ลัด",
    hkToggle: "ซ่อน / แสดง OSD",
    hkPanel: "เปิด / ปิดหน้าต่าง Panel",
    hkQuit: "ปิด Overlay",
    noteTitle: "ข้อควรรู้",
    noteBody:
      "ต้องกดยืนยัน Admin (UAC) เพื่อให้ PresentMon วัดเฟรม ไม่ inject เข้าเกม (ปลอดภัยต่อ anti-cheat) รองรับ Borderless/Windowed และทำงานต่อได้แม้ปิด X1T Hub",
  },
} as const;

function previewAlign(anchor: AnchorKey): string {
  const map: Record<AnchorKey, string> = {
    "top-left": "items-start justify-start",
    "top-center": "items-start justify-center",
    "top-right": "items-start justify-end",
    "middle-left": "items-center justify-start",
    "middle-center": "items-center justify-center",
    "middle-right": "items-center justify-end",
    "bottom-left": "items-end justify-start",
    "bottom-center": "items-end justify-center",
    "bottom-right": "items-end justify-end",
  };
  return map[anchor];
}

export function OverlayTab({
  lang,
  active,
  onStatusChange,
}: {
  lang: Lang;
  active: boolean;
  onStatusChange?: (running: boolean) => void;
}) {
  const t = COPY[lang];
  const [running, setRunning] = useState(false);
  const [cfg, setCfg] = useState<OverlayConfig>(DEFAULTS);
  const [posXInput, setPosXInput] = useState(String(DEFAULTS.pos_x));
  const [posYInput, setPosYInput] = useState(String(DEFAULTS.pos_y));
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [profileRefreshKey, setProfileRefreshKey] = useState(0);
  const [openMetrics, setOpenMetrics] = useState(false);
  const [openSensors, setOpenSensors] = useState(false);
  const [openHotkeys, setOpenHotkeys] = useState(false);
  const [openNotes, setOpenNotes] = useState(false);

  useEffect(() => {
    invoke<OverlayConfig>("overlay_get_config")
      .then((loaded) => {
        setCfg((prev) => ({ ...prev, ...loaded }));
        if (typeof loaded.pos_x === "number") setPosXInput(String(loaded.pos_x));
        if (typeof loaded.pos_y === "number") setPosYInput(String(loaded.pos_y));
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    let alive = true;
    const poll = async () => {
      try {
        const res = await invoke<boolean>("overlay_running");
        if (alive) {
          setRunning(res);
          onStatusChange?.(res);
        }
      } catch {}
    };
    poll();
    if (!active) return () => {
      alive = false;
    };
    const id = window.setInterval(poll, 2000);
    return () => {
      alive = false;
      window.clearInterval(id);
    };
  }, [active, onStatusChange]);

  async function launch(panel: boolean) {
    setError(null);
    setNotice(null);
    try {
      await invoke("overlay_start", { panel });
      window.setTimeout(async () => {
        const r = await invoke<boolean>("overlay_running").catch(() => false);
        setRunning(r);
        onStatusChange?.(r);
      }, 700);
    } catch (err) {
      setError(typeof err === "string" ? err : String(err));
    }
  }

  async function stopOverlay() {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await invoke("overlay_stop");
      setRunning(false);
      onStatusChange?.(false);
    } catch (err) {
      setError(typeof err === "string" ? err : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function saveConfig(restart: boolean) {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const saved = await invoke<OverlayConfig>("overlay_save_config", { cfg });
      setCfg((prev) => ({ ...prev, ...saved }));
      if (typeof saved.pos_x === "number") setPosXInput(String(saved.pos_x));
      if (typeof saved.pos_y === "number") setPosYInput(String(saved.pos_y));
      setProfileRefreshKey((k) => k + 1);
      if (restart && running) {
        await invoke("overlay_stop");
        await invoke("overlay_start", { panel: false });
        window.setTimeout(async () => {
          const r = await invoke<boolean>("overlay_running").catch(() => false);
          setRunning(r);
          onStatusChange?.(r);
        }, 700);
      } else {
        setNotice(t.saved);
      }
    } catch (err) {
      setError(typeof err === "string" ? err : String(err));
    } finally {
      setBusy(false);
    }
  }

  const groups: string[] = [];
  const fpsGroup = [
    cfg.show_fps && "FPS 144",
    cfg.show_1pct && "1% 118",
    cfg.show_01pct && "0.1%  96",
  ].filter(Boolean);
  if (fpsGroup.length) groups.push(fpsGroup.join(" "));

  const cpuGroup = [
    cfg.show_cpu && "CPU  42%",
    cfg.show_cpu_temp && "61°C",
    cfg.show_cpu_power && "48W",
  ].filter(Boolean);
  if (cpuGroup.length) groups.push(cpuGroup.join(" "));

  const gpuGroup = [
    cfg.show_gpu && "GPU  84%",
    cfg.show_gpu_temp && "67°C",
    cfg.show_gpu_power && "115W",
  ].filter(Boolean);
  if (gpuGroup.length) groups.push(gpuGroup.join(" "));

  if (cfg.show_ram) groups.push("RAM 14.2/32.0GB 44%");
  const lines = cfg.layout === "multiline" ? groups : [groups.join("  ")];

  const metricChecks: Array<[keyof OverlayConfig, string]> = [
    ["show_fps", "FPS"],
    ["show_1pct", "1% Low"],
    ["show_01pct", "0.1% Low"],
    ["show_graph", "Frametime graph"],
    ["show_cpu", "CPU %"],
    ["show_cpu_temp", "CPU °C"],
    ["show_cpu_power", "CPU W"],
    ["show_gpu", "GPU %"],
    ["show_gpu_temp", "GPU °C"],
    ["show_gpu_power", "GPU W"],
    ["show_ram", "RAM"],
  ];
  const enabledMetricsCount = metricChecks.filter(([key]) => Boolean(cfg[key])).length;
  const sensorsSummary = `${cfg.rtss_shm ? "RTSS" : "Standalone"} · ${
    cfg.cpu_temp_source === "auto" ? "Auto" : "ACPI"
  }`;
  const hotkeysSummary = cfg.hotkey_toggle;

  return (
    <div className="mx-auto max-w-[1560px] space-y-5 p-[var(--x1t-pad)]">
      <header className="flex flex-wrap items-start justify-between gap-3 border-b border-[var(--border)] pb-4 sm:items-end">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h1 className="text-xl font-semibold tracking-tight text-[var(--text)]">{t.title}</h1>
            <span className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[11px] font-medium text-[var(--text2)]">
              NVML Monitor
            </span>
          </div>
          <p className="mt-1 text-sm text-[var(--muted)]">{t.sub}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span
            className={`inline-flex h-9 items-center gap-2 rounded-full border px-3.5 text-xs font-semibold ${
              running
                ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-300"
                : "border-[var(--border)] bg-[var(--surface)] text-[var(--text2)]"
            }`}
          >
            <span
              className={`h-2 w-2 rounded-full ${
                running ? "bg-[var(--success)]" : "bg-[var(--muted)]"
              }`}
            />
            <Activity className="h-3.5 w-3.5" />
            {running ? t.running : t.stopped}
          </span>
          <button
            type="button"
            disabled={running || busy}
            onClick={() => launch(false)}
            className="prism-btn-primary x1t-cta x1t-press inline-flex h-9 items-center gap-1.5 rounded-[10px] bg-[var(--accent)] px-4 text-xs font-semibold text-white transition-[background-color,transform] duration-150 ease-[var(--ease-out)] hover:bg-[var(--accent-hover)] disabled:opacity-45"
          >
            <Play className="h-3.5 w-3.5" />
            {t.start}
          </button>
          <button
            type="button"
            disabled={running || busy}
            onClick={() => launch(true)}
            className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3.5 text-xs font-semibold text-[var(--text)] transition duration-150 ease-[cubic-bezier(0.16,1,0.3,1)] hover:border-[var(--muted)] active:scale-[0.98] disabled:opacity-45"
          >
            <SlidersHorizontal className="h-3.5 w-3.5" />
            {t.startPanel}
          </button>
          <button
            type="button"
            disabled={!running || busy}
            onClick={stopOverlay}
            className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3.5 text-xs font-semibold text-[var(--danger)] transition duration-150 ease-[cubic-bezier(0.16,1,0.3,1)] hover:border-[var(--danger)]/50 active:scale-[0.98] disabled:opacity-40"
          >
            <Square className="h-3.5 w-3.5" />
            {t.stop}
          </button>
        </div>
      </header>

      <OverlayProfilesBar
        lang={lang}
        currentConfig={cfg}
        busy={busy}
        refreshKey={profileRefreshKey}
        onProfileLoaded={(nextCfg, profileName, switched) => {
          setCfg((prev) => ({ ...prev, ...nextCfg }));
          if (typeof nextCfg.pos_x === "number") setPosXInput(String(nextCfg.pos_x));
          if (typeof nextCfg.pos_y === "number") setPosYInput(String(nextCfg.pos_y));
          if (switched) {
            const tpl = running ? t.switchedProfileRestart : t.switchedProfile;
            setNotice(tpl.replace("{name}", profileName));
          }
        }}
        onError={setError}
        onNotice={setNotice}
      />

      {error && (
        <div className="x1t-shake rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-4 py-2.5 text-xs text-[var(--danger)]">
          {error}
        </div>
      )}
      {notice && (
        <div className="rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-4 py-2.5 text-xs text-[var(--success)]">
          {notice}
        </div>
      )}

      <div className="x1t-cq-overlay-grid">
        <div className="min-w-0 space-y-4">
          {/* Live OSD Preview */}
          <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
            <div className="flex items-center justify-between border-b border-[var(--border)] px-4 py-2.5 text-xs">
              <span className="font-semibold text-[var(--text)]">{t.preview}</span>
              <span className="font-mono text-[0.6875rem] tabular-nums text-[var(--muted)]">
                {cfg.anchor} · {cfg.pos_x},{cfg.pos_y}
              </span>
            </div>
            <div
              className={`x1t-checkerboard relative flex h-48 lg:h-56 xl:h-64 w-full overflow-hidden bg-[#0F0F14] p-3.5 ${previewAlign(cfg.anchor)}`}
            >
              <div className="pointer-events-none absolute inset-0 flex items-center justify-center opacity-15">
                <div className="h-6 w-px bg-white" />
                <div className="absolute h-px w-6 bg-white" />
              </div>
              <div
                style={{
                  backgroundColor:
                    cfg.bg === "solid"
                      ? "#08080c"
                      : cfg.bg === "translucent"
                        ? "rgba(11, 11, 13, 0.85)"
                        : "transparent",
                  color: `#${cfg.text_color}`,
                  fontSize: `${Math.min(20, Math.max(11, Math.round(cfg.font_size * 0.82)))}px`,
                }}
                className="relative max-w-full overflow-x-auto rounded-[8px] border border-white/[0.08] px-3 py-1.5 font-mono leading-snug tabular-nums transition-[background-color,color] duration-150 ease-[var(--ease-out)]"
              >
                {lines.map((line, i) => (
                  <div key={i} className="whitespace-pre">
                    {line || "--"}
                  </div>
                ))}
              </div>
            </div>
          </section>

          {/* Anchor & Style */}
          <section className="x1t-cq-overlay-anchor rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
            <div>
              <div className="mb-2 text-xs font-semibold text-[var(--text2)]">{t.anchor}</div>
              <div className="grid grid-cols-3 gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-1.5">
                {ANCHORS.map((a) => (
                  <button
                    key={a}
                    type="button"
                    aria-label={a}
                    onClick={() => setCfg((c) => ({ ...c, anchor: a }))}
                    className={`h-8 rounded-[6px] border text-[0.625rem] font-mono transition ${
                      cfg.anchor === a
                        ? "border-[var(--accent-light)] bg-[var(--accent)] text-white"
                        : "border-transparent bg-[var(--surface)] text-[var(--muted)] hover:text-[var(--text)]"
                    }`}
                  >
                    {a.split("-").map((w) => w[0].toUpperCase()).join("")}
                  </button>
                ))}
              </div>
              <div className="mt-2.5 grid grid-cols-2 gap-2 text-xs">
                <label className="space-y-1">
                  <span className="block text-[0.6875rem] text-[var(--muted)]">X (px)</span>
                  <input
                    type="text"
                    inputMode="numeric"
                    value={posXInput}
                    onChange={(e) => {
                      const raw = e.target.value;
                      setPosXInput(raw);
                      if (/^-?\d+$/.test(raw.trim())) {
                        setCfg((c) => ({ ...c, pos_x: Number(raw.trim()) }));
                      }
                    }}
                    onBlur={() => setPosXInput(String(cfg.pos_x))}
                    className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 tabular-nums text-[var(--text)]"
                  />
                </label>
                <label className="space-y-1">
                  <span className="block text-[0.6875rem] text-[var(--muted)]">Y (px)</span>
                  <input
                    type="text"
                    inputMode="numeric"
                    value={posYInput}
                    onChange={(e) => {
                      const raw = e.target.value;
                      setPosYInput(raw);
                      if (/^-?\d+$/.test(raw.trim())) {
                        setCfg((c) => ({ ...c, pos_y: Number(raw.trim()) }));
                      }
                    }}
                    onBlur={() => setPosYInput(String(cfg.pos_y))}
                    className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 tabular-nums text-[var(--text)]"
                  />
                </label>
              </div>
            </div>

            <div className="min-w-0 space-y-3">
              <div className="text-xs font-semibold text-[var(--text2)]">{t.style}</div>
              <div className="x1t-cq-overlay-style-pair">
                <div className="min-w-0">
                  <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.layout}</div>
                  <div className="grid grid-cols-2 gap-1.5">
                    {(["single", "multiline"] as const).map((l) => (
                      <button
                        key={l}
                        type="button"
                        onClick={() => setCfg((c) => ({ ...c, layout: l }))}
                        className={`h-8 rounded-[8px] border text-xs font-medium transition ${
                          cfg.layout === l
                            ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                            : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)]"
                        }`}
                      >
                        {t[l]}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="min-w-0">
                  <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.bg}</div>
                  <div className="flex flex-wrap gap-1.5">
                    {(["translucent", "solid", "none"] as const).map((b) => (
                      <button
                        key={b}
                        type="button"
                        onClick={() => setCfg((c) => ({ ...c, bg: b }))}
                        className={`h-8 min-w-0 whitespace-nowrap rounded-[8px] border px-2.5 text-xs font-medium transition ${
                          cfg.bg === b
                            ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                            : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)]"
                        }`}
                      >
                        {t[b]}
                      </button>
                    ))}
                  </div>
                </div>
              </div>

              <div className="x1t-cq-overlay-font-pair">
                <div className="min-w-0">
                  <div className="mb-1 flex justify-between text-[0.6875rem] text-[var(--muted)]">
                    <span>{t.fontSize}</span>
                    <span className="tabular-nums text-[var(--text)]">{cfg.font_size} px</span>
                  </div>
                  <input
                    type="range"
                    min={10}
                    max={40}
                    value={cfg.font_size}
                    onChange={(e) => setCfg((c) => ({ ...c, font_size: Number(e.target.value) }))}
                    className="h-8 w-full accent-[var(--accent)]"
                  />
                </div>
                <div className="min-w-0">
                  <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.textColor}</div>
                  <div className="flex flex-wrap items-center gap-2">
                    <input
                      type="text"
                      maxLength={6}
                      value={cfg.text_color}
                      onChange={(e) =>
                        setCfg((c) => ({
                          ...c,
                          text_color: e.target.value.replace(/[^0-9a-fA-F]/g, "").toUpperCase(),
                        }))
                      }
                      className="h-8 w-20 shrink-0 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 font-mono text-xs text-[var(--text)]"
                    />
                    <div className="flex flex-wrap items-center gap-1.5">
                      {COLOR_SWATCHES.map((hex) => (
                        <button
                          key={hex}
                          type="button"
                          aria-label={hex}
                          onClick={() => setCfg((c) => ({ ...c, text_color: hex }))}
                          style={{ backgroundColor: `#${hex}` }}
                          className={`h-5 w-5 shrink-0 rounded-full border border-white/25 ${
                            cfg.text_color === hex ? "ring-2 ring-[var(--accent-light)]" : ""
                          }`}
                        />
                      ))}
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </section>

          {/* 11 Metric Toggles */}
          <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
            <button
              type="button"
              aria-expanded={openMetrics}
              onClick={() => setOpenMetrics((v) => !v)}
              className="flex w-full items-center justify-between gap-2 px-4 py-3 text-left transition-colors hover:bg-[var(--raised)]/50"
            >
              <span className="text-xs font-semibold text-[var(--text2)]">{t.metrics}</span>
              <span className="flex shrink-0 items-center gap-2">
                <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[0.6875rem] tabular-nums text-[var(--muted)]">
                  {enabledMetricsCount} / {metricChecks.length}
                </span>
                <ChevronDown
                  className={`h-3.5 w-3.5 text-[var(--muted)] transition-transform duration-150 ${
                    openMetrics ? "rotate-180" : ""
                  }`}
                />
              </span>
            </button>
            {openMetrics && (
              <div className="x1t-cq-overlay-metrics border-t border-[var(--border)] p-4">
                {metricChecks.map(([key, label]) => (
                  <label
                    key={String(key)}
                    className="flex cursor-pointer items-center gap-2 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2 text-xs text-[var(--text2)]"
                  >
                    <input
                      type="checkbox"
                      checked={Boolean(cfg[key])}
                      onChange={(e) => setCfg((c) => ({ ...c, [key]: e.target.checked }))}
                      className="h-4 w-4 accent-[var(--accent)]"
                    />
                    <span>{label}</span>
                  </label>
                ))}
              </div>
            )}
          </section>
        </div>

        {/* Right Column: Sensors, Hotkeys, Save */}
        <aside className="min-w-0 space-y-4">
          <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
            <button
              type="button"
              aria-expanded={openSensors}
              onClick={() => setOpenSensors((v) => !v)}
              className="flex w-full items-center justify-between gap-2 px-4 py-3 text-left transition-colors hover:bg-[var(--raised)]/50"
            >
              <span className="text-xs font-semibold text-[var(--text2)]">{t.sensors}</span>
              <span className="flex shrink-0 items-center gap-2">
                <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[0.6875rem] text-[var(--muted)]">
                  {sensorsSummary}
                </span>
                <ChevronDown
                  className={`h-3.5 w-3.5 text-[var(--muted)] transition-transform duration-150 ${
                    openSensors ? "rotate-180" : ""
                  }`}
                />
              </span>
            </button>
            {openSensors && (
              <div className="space-y-3 border-t border-[var(--border)] px-4 pb-4 pt-3">
                <label className="flex cursor-pointer items-start gap-2.5 text-xs text-[var(--text2)]">
                  <input
                    type="checkbox"
                    checked={cfg.rtss_shm}
                    onChange={(e) => setCfg((c) => ({ ...c, rtss_shm: e.target.checked }))}
                    className="mt-0.5 h-4 w-4 accent-[var(--accent)]"
                  />
                  <span>{t.rtss}</span>
                </label>
                <div>
                  <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.cpuTemp}</div>
                  <div className="grid grid-cols-2 gap-1.5">
                    {([
                      ["auto", t.tempAuto],
                      ["acpi", t.tempAcpi],
                    ] as const).map(([val, label]) => (
                      <button
                        key={val}
                        type="button"
                        onClick={() => setCfg((c) => ({ ...c, cpu_temp_source: val }))}
                        className={`h-8 rounded-[8px] border text-xs font-medium transition ${
                          cfg.cpu_temp_source === val
                            ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                            : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)]"
                        }`}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            )}
          </section>

          <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
            <button
              type="button"
              aria-expanded={openHotkeys}
              onClick={() => setOpenHotkeys((v) => !v)}
              className="flex w-full items-center justify-between gap-2 px-4 py-3 text-left transition-colors hover:bg-[var(--raised)]/50"
            >
              <span className="flex items-center gap-2 text-xs font-semibold text-[var(--text2)]">
                <Keyboard className="h-3.5 w-3.5 text-[var(--accent-light)]" />
                {t.hotkeys}
              </span>
              <span className="flex shrink-0 items-center gap-2">
                <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 font-mono text-[0.6875rem] text-[var(--muted)]">
                  {hotkeysSummary}
                </span>
                <ChevronDown
                  className={`h-3.5 w-3.5 text-[var(--muted)] transition-transform duration-150 ${
                    openHotkeys ? "rotate-180" : ""
                  }`}
                />
              </span>
            </button>
            {openHotkeys && (
              <div className="space-y-2.5 border-t border-[var(--border)] px-4 pb-4 pt-3">
                {(
                  [
                    ["hotkey_toggle", t.hkToggle],
                    ["hotkey_panel", t.hkPanel],
                    ["hotkey_quit", t.hkQuit],
                  ] as const
                ).map(([key, label]) => (
                  <label key={key} className="block space-y-1 text-xs">
                    <span className="text-[0.6875rem] text-[var(--muted)]">{label}</span>
                    <input
                      type="text"
                      value={cfg[key]}
                      onChange={(e) => setCfg((c) => ({ ...c, [key]: e.target.value }))}
                      className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 font-mono text-xs text-[var(--text)]"
                    />
                  </label>
                ))}
              </div>
            )}
          </section>

          <section className="space-y-2 rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
            <button
              type="button"
              disabled={busy}
              onClick={() => saveConfig(false)}
              className="prism-btn-primary x1t-cta x1t-press inline-flex h-10 w-full items-center justify-center gap-2 rounded-[10px] bg-[var(--accent)] text-xs font-semibold text-white transition-[background-color,transform] duration-150 ease-[var(--ease-out)] hover:bg-[var(--accent-hover)] disabled:opacity-50"
            >
              <Save className="h-3.5 w-3.5" />
              {t.save}
            </button>
            {running && (
              <button
                type="button"
                disabled={busy}
                onClick={() => saveConfig(true)}
                className="inline-flex h-9 w-full items-center justify-center gap-2 rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-xs font-semibold text-[var(--accent-light)] transition active:scale-[0.98] disabled:opacity-50"
              >
                {t.saveRestart}
              </button>
            )}
            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setCfg((c) => ({ ...DEFAULTS, ini_path: c.ini_path }));
                  setPosXInput(String(DEFAULTS.pos_x));
                  setPosYInput(String(DEFAULTS.pos_y));
                }}
                className="inline-flex h-9 items-center justify-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] text-xs text-[var(--text2)] transition hover:border-[var(--muted)] active:scale-[0.98]"
              >
                <RotateCcw className="h-3.5 w-3.5" />
                {t.reset}
              </button>
              <button
                type="button"
                disabled={!cfg.ini_path}
                onClick={() => {
                  if (!cfg.ini_path) return;
                  void invoke("reveal_file", { path: cfg.ini_path }).catch((err) =>
                    setError(typeof err === "string" ? err : String(err))
                  );
                }}
                className="inline-flex h-9 items-center justify-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] text-xs text-[var(--text2)] transition hover:border-[var(--muted)] active:scale-[0.98] disabled:opacity-40"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                {t.revealIni}
              </button>
            </div>
          </section>

          <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
            <button
              type="button"
              aria-expanded={openNotes}
              onClick={() => setOpenNotes((v) => !v)}
              className="flex w-full items-center justify-between gap-2 px-4 py-3 text-left transition-colors hover:bg-[var(--raised)]/50"
            >
              <span className="flex items-center gap-2 text-xs font-semibold text-[var(--text2)]">
                <ShieldCheck className="h-3.5 w-3.5 text-[var(--accent-light)]" />
                {t.noteTitle}
              </span>
              <ChevronDown
                className={`h-3.5 w-3.5 text-[var(--muted)] transition-transform duration-150 ${
                  openNotes ? "rotate-180" : ""
                }`}
              />
            </button>
            {openNotes && (
              <div className="border-t border-[var(--border)] px-4 pb-4 pt-3 text-xs leading-relaxed text-[var(--muted)]">
                <p>{t.noteBody}</p>
              </div>
            )}
          </section>
        </aside>
      </div>
    </div>
  );
}
