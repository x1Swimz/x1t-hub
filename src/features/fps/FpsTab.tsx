"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Copy,
  Eye,
  FileVideo,
  FolderOpen,
  History,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
  Trash2,
  Upload,
  X,
  XCircle,
} from "lucide-react";
import { isPatchableVideoFile } from "@/features/hub/autoQueue";
import { recordFpsPatchRun } from "@/features/hub/feedbackLoop";
import { useHandoff } from "@/features/hub/handoff";
import { getTauri, invoke, listen, type HazeMode } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";

type StrategyId =
  | "zilem-mobile"
  | "x1t-haze"
  | "zilem-v3"
  | "zilem"
  | "tiktok-ts-remux"
  | "tiktok-ts-1080"
  | "tiktok-ts"
  | "bxd-mobile"
  | "bxd-pc"
  | "bxd-hybrid"
  | "bxd-clean"
  | "x1t-bxd"
  | "bxd-experimental"
  | "v4-forensic"
  | "direct-atom"
  | "ffmpeg-copy";

type PlatformProfileId = "tiktok" | "instagram" | "youtube" | "generic";
type ItemStatus = "queued" | "patching" | "done" | "error";

interface ProbeFile {
  path: string;
  codec: string;
  width: number;
  height: number;
  fps: number;
  duration_s: number;
  timescale: number;
  has_audio: boolean;
  audio_codec: string | null;
  bit_rate: number | null;
}

interface ScoreCheck {
  id: string;
  label: string;
  status: "pass" | "warning" | "error" | "unknown";
  detail: string;
}

interface ProbeBundle {
  probe?: { ok: boolean; file?: ProbeFile };
  score?: { ok: boolean; profile: string; status: string; score: number; checks?: ScoreCheck[] };
}

interface QueueFile {
  path: string;
  status: ItemStatus;
  probing?: boolean;
  probe?: ProbeFile;
  score?: { score: number; status: string; checks?: ScoreCheck[] };
  output?: string | null;
  error?: string | null;
  progress?: number;
  stage?: string;
}

interface FpsPatchResponse {
  ok: boolean;
  files?: Array<{ input: string; ok: boolean; output: string | null; error: string | null }>;
}

interface HistoryRecord {
  job_id: string;
  timestamp: string;
  src: string;
  output: string;
  backup: string | null;
  timescale: number;
  strategy: string;
  platform_profile: string;
  rolled_back: boolean;
}

interface WatchEventPayload {
  kind: "queued" | "patching" | "done" | "error";
  path: string;
  output?: string;
  error?: string;
}

interface WatcherStatus {
  enabled: boolean;
  folder: string;
  active: boolean;
  error?: string | null;
}

interface TikTokStudioResult {
  opened: boolean;
  url: string;
  copiedPath?: string | null;
}

const PRIMARY_STRATEGIES: Array<{ id: StrategyId; label: string; descEn: string; descTh: string }> = [
  {
    id: "x1t-haze",
    label: "X1T Haze",
    descEn: "2-pass x264 16.6 Mbps (16617k), 60fps, clean AAC 164k",
    descTh: "2-pass x264 16.6 Mbps (16617k), 60fps, เสียง AAC 164k (ค่าเริ่มต้น)",
  },
  {
    id: "zilem",
    label: "X1T Zilem",
    descEn: "Single-audio Zilem container (no re-encode)",
    descTh: "คอนเทนเนอร์ Zilem ไม่เข้ารหัสใหม่",
  },
  {
    id: "x1t-bxd",
    label: "X1T BXD",
    descEn: "Dual-audio non-faststart container",
    descTh: "คอนเทนเนอร์ BXD เสียงคู่ (ไม่เข้ารหัสใหม่)",
  },
];

const EXTRA_STRATEGIES: Array<{ id: StrategyId; label: string }> = [
  { id: "zilem-mobile", label: "X1T Zilem Mobile (Tail Patch)" },
  { id: "zilem-v3", label: "X1T 1080p (Reference Zilem)" },
  { id: "tiktok-ts-remux", label: "X1T 720p (MPEG-TS copy)" },
  { id: "tiktok-ts-1080", label: "X1T 1080p Re-encode (MF TS)" },
  { id: "tiktok-ts", label: "X1T 60fps TS (Source res)" },
  { id: "bxd-mobile", label: "X1T For Mobile (BXD)" },
  { id: "bxd-pc", label: "X1T For PC (BXD)" },
  { id: "bxd-hybrid", label: "X1T Hybrid (BXD)" },
  { id: "bxd-clean", label: "X1T Clean (BXD)" },
  { id: "bxd-experimental", label: "Experimental X1T" },
  { id: "v4-forensic", label: "Method V4 Forensic Lossless" },
  { id: "direct-atom", label: "Method V3 Direct Atom" },
  { id: "ffmpeg-copy", label: "FFmpeg Stream Copy" },
];

const PROFILES: Array<{ id: PlatformProfileId; label: string }> = [
  { id: "tiktok", label: "TikTok" },
  { id: "instagram", label: "Instagram Reels" },
  { id: "youtube", label: "YouTube Shorts" },
  { id: "generic", label: "Basic" },
];

const VIDEO_EXT = /\.(mp4|mov|m4v|mkv)$/i;

const COPY = {
  en: {
    title: "FPS Patcher Studio",
    sub: "Probe container readiness, auto-fix incompatible codecs like AV1, and batch-patch cleanly.",
    preset: "Preset",
    moreStrategies: "All strategies",
    fpsTiming: "Target FPS & Timescale",
    custom: "Custom",
    preflight: "Smart Pre-flight & Remediation",
    fixCodec: "Auto-convert non-H.264 (AV1 / HEVC / VP9)",
    normAudio: "Normalize audio to AAC 48 kHz stereo",
    fixVfr: "Convert VFR to constant frame rate (CFR)",
    capBitrate: "Cap bitrate",
    capRes: "Cap resolution to platform limit",
    tagBt709: "Tag untagged SDR as Rec.709",
    scrubMeta: "Scrub container metadata",
    output: "Output & Platform Profile",
    profile: "Platform check",
    outFolder: "Output folder",
    sameAsSource: "Same folder as source",
    chooseFolder: "Change",
    reset: "Source",
    template: "Filename template",
    overwrite: "Overwrite existing outputs",
    automation: "Watch Folder & Explorer",
    watchEnable: "Auto-patch new videos in Watch folder",
    watchFolder: "Watch folder (input)",
    watchUnset: "Select input folder",
    watchActive: "Watching",
    watchRoute: "Output",
    explorerMenu: 'Add "Quick Patch with X1T" to Explorer right-click menu',
    explorerOn: 'Added "Quick Patch with X1T" to Explorer right-click menu.',
    explorerOff: 'Removed "Quick Patch with X1T" from Explorer right-click menu.',
    tiktokStudio: "TikTok Studio",
    uploadTikTok: "Upload",
    tiktokOpenedWithFile: 'Opened TikTok Studio · Copied "{name}" to clipboard (Ctrl+V in file picker or drag from folder).',
    tiktokOpened: "Opened TikTok Studio upload page in default browser.",
    ctxPatch: "Patch now",
    ctxUpload: "Upload to TikTok Studio",
    ctxReveal: "Reveal in Explorer",
    ctxCopy: "Copy path",
    ctxRemove: "Remove from queue",
    copiedPath: "Copied path to clipboard.",
    dropTitle: "Drop videos here or choose files",
    dropSub: "Supports .mp4, .mov, .m4v, .mkv · Auto-probes codec, FPS, and platform score",
    choose: "Choose files",
    run: "Run Patch",
    running: "Patching...",
    clear: "Clear",
    probeAll: "Re-probe",
    history: "History",
    undoLast: "Undo last",
    empty: "Queue is empty. Drop a video above to inspect and patch.",
    reveal: "Reveal",
    patchOne: "Patch",
    queued: "Queued",
    patching: "Patching",
    done: "Done",
    error: "Failed",
    av1Notice: "Auto-convert to H.264 active",
    av1Warn: "Requires H.264 (enable Auto-convert)",
    noHistory: "No patch history recorded yet.",
    undoBtn: "Undo",
    rolledBack: "Rolled back",
    syncStudio: "Save defaults to Studio",
    synced: "Saved to FPS Patcher Studio config.",
  },
  th: {
    title: "FPS Patcher Studio",
    sub: "ตรวจสเปกไฟล์ แปลงโคเดกที่ไม่รองรับเช่น AV1 อัตโนมัติ และแพตช์ความเร็วเฟรมทีละไฟล์",
    preset: "พรีเซ็ต",
    moreStrategies: "กลยุทธ์ทั้งหมด",
    fpsTiming: "Target FPS และ Timescale",
    custom: "กำหนดเอง",
    preflight: "แก้ไขไฟล์อัตโนมัติ (Pre-flight)",
    fixCodec: "แปลงวิดีโอที่ไม่ใช่ H.264 (AV1 / HEVC / VP9) อัตโนมัติ",
    normAudio: "แปลงเสียงเป็น AAC 48 kHz สเตอริโอ",
    fixVfr: "แปลงเฟรมไม่คงที่ (VFR) เป็น CFR",
    capBitrate: "จำกัดบิตเรต",
    capRes: "ย่อความละเอียดไม่ให้เกินลิมิตแพลตฟอร์ม",
    tagBt709: "แท็กสี SDR เป็น Rec.709",
    scrubMeta: "ลบ metadata ในคอนเทนเนอร์",
    output: "ไฟล์ผลลัพธ์และโปรไฟล์แพลตฟอร์ม",
    profile: "โปรไฟล์เช็กความพร้อม",
    outFolder: "โฟลเดอร์บันทึก",
    sameAsSource: "โฟลเดอร์เดียวกับต้นฉบับ",
    chooseFolder: "เลือกโฟลเดอร์",
    reset: "ใช้ต้นทาง",
    template: "รูปแบบชื่อไฟล์",
    overwrite: "เขียนทับไฟล์เดิม (ปิด = เปลี่ยนชื่ออัตโนมัติ)",
    automation: "เฝ้าโฟลเดอร์และเมนูคลิกขวา",
    watchEnable: "ตรวจจับโฟลเดอร์นำเข้าและแพตช์อัตโนมัติ",
    watchFolder: "โฟลเดอร์นำเข้า (Watch folder)",
    watchUnset: "เลือกโฟลเดอร์นำเข้า",
    watchActive: "กำลังเฝ้าดู",
    watchRoute: "ส่งออกที่",
    explorerMenu: 'เพิ่ม "Quick Patch with X1T" ในเมนูคลิกขวา Explorer',
    explorerOn: 'เพิ่ม "Quick Patch with X1T" ในเมนูคลิกขวา Explorer แล้ว',
    explorerOff: 'นำ "Quick Patch with X1T" ออกจากเมนูคลิกขวา Explorer แล้ว',
    tiktokStudio: "TikTok Studio",
    uploadTikTok: "อัปโหลด",
    tiktokOpenedWithFile: 'เปิด TikTok Studio แล้ว · คัดลอก "{name}" ลงคลิปบอร์ด (กด Ctrl+V ในหน้าเลือกไฟล์ หรือลากจากโฟลเดอร์)',
    tiktokOpened: "เปิดหน้าอัปโหลด TikTok Studio ในเบราว์เซอร์แล้ว",
    ctxPatch: "แพตช์ไฟล์นี้",
    ctxUpload: "อัปโหลดไป TikTok Studio",
    ctxReveal: "เปิดใน Explorer",
    ctxCopy: "คัดลอก Path",
    ctxRemove: "ลบออกจากคิว",
    copiedPath: "คัดลอก Path แล้ว",
    dropTitle: "ลากวิดีโอมาวางที่นี่ หรือกดเลือกไฟล์",
    dropSub: "รองรับ .mp4, .mov, .m4v, .mkv · ตรวจ codec, FPS และคะแนนอัตโนมัติ",
    choose: "เลือกไฟล์",
    run: "เริ่ม Patch",
    running: "กำลังทำงาน...",
    clear: "ล้างคิว",
    probeAll: "สแกนซ้ำ",
    history: "ประวัติ",
    undoLast: "ย้อนกลับล่าสุด",
    empty: "ยังไม่มีไฟล์ในคิว ลากวิดีโอมาวางด้านบนเพื่อตรวจสเปกและแพตช์",
    reveal: "เปิดโฟลเดอร์",
    patchOne: "แพตช์",
    queued: "รอคิว",
    patching: "กำลังทำ",
    done: "เสร็จแล้ว",
    error: "ล้มเหลว",
    av1Notice: "จะแปลงเป็น H.264 อัตโนมัติ",
    av1Warn: "ต้องใช้ H.264 (เปิดแปลงโคเดกอัตโนมัติ)",
    noHistory: "ยังไม่มีประวัติการแพตช์",
    undoBtn: "กู้คืน",
    rolledBack: "ย้อนกลับแล้ว",
    syncStudio: "บันทึกเป็นค่าเริ่มต้นของ Studio",
    synced: "บันทึกการตั้งค่าลง FPS Patcher Studio แล้ว",
  },
} as const;

export function FpsTab({ lang, active = true }: { lang: Lang; active?: boolean }) {
  const t = COPY[lang];
  const activeRef = useRef(active);
  activeRef.current = active;
  const [strategy, setStrategy] = useState<StrategyId>("x1t-haze");
  const [hazeMode, setHazeMode] = useState<HazeMode>("cpu-2pass");
  const [lastHazeEncoder, setLastHazeEncoder] = useState<"nvenc" | "cpu-2pass">("cpu-2pass");
  const [showAllStrategies, setShowAllStrategies] = useState(false);
  const [fpsMode, setFpsMode] = useState<"60" | "120" | "custom">("60");
  const [customTimescale, setCustomTimescale] = useState(90000);
  const [profile, setProfile] = useState<PlatformProfileId>("tiktok");

  const [fixCodec, setFixCodec] = useState(false);
  const [normalizeAudio, setNormalizeAudio] = useState(false);
  const [fixVfr, setFixVfr] = useState(false);
  const [capBitrate, setCapBitrate] = useState(false);
  const [bitrateMbps, setBitrateMbps] = useState(16);
  const [capResolution, setCapResolution] = useState(false);
  const [tagBt709, setTagBt709] = useState(false);
  const [scrubMetadata, setScrubMetadata] = useState(false);

  const [outputDir, setOutputDir] = useState("");
  const [template, setTemplate] = useState("");
  const [overwrite, setOverwrite] = useState(false);

  const [watchEnabled, setWatchEnabled] = useState(false);
  const [watchDir, setWatchDir] = useState("");
  const [watchActive, setWatchActive] = useState(false);
  const [explorerMenu, setExplorerMenu] = useState(false);

  const [items, setItems] = useState<QueueFile[]>([]);
  const [running, setRunning] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const [history, setHistory] = useState<HistoryRecord[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [openPreflight, setOpenPreflight] = useState(false);
  const [openOutput, setOpenOutput] = useState(false);
  const [openAutomation, setOpenAutomation] = useState(false);
  const [ctxMenu, setCtxMenu] = useState<{ x: number; y: number; item: QueueFile } | null>(null);
  const profileRef = useRef<PlatformProfileId>(profile);
  profileRef.current = profile;

  const isKnownStrategy = (val: string): val is StrategyId =>
    PRIMARY_STRATEGIES.some((s) => s.id === val) ||
    EXTRA_STRATEGIES.some((s) => s.id === val);

  useEffect(() => {
    invoke<Record<string, unknown>>("fps_get_settings")
      .then((s) => {
        if (typeof s.strategy === "string" && isKnownStrategy(s.strategy)) {
          setStrategy(s.strategy);
        }
        if (s.last_preset === "120 FPS") setFpsMode("120");
        else if (s.last_preset === "60 FPS") setFpsMode("60");
        else if (typeof s.last_preset === "string" && s.last_preset) setFpsMode("custom");
        if (typeof s.custom_timescale === "number" && s.custom_timescale > 0) {
          setCustomTimescale(s.custom_timescale);
        }
        if (
          typeof s.platform_profile === "string" &&
          PROFILES.some((p) => p.id === s.platform_profile)
        ) {
          setProfile(s.platform_profile as PlatformProfileId);
        }
        if (typeof s.output_dir === "string") setOutputDir(s.output_dir);
        if (s.use_filename_template === true && typeof s.filename_template === "string") {
          setTemplate(s.filename_template);
        }
        if (typeof s.bitrate_target_mbps === "number") setBitrateMbps(s.bitrate_target_mbps);
        if (typeof s.auto_normalize_audio === "boolean") setNormalizeAudio(s.auto_normalize_audio);
        if (typeof s.auto_fix_codec === "boolean") setFixCodec(s.auto_fix_codec);
        if (typeof s.auto_cap_bitrate === "boolean") setCapBitrate(s.auto_cap_bitrate);
        if (typeof s.auto_fix_vfr === "boolean") setFixVfr(s.auto_fix_vfr);
        if (typeof s.auto_cap_resolution === "boolean") setCapResolution(s.auto_cap_resolution);
        if (typeof s.fix_color_tag === "boolean") setTagBt709(s.fix_color_tag);
        if (typeof s.scrub_metadata === "boolean") setScrubMetadata(s.scrub_metadata);
        if (typeof s.overwrite === "boolean") setOverwrite(s.overwrite);
        if (typeof s.watch_folder === "string") setWatchDir(s.watch_folder);
        if (typeof s.watch_folder_enabled === "boolean") setWatchEnabled(s.watch_folder_enabled);
        if (typeof s.explorer_menu === "boolean") setExplorerMenu(s.explorer_menu);
      })
      .catch(() => {});

    invoke<WatcherStatus>("fps_watcher_status")
      .then((ws) => {
        setWatchActive(Boolean(ws.active));
        if (typeof ws.enabled === "boolean") setWatchEnabled(ws.enabled);
        if (typeof ws.folder === "string" && ws.folder) setWatchDir(ws.folder);
      })
      .catch(() => {});

    invoke<boolean>("fps_explorer_menu_status")
      .then((installed) => setExplorerMenu(Boolean(installed)))
      .catch(() => {});
  }, []);

  const probeItem = useCallback(
    async (filePath: string, prof: PlatformProfileId) => {
      setItems((prev) =>
        prev.map((it) => (it.path === filePath ? { ...it, probing: true } : it))
      );
      try {
        const res = await invoke<ProbeBundle>("fps_probe", {
          path: filePath,
          profile: prof,
        });
        setItems((prev) =>
          prev.map((it) =>
            it.path === filePath
              ? {
                  ...it,
                  probing: false,
                  probe: res.probe?.file,
                  score: res.score
                    ? {
                        score: res.score.score,
                        status: res.score.status,
                        checks: res.score.checks,
                      }
                    : undefined,
                }
              : it
          )
        );
      } catch {
        setItems((prev) =>
          prev.map((it) => (it.path === filePath ? { ...it, probing: false } : it))
        );
      }
    },
    []
  );

  const enqueuePaths = useCallback(
    (paths: string[]) => {
      const valid = paths.filter((p) => VIDEO_EXT.test(p));
      if (valid.length === 0) return;
      const addedPaths: string[] = [];
      setItems((prev) => {
        const seen = new Set(prev.map((i) => i.path.toLowerCase()));
        const added: QueueFile[] = [];
        for (const p of valid) {
          if (!seen.has(p.toLowerCase())) {
            seen.add(p.toLowerCase());
            added.push({ path: p, status: "queued", probing: true });
            addedPaths.push(p);
          }
        }
        return [...prev, ...added];
      });
      for (const p of addedPaths) {
        void probeItem(p, profileRef.current);
      }
    },
    [probeItem]
  );

  useHandoff("fps", (payload) => {
    if (!payload.filePath || !isPatchableVideoFile(payload.filePath)) return;
    if (
      payload.suggestedProfile &&
      PROFILES.some((p) => p.id === payload.suggestedProfile)
    ) {
      const nextProfile = payload.suggestedProfile as PlatformProfileId;
      profileRef.current = nextProfile;
      setProfile(nextProfile);
    }
    enqueuePaths([payload.filePath]);
    const fileName = payload.filePath.split(/[/\\]/).pop() || payload.filePath;
    setNotice(
      lang === "th"
        ? `รับวิดีโอเข้าคิวจาก Downloader แล้ว: ${fileName}`
        : `Queued from Downloader: ${fileName}`
    );
  });

  useEffect(() => {
    const tauri = getTauri();
    if (!tauri) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;

    const handlePayload = (payload: { type: string; paths?: string[] }) => {
      if (!activeRef.current) return;
      if (payload.type === "over" || payload.type === "enter") setDragOver(true);
      else if (payload.type === "leave") setDragOver(false);
      else if (payload.type === "drop") {
        setDragOver(false);
        if (Array.isArray(payload.paths)) enqueuePaths(payload.paths);
      }
    };

    const setup = async () => {
      if (tauri.webview?.getCurrentWebview) {
        unlisten = await tauri.webview
          .getCurrentWebview()
          .onDragDropEvent((e) => handlePayload(e.payload));
      } else if (tauri.event?.listen) {
        unlisten = await tauri.event.listen("tauri://drag-drop", (e) => {
          if (activeRef.current && Array.isArray(e.payload?.paths)) enqueuePaths(e.payload.paths);
        });
      }
      if (cancelled && unlisten) unlisten();
    };
    setup().catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [enqueuePaths]);

  useEffect(() => {
    if (!ctxMenu) return;
    const close = () => setCtxMenu(null);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("scroll", close, true);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("keydown", onKey);
    };
  }, [ctxMenu]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    listen<{ path: string; percent: number; stage?: string }>("x1t:fps-progress", (ev) => {
      if (!ev?.path || !Number.isFinite(ev.percent)) return;
      const pct = Math.max(0, Math.min(100, ev.percent));
      setItems((prev) =>
        prev.map((it) =>
          it.path.toLowerCase() === ev.path.toLowerCase() && it.status === "patching"
            ? { ...it, progress: pct, stage: ev.stage || it.stage }
            : it
        )
      );
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    listen<WatchEventPayload>("fps://watch-event", (ev) => {
      if (!ev?.path) return;
      const fileName = ev.path.split(/[/\\]/).pop() || ev.path;
      setItems((prev) => {
        const exists = prev.some((i) => i.path.toLowerCase() === ev.path.toLowerCase());
        const nextStatus: ItemStatus =
          ev.kind === "patching"
            ? "patching"
            : ev.kind === "done"
              ? "done"
              : ev.kind === "error"
                ? "error"
                : "queued";
        if (!exists) {
          return [
            ...prev,
            {
              path: ev.path,
              status: nextStatus,
              probing: ev.kind === "queued",
              output: ev.output ?? null,
              error: ev.error ?? null,
            },
          ];
        }
        return prev.map((it) =>
          it.path.toLowerCase() === ev.path.toLowerCase()
            ? {
                ...it,
                status: nextStatus,
                output: ev.output ?? it.output,
                error: ev.kind === "error" ? ev.error || "Patch failed" : null,
              }
            : it
        );
      });
      if (ev.kind === "queued") {
        void probeItem(ev.path, profileRef.current);
      } else if (ev.kind === "done") {
        const outName = ev.output?.split(/[/\\]/).pop() || fileName;
        setNotice(`Watch: ${fileName} → ${outName}`);
      } else if (ev.kind === "error") {
        setNotice(`Watch error (${fileName}): ${ev.error || "Patch failed"}`);
      }
    })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [probeItem]);

  function buildSettingsPatch(overrides?: Record<string, unknown>) {
    const trimmedTpl = template.trim();
    return {
      strategy,
      last_preset: fpsMode === "120" ? "120 FPS" : fpsMode === "custom" ? "Custom" : "60 FPS",
      custom_timescale: Math.max(1, customTimescale),
      output_dir: outputDir,
      filename_template: trimmedTpl || "{name}_{fps}fps",
      use_filename_template: Boolean(trimmedTpl),
      bitrate_target_mbps: bitrateMbps,
      auto_normalize_audio: normalizeAudio,
      auto_fix_codec: fixCodec,
      auto_fix_vfr: fixVfr,
      auto_cap_bitrate: capBitrate,
      auto_cap_resolution: capResolution,
      fix_color_tag: tagBt709,
      scrub_metadata: scrubMetadata,
      overwrite,
      platform_profile: profile,
      watch_folder_enabled: watchEnabled,
      watch_folder: watchDir,
      explorer_menu: explorerMenu,
      ...overrides,
    };
  }

  async function syncWatch(nextEnabled: boolean, nextDir: string) {
    setNotice(null);
    try {
      await invoke("fps_set_settings", {
        patch: buildSettingsPatch({
          watch_folder_enabled: nextEnabled,
          watch_folder: nextDir,
        }),
      });
      const ws = await invoke<WatcherStatus>("fps_watcher_sync", {
        enabled: nextEnabled,
        folder: nextDir,
      });
      setWatchEnabled(nextEnabled);
      setWatchDir(nextDir);
      setWatchActive(Boolean(ws.active));
    } catch (err) {
      setWatchActive(false);
      setNotice(typeof err === "string" ? err : String(err));
    }
  }

  async function onToggleWatch(next: boolean) {
    if (next && !watchDir.trim()) {
      const picked = await invoke<string | null>("pick_folder", { current: null });
      if (!picked) return;
      await syncWatch(true, picked);
      return;
    }
    await syncWatch(next, watchDir);
  }

  async function onPickWatchDir() {
    const picked = await invoke<string | null>("pick_folder", {
      current: watchDir || null,
    });
    if (picked) {
      await syncWatch(watchEnabled, picked);
    }
  }

  async function onToggleExplorerMenu(next: boolean) {
    setNotice(null);
    try {
      const applied = await invoke<boolean>("fps_explorer_menu_set", { enabled: next });
      setExplorerMenu(Boolean(applied));
      await invoke("fps_set_settings", {
        patch: { explorer_menu: Boolean(applied) },
      }).catch(() => {});
      setNotice(applied ? t.explorerOn : t.explorerOff);
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  }

  async function openTikTokStudio(targetPath?: string | null) {
    setNotice(null);
    try {
      const res = await invoke<TikTokStudioResult>("open_tiktok_studio", {
        path: targetPath ?? null,
      });
      if (res.copiedPath) {
        const name = res.copiedPath.split(/[/\\]/).pop() || res.copiedPath;
        setNotice(t.tiktokOpenedWithFile.replace("{name}", name));
      } else {
        setNotice(t.tiktokOpened);
      }
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  }

  async function onPickFiles() {
    const picked = await invoke<string[] | null>("pick_videos");
    if (picked?.length) enqueuePaths(picked);
  }

  async function onPickOutDir() {
    const picked = await invoke<string | null>("pick_folder", {
      current: outputDir || null,
    });
    if (picked) {
      setOutputDir(picked);
      if (watchEnabled) {
        await invoke("fps_set_settings", { patch: { output_dir: picked } }).catch(() => {});
      }
    }
  }

  async function onResetOutDir() {
    setOutputDir("");
    if (watchEnabled) {
      await invoke("fps_set_settings", { patch: { output_dir: "" } }).catch(() => {});
    }
  }

  async function patchList(targets: QueueFile[]) {
    if (running || targets.length === 0) return;
    setRunning(true);
    setNotice(null);
    if (capBitrate) {
      await invoke("fps_set_settings", {
        patch: { bitrate_target_mbps: bitrateMbps },
      }).catch(() => {});
    }

    for (const target of targets) {
      setItems((prev) =>
        prev.map((it) =>
          it.path === target.path
            ? { ...it, status: "patching", error: null, progress: 0, stage: undefined }
            : it
        )
      );
      try {
        const res = await invoke<FpsPatchResponse>("fps_patch", {
          opts: {
            path: target.path,
            strategy,
            hazeMode: strategy === "x1t-haze" ? hazeMode : null,
            fps: fpsMode === "120" ? 120 : 60,
            timescale: fpsMode === "custom" ? Math.max(1, customTimescale) : null,
            profile,
            outputDir,
            template: template.trim() || null,
            overwrite,
            normalizeAudio,
            fixCodec,
            fixVfr,
            capBitrate,
            capResolution,
            tagBt709,
            scrubMetadata,
          },
        });
        const entry = res.files?.[0];
        if (entry?.ok) {
          recordFpsPatchRun({
            sourcePath: target.path,
            outputPath: entry.output ?? target.path,
            strategy,
            platformProfile: profile,
            preUploadReadinessScore: target.score?.score ?? null,
            targetFps: fpsMode === "120" ? 120 : 60,
            targetBitrateMbps: capBitrate
              ? bitrateMbps
              : target.probe?.bit_rate
                ? Math.round((target.probe.bit_rate / 1_000_000) * 10) / 10
                : null,
          });
        }
        setItems((prev) =>
          prev.map((it) =>
            it.path === target.path
              ? entry?.ok
                ? { ...it, status: "done", output: entry.output, error: null, progress: 100, stage: undefined }
                : { ...it, status: "error", error: entry?.error || "Patch failed", progress: undefined, stage: undefined }
              : it
          )
        );
      } catch (err) {
        const msg = typeof err === "string" ? err : String(err);
        setItems((prev) =>
          prev.map((it) =>
            it.path === target.path ? { ...it, status: "error", error: msg } : it
          )
        );
      }
    }
    setRunning(false);
  }

  async function loadHistoryList() {
    try {
      const list = await invoke<HistoryRecord[]>("fps_history", { limit: 20 });
      setHistory(Array.isArray(list) ? list : []);
      setShowHistory(true);
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  }

  async function onUndo(jobId?: string) {
    setNotice(null);
    try {
      const res = await invoke<{ output?: string }>("fps_undo", { jobId: jobId ?? null });
      setNotice(`Restored: ${res.output || "done"}`);
      if (showHistory) await loadHistoryList();
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  }

  async function onSyncDefaults() {
    setNotice(null);
    try {
      await invoke("fps_set_settings", {
        patch: buildSettingsPatch(),
      });
      setNotice(t.synced);
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  }

  const pendingTargets = items.filter((i) => i.status === "queued" || i.status === "error");
  const latestDoneOutput =
    [...items].reverse().find((i) => i.status === "done" && Boolean(i.output))?.output ?? null;
  const isHazeDirect = strategy === "x1t-haze" && hazeMode === "direct";
  const requiresH264 =
    strategy === "zilem" ||
    strategy === "zilem-mobile" ||
    strategy === "zilem-v3" ||
    strategy === "tiktok-ts-remux" ||
    isHazeDirect;
  const hazeCardDesc =
    hazeMode === "direct"
      ? lang === "th"
        ? "แพตช์คอนเทนเนอร์ตรง (ไม่เข้ารหัสใหม่) · ต้องเป็น H.264 + เสียง"
        : "Direct container patch (no re-encode) · requires H.264 + audio"
      : hazeMode === "nvenc"
        ? lang === "th"
          ? "GPU NVENC 16.6 Mbps (16617k), 60fps, AAC 164k · fallback CPU"
          : "GPU NVENC 16.6 Mbps (16617k), 60fps, AAC 164k · CPU fallback"
        : lang === "th"
          ? "2-pass x264 16.6 Mbps (16617k), 60fps, เสียง AAC 164k (ค่าเริ่มต้น)"
          : "2-pass x264 16.6 Mbps (16617k), 60fps, clean AAC 164k";
  const containerModeText =
    strategy === "x1t-haze"
      ? hazeMode === "direct"
        ? lang === "th"
          ? "Direct · ไม่เข้ารหัสใหม่"
          : "Direct · no re-encode"
        : hazeMode === "nvenc"
          ? "GPU NVENC · 16.6M"
          : "CPU x264 2-pass · 16.6M"
      : requiresH264
        ? "H.264 required"
        : "Smart patch";
  const preflightCount = [
    fixCodec,
    normalizeAudio,
    fixVfr,
    capBitrate,
    capResolution,
    tagBt709,
    scrubMetadata,
  ].filter(Boolean).length;
  const profileLabel = PROFILES.find((p) => p.id === profile)?.label ?? profile;
  const outputSummary = outputDir ? `${profileLabel} · Custom` : profileLabel;
  const autoSummary = watchActive ? t.watchActive : watchEnabled ? "On" : "Off";

  return (
    <div className="mx-auto max-w-[1600px] space-y-5 p-[var(--x1t-pad)]">
      <header className="flex flex-wrap items-start justify-between gap-3 border-b border-[var(--border)] pb-4 sm:items-end">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h1 className="text-xl font-semibold tracking-tight text-[var(--text)]">{t.title}</h1>
            <span className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[11px] font-medium text-[var(--text2)]">
              moov/mdat Patcher
            </span>
          </div>
          <p className="mt-1 text-sm text-[var(--muted)]">{t.sub}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => openTikTokStudio(latestDoneOutput)}
            className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-3 text-xs font-semibold text-[var(--accent-light)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:bg-[var(--accent)] hover:text-white active:scale-[0.98]"
          >
            <Upload className="h-3.5 w-3.5" />
            {t.tiktokStudio}
          </button>
          <button
            type="button"
            onClick={loadHistoryList}
            className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 text-xs font-medium text-[var(--text2)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98]"
          >
            <History className="h-3.5 w-3.5" />
            {t.history}
          </button>
          <button
            type="button"
            onClick={() => onUndo()}
            className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 text-xs font-medium text-[var(--text2)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98]"
          >
            <RotateCcw className="h-3.5 w-3.5" />
            {t.undoLast}
          </button>
        </div>
      </header>

      {notice && (
        <div className="flex items-center justify-between gap-3 rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-4 py-2.5 text-xs text-[var(--text)]">
          <span>{notice}</span>
          <button type="button" onClick={() => setNotice(null)} className="text-[var(--muted)] hover:text-[var(--text)]">
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      <div className="x1t-cq-fps-grid">
        {/* Left Settings Rail */}
        <aside className="min-w-0 space-y-4">
          <section className="rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
            <div className="mb-2.5 flex items-center justify-between">
              <span className="text-xs font-semibold text-[var(--text2)]">{t.preset}</span>
              <button
                type="button"
                onClick={() => setShowAllStrategies((v) => !v)}
                className="inline-flex items-center gap-1 text-[0.6875rem] text-[var(--accent-light)] hover:underline"
              >
                {t.moreStrategies}
                {showAllStrategies ? <ChevronUp className="h-3 w-3" /> : <ChevronDown className="h-3 w-3" />}
              </button>
            </div>
            <div className="x1t-cq-fps-cards">
              {PRIMARY_STRATEGIES.map((s) => {
                const active = strategy === s.id;
                return (
                  <button
                    key={s.id}
                    type="button"
                    disabled={running}
                    onClick={() => setStrategy(s.id)}
                    className={`x1t-card-interactive x1t-press rounded-[12px] border p-3.5 text-left ${
                      active
                        ? "border-[#E5384F]/55 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                        : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)]"
                    }`}
                  >
                    <div className="flex flex-wrap items-center justify-between gap-1.5">
                      <div className="text-xs font-semibold text-[var(--text)]">{s.label}</div>
                      {active && (
                        <span className="rounded-[5px] bg-[#C8283F] px-1.5 py-0.5 text-[10px] font-semibold text-white">
                          Selected
                        </span>
                      )}
                    </div>
                    <div className="mt-1 text-[0.6875rem] leading-snug text-[var(--muted)]">
                      {s.id === "x1t-haze" ? hazeCardDesc : lang === "th" ? s.descTh : s.descEn}
                    </div>
                  </button>
                );
              })}
            </div>
            {showAllStrategies && (
              <div className="x1t-enter mt-2.5 origin-top">
                <select
                  aria-label={t.moreStrategies}
                  value={strategy}
                  disabled={running}
                  onChange={(e) => setStrategy(e.target.value as StrategyId)}
                  className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs text-[var(--text)]"
                >
                  <optgroup label="Recommended">
                    {PRIMARY_STRATEGIES.map((s) => (
                      <option key={s.id} value={s.id}>{s.label}</option>
                    ))}
                  </optgroup>
                  <optgroup label="Advanced / Legacy">
                    {EXTRA_STRATEGIES.map((s) => (
                      <option key={s.id} value={s.id}>{s.label}</option>
                    ))}
                  </optgroup>
                </select>
              </div>
            )}
          </section>

          {strategy === "x1t-haze" && (
            <section className="rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
              <div className="mb-3 flex items-center justify-between gap-2">
                <span className="text-xs font-semibold text-[var(--text2)]">
                  {lang === "th" ? "โหมด X1T Haze" : "X1T Haze Mode"}
                </span>
                <span className="rounded-[5px] bg-[var(--raised)] px-1.5 py-0.5 font-mono text-[10px] font-medium tabular-nums text-[var(--muted)]">
                  {hazeMode === "direct" ? "direct" : hazeMode === "nvenc" ? "nvenc · 16617k" : "cpu-2pass · 16617k"}
                </span>
              </div>

              <div className="space-y-3">
                <div>
                  <div className="mb-1.5 text-[11px] font-medium text-[var(--muted)]">
                    {lang === "th" ? "โหมดการเข้ารหัส" : "Encoding mode"}
                  </div>
                  <div className="grid grid-cols-2 gap-2">
                    <button
                      type="button"
                      disabled={running}
                      onClick={() => setHazeMode("direct")}
                      className={`x1t-card-interactive x1t-press rounded-[10px] border px-3 py-2 text-left transition-[border-color,background-color,color] duration-150 ease-[var(--ease-out)] ${
                        hazeMode === "direct"
                          ? "border-[#E5384F]/55 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                          : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)]"
                      }`}
                    >
                      <div className="text-xs font-semibold">
                        {lang === "th" ? "Direct (ไม่เข้ารหัสใหม่)" : "Direct (No re-encode)"}
                      </div>
                      <div className="mt-0.5 text-[10px] leading-snug text-[var(--muted)]">
                        {lang === "th"
                          ? "แพตช์คอนเทนเนอร์เร็วสุด คงคุณภาพต้นฉบับ"
                          : "Fastest container patch, source quality"}
                      </div>
                    </button>
                    <button
                      type="button"
                      disabled={running}
                      onClick={() => setHazeMode(lastHazeEncoder)}
                      className={`x1t-card-interactive x1t-press rounded-[10px] border px-3 py-2 text-left transition-[border-color,background-color,color] duration-150 ease-[var(--ease-out)] ${
                        hazeMode !== "direct"
                          ? "border-[#E5384F]/55 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                          : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)]"
                      }`}
                    >
                      <div className="text-xs font-semibold tabular-nums">
                        {lang === "th" ? "Re-encode (16.6 Mbps)" : "Re-encode (16.6 Mbps)"}
                      </div>
                      <div className="mt-0.5 text-[10px] leading-snug tabular-nums text-[var(--muted)]">
                        {lang === "th"
                          ? "เข้ารหัสใหม่ตามสูตร Haze (16617k, 60fps, AAC 164k)"
                          : "Haze spec (16617k, 60fps, AAC 164k)"}
                      </div>
                    </button>
                  </div>
                </div>

                <div className={isHazeDirect ? "opacity-50" : undefined}>
                  <div className="mb-1.5 flex items-center justify-between gap-2">
                    <span className="text-[11px] font-medium text-[var(--muted)]">
                      {lang === "th" ? "ตัวประมวลผล" : "Processor"}
                    </span>
                    {isHazeDirect && (
                      <span className="text-[10px] text-[var(--muted)]">
                        {lang === "th"
                          ? "ข้ามการเข้ารหัสในโหมด Direct"
                          : "Skipped in Direct mode"}
                      </span>
                    )}
                  </div>
                  <div className="grid grid-cols-2 gap-2">
                    <button
                      type="button"
                      disabled={running || isHazeDirect}
                      onClick={() => {
                        setLastHazeEncoder("nvenc");
                        setHazeMode("nvenc");
                      }}
                      className={`rounded-[10px] border px-3 py-2 text-left transition-[border-color,background-color,color] duration-150 ease-[var(--ease-out)] ${
                        isHazeDirect ? "cursor-not-allowed " : "x1t-card-interactive x1t-press "
                      }${
                        lastHazeEncoder === "nvenc"
                          ? "border-[#E5384F]/55 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                          : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)]"
                      }`}
                    >
                      <div className="text-xs font-semibold">GPU (NVENC)</div>
                      <div className="mt-0.5 text-[10px] leading-snug text-[var(--muted)]">
                        {lang === "th"
                          ? "เร็ว · fallback CPU อัตโนมัติ"
                          : "Fast · auto CPU fallback"}
                      </div>
                    </button>
                    <button
                      type="button"
                      disabled={running || isHazeDirect}
                      onClick={() => {
                        setLastHazeEncoder("cpu-2pass");
                        setHazeMode("cpu-2pass");
                      }}
                      className={`rounded-[10px] border px-3 py-2 text-left transition-[border-color,background-color,color] duration-150 ease-[var(--ease-out)] ${
                        isHazeDirect ? "cursor-not-allowed " : "x1t-card-interactive x1t-press "
                      }${
                        lastHazeEncoder === "cpu-2pass"
                          ? "border-[#E5384F]/55 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                          : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--border-strong)]"
                      }`}
                    >
                      <div className="text-xs font-semibold">CPU (x264 2-pass)</div>
                      <div className="mt-0.5 text-[10px] leading-snug text-[var(--muted)]">
                        {lang === "th" ? "ตรงสูตร 2 รอบ" : "Exact 2-pass formula"}
                      </div>
                    </button>
                  </div>
                </div>
              </div>
            </section>
          )}

          <section className="rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
            <div className="mb-2.5 text-xs font-semibold text-[var(--text2)]">{t.fpsTiming}</div>
            <div className="grid grid-cols-3 gap-2">
              {(["60", "120", "custom"] as const).map((m) => (
                <button
                  key={m}
                  type="button"
                  disabled={running}
                  onClick={() => setFpsMode(m)}
                  className={`h-9 rounded-[10px] border text-xs font-semibold tabular-nums transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] ${
                    fpsMode === m
                      ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                      : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--muted)]"
                  }`}
                >
                  {m === "custom" ? t.custom : `${m} FPS`}
                </button>
              ))}
            </div>
            {fpsMode === "custom" && (
              <div className="mt-2.5 flex items-center gap-2">
                <span className="text-xs text-[var(--muted)]">Timescale:</span>
                <input
                  type="number"
                  min={1}
                  max={1000000}
                  value={customTimescale}
                  disabled={running}
                  onChange={(e) => setCustomTimescale(Number(e.target.value) || 60000)}
                  className="h-9 flex-1 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs tabular-nums text-[var(--text)]"
                />
              </div>
            )}
          </section>

          <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
            <button
              type="button"
              aria-expanded={openPreflight}
              onClick={() => setOpenPreflight((v) => !v)}
              className="flex w-full items-center justify-between gap-2 px-4 py-3 text-left transition-colors hover:bg-[var(--raised)]/50"
            >
              <span className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text2)]">
                <SlidersHorizontal className="h-3.5 w-3.5 text-[var(--accent-light)]" />
                {t.preflight}
              </span>
              <span className="flex shrink-0 items-center gap-2">
                <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[0.6875rem] tabular-nums text-[var(--muted)]">
                  {lang === "th" ? `เปิด ${preflightCount}` : `${preflightCount} active`}
                </span>
                <ChevronDown
                  className={`h-3.5 w-3.5 text-[var(--muted)] transition-transform duration-150 ${
                    openPreflight ? "rotate-180" : ""
                  }`}
                />
              </span>
            </button>
            {openPreflight && (
              <div className="space-y-2.5 border-t border-[var(--border)] px-4 pb-4 pt-3">
                {[
                  [fixCodec, setFixCodec, t.fixCodec],
                  [normalizeAudio, setNormalizeAudio, t.normAudio],
                  [fixVfr, setFixVfr, t.fixVfr],
                  [capBitrate, setCapBitrate, t.capBitrate],
                  [capResolution, setCapResolution, t.capRes],
                  [tagBt709, setTagBt709, t.tagBt709],
                  [scrubMetadata, setScrubMetadata, t.scrubMeta],
                ].map(([checked, setter, label]) => (
                  <label key={String(label)} className="flex cursor-pointer items-center gap-2.5 text-xs text-[var(--text2)]">
                    <input
                      type="checkbox"
                      checked={Boolean(checked)}
                      disabled={running}
                      onChange={(e) => (setter as (v: boolean) => void)(e.target.checked)}
                      className="h-4 w-4 accent-[var(--accent)]"
                    />
                    <span>{String(label)}</span>
                  </label>
                ))}
                {capBitrate && (
                  <div className="flex items-center gap-3 pt-1 text-xs">
                    <input
                      type="range"
                      min={4}
                      max={24}
                      value={bitrateMbps}
                      disabled={running}
                      onChange={(e) => setBitrateMbps(Number(e.target.value))}
                      className="flex-1 accent-[var(--accent)]"
                    />
                    <span className="w-16 text-right font-medium tabular-nums text-[var(--text)]">
                      {bitrateMbps} Mbps
                    </span>
                  </div>
                )}
              </div>
            )}
          </section>

          <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
            <button
              type="button"
              aria-expanded={openOutput}
              onClick={() => setOpenOutput((v) => !v)}
              className="flex w-full items-center justify-between gap-2 px-4 py-3 text-left transition-colors hover:bg-[var(--raised)]/50"
            >
              <span className="text-xs font-semibold text-[var(--text2)]">{t.output}</span>
              <span className="flex shrink-0 items-center gap-2">
                <span className="max-w-[140px] truncate rounded-full border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[0.6875rem] text-[var(--muted)]">
                  {outputSummary}
                </span>
                <ChevronDown
                  className={`h-3.5 w-3.5 text-[var(--muted)] transition-transform duration-150 ${
                    openOutput ? "rotate-180" : ""
                  }`}
                />
              </span>
            </button>
            {openOutput && (
              <div className="space-y-3 border-t border-[var(--border)] px-4 pb-4 pt-3">
                <div>
                  <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.profile}</div>
                  <select
                    value={profile}
                    disabled={running}
                    onChange={(e) => setProfile(e.target.value as PlatformProfileId)}
                    className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs text-[var(--text)]"
                  >
                    {PROFILES.map((p) => (
                      <option key={p.id} value={p.id}>{p.label}</option>
                    ))}
                  </select>
                </div>

                <div>
                  <div className="mb-1 flex items-center justify-between text-[0.6875rem] text-[var(--muted)]">
                    <span>{t.outFolder}</span>
                    {outputDir && (
                      <button type="button" onClick={onResetOutDir} className="text-[var(--accent-light)] hover:underline">
                        {t.reset}
                      </button>
                    )}
                  </div>
                  <div className="flex gap-2">
                    <div className="flex h-9 flex-1 items-center truncate rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs text-[var(--text2)]" title={outputDir || t.sameAsSource}>
                      <span className="truncate">{outputDir || t.sameAsSource}</span>
                    </div>
                    <button
                      type="button"
                      disabled={running}
                      onClick={onPickOutDir}
                      className="h-9 shrink-0 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs font-medium text-[var(--text)] hover:border-[var(--muted)]"
                    >
                      {t.chooseFolder}
                    </button>
                  </div>
                </div>

                <div>
                  <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.template}</div>
                  <input
                    type="text"
                    value={template}
                    disabled={running}
                    onChange={(e) => setTemplate(e.target.value)}
                    placeholder="{name}_X1T"
                    className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 font-mono text-xs text-[var(--text)] placeholder:text-[var(--muted)]"
                  />
                </div>

                <label className="flex cursor-pointer items-center gap-2.5 text-xs text-[var(--text2)]">
                  <input
                    type="checkbox"
                    checked={overwrite}
                    disabled={running}
                    onChange={(e) => setOverwrite(e.target.checked)}
                    className="h-4 w-4 accent-[var(--accent)]"
                  />
                  <span>{t.overwrite}</span>
                </label>

                <button
                  type="button"
                  onClick={onSyncDefaults}
                  className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] text-xs font-medium text-[var(--text2)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:border-[var(--muted)] hover:text-[var(--text)]"
                >
                  {t.syncStudio}
                </button>
              </div>
            )}
          </section>

          <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
            <button
              type="button"
              aria-expanded={openAutomation}
              onClick={() => setOpenAutomation((v) => !v)}
              className="flex w-full items-center justify-between gap-2 px-4 py-3 text-left transition-colors hover:bg-[var(--raised)]/50"
            >
              <span className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text2)]">
                <Eye className="h-3.5 w-3.5 text-[var(--accent-light)]" />
                {t.automation}
              </span>
              <span className="flex shrink-0 items-center gap-2">
                <span
                  className={`inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 text-[0.6875rem] ${
                    watchActive
                      ? "border-transparent bg-[var(--success)]/15 font-semibold text-[var(--success)]"
                      : "border-[var(--border)] bg-[var(--raised)] text-[var(--muted)]"
                  }`}
                >
                  {watchActive && <span className="h-1.5 w-1.5 rounded-full bg-[var(--success)]" />}
                  {autoSummary}
                </span>
                <ChevronDown
                  className={`h-3.5 w-3.5 text-[var(--muted)] transition-transform duration-150 ${
                    openAutomation ? "rotate-180" : ""
                  }`}
                />
              </span>
            </button>
            {openAutomation && (
              <div className="space-y-3 border-t border-[var(--border)] px-4 pb-4 pt-3">
                <label className="flex cursor-pointer items-center gap-2.5 text-xs text-[var(--text2)]">
                  <input
                    type="checkbox"
                    checked={watchEnabled}
                    onChange={(e) => void onToggleWatch(e.target.checked)}
                    className="h-4 w-4 accent-[var(--accent)]"
                  />
                  <span>{t.watchEnable}</span>
                </label>

                <div>
                  <div className="mb-1 flex items-center justify-between text-[0.6875rem] text-[var(--muted)]">
                    <span>{t.watchFolder}</span>
                    {watchDir && (
                      <button
                        type="button"
                        onClick={() => void syncWatch(false, "")}
                        className="text-[var(--accent-light)] hover:underline"
                      >
                        {t.clear}
                      </button>
                    )}
                  </div>
                  <div className="flex gap-2">
                    <div
                      className="flex h-9 flex-1 items-center truncate rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs text-[var(--text2)]"
                      title={watchDir || t.watchUnset}
                    >
                      <span className="truncate">{watchDir || t.watchUnset}</span>
                    </div>
                    <button
                      type="button"
                      onClick={onPickWatchDir}
                      className="h-9 shrink-0 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs font-medium text-[var(--text)] hover:border-[var(--muted)]"
                    >
                      {t.chooseFolder}
                    </button>
                  </div>
                  {watchDir && (
                    <div className="mt-1.5 truncate text-[0.6875rem] text-[var(--muted)]" title={outputDir || watchDir}>
                      {t.watchRoute}: {outputDir || watchDir}
                    </div>
                  )}
                </div>

                <label className="flex cursor-pointer items-center gap-2.5 text-xs text-[var(--text2)]">
                  <input
                    type="checkbox"
                    checked={explorerMenu}
                    onChange={(e) => void onToggleExplorerMenu(e.target.checked)}
                    className="h-4 w-4 accent-[var(--accent)]"
                  />
                  <span>{t.explorerMenu}</span>
                </label>
              </div>
            )}
          </section>
        </aside>

        {/* Right Queue & Workspace */}
        <div className="min-w-0 space-y-4">
          <div
            onClick={onPickFiles}
            className={`x1t-card-interactive flex cursor-pointer flex-col items-center justify-center rounded-[14px] border border-dashed px-6 py-8 text-center ${
              dragOver
                ? "border-[#E5384F] bg-[rgba(229,56,79,0.12)]"
                : "border-[var(--border-strong)] bg-[var(--surface)] hover:border-[#E5384F]/50"
            }`}
          >
            <div className="flex h-11 w-11 items-center justify-center rounded-[11px] border border-[var(--border-strong)] bg-[var(--raised)] text-[#E5384F]">
              <FileVideo className="h-5 w-5" />
            </div>
            <div className="mt-3 text-sm font-semibold text-[var(--text)]">{t.dropTitle}</div>
            <div className="mt-1 text-xs text-[var(--muted)]">{t.dropSub}</div>
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onPickFiles();
              }}
              className="x1t-press mt-4 inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border-strong)] bg-[var(--raised)] px-4 text-xs font-semibold text-[var(--text)] transition-colors hover:border-[#E5384F]/45"
            >
              <Plus className="h-3.5 w-3.5 text-[#E5384F]" />
              {t.choose}
            </button>
          </div>

          <div className="x1t-cq-3 text-xs">
            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 py-2.5">
              <div className="text-[11px] text-[var(--muted)]">{t.preset}</div>
              <div className="mt-0.5 truncate font-semibold text-[var(--text)]">{strategy}</div>
            </div>
            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 py-2.5">
              <div className="text-[11px] text-[var(--muted)]">{t.fpsTiming}</div>
              <div className="mt-0.5 truncate font-semibold tabular-nums text-[var(--text)]">
                {fpsMode === "custom" ? `ts ${customTimescale}` : `${fpsMode} FPS`}
              </div>
            </div>
            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 py-2.5">
              <div className="text-[11px] text-[var(--muted)]">Container mode</div>
              <div className="mt-0.5 truncate font-semibold tabular-nums text-[var(--success)]">
                {containerModeText}
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                disabled={running || items.length === 0}
                onClick={() => items.forEach((it) => void probeItem(it.path, profile))}
                className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 text-xs font-medium text-[var(--text2)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:border-[var(--muted)] active:scale-[0.98] disabled:opacity-40"
              >
                <RefreshCw className="h-3.5 w-3.5" />
                {t.probeAll}
              </button>
              <button
                type="button"
                disabled={running || items.length === 0}
                onClick={() => setItems([])}
                className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 text-xs font-medium text-[var(--muted)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:text-[var(--text)] active:scale-[0.98] disabled:opacity-40"
              >
                <Trash2 className="h-3.5 w-3.5" />
                {t.clear}
              </button>
            </div>

            <button
              type="button"
              disabled={running || pendingTargets.length === 0}
              onClick={() => patchList(pendingTargets)}
              className="prism-btn-primary x1t-cta x1t-press inline-flex h-10 w-full items-center justify-center gap-2 rounded-[10px] bg-[var(--accent)] px-5 text-sm font-semibold text-white transition-[background-color,transform] duration-150 ease-[var(--ease-out)] hover:bg-[var(--accent-hover)] disabled:opacity-45 sm:w-auto"
            >
              <Play className="h-4 w-4" />
              {running ? t.running : `${t.run}${pendingTargets.length > 0 ? ` (${pendingTargets.length})` : ""}`}
            </button>
          </div>

          {showHistory && (
            <section className="x1t-enter origin-top overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
              <div className="flex items-center justify-between border-b border-[var(--border)] bg-[var(--raised)] px-4 py-2.5">
                <span className="text-xs font-semibold text-[var(--text)]">{t.history}</span>
                <button type="button" onClick={() => setShowHistory(false)} className="text-[var(--muted)] hover:text-[var(--text)]">
                  <X className="h-4 w-4" />
                </button>
              </div>
              {history.length === 0 ? (
                <div className="px-4 py-5 text-center text-xs text-[var(--muted)]">{t.noHistory}</div>
              ) : (
                <ul className="max-h-60 divide-y divide-[var(--border)] overflow-y-auto text-xs">
                  {history.map((h) => (
                    <li key={h.job_id} className="flex items-center justify-between gap-3 px-4 py-2.5">
                      <div className="min-w-0 flex-1">
                        <div className="truncate font-medium text-[var(--text)]">
                          {h.output.split(/[/\\]/).pop()}
                        </div>
                        <div className="truncate text-[0.6875rem] tabular-nums text-[var(--muted)]">
                          {h.strategy} · ts {h.timescale} · {h.timestamp.slice(0, 19).replace("T", " ")}
                        </div>
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        {h.rolled_back ? (
                          <span className="rounded-full bg-[var(--raised)] px-2.5 py-0.5 text-[0.6875rem] text-[var(--muted)]">
                            {t.rolledBack}
                          </span>
                        ) : (
                          h.backup && (
                            <button
                              type="button"
                              onClick={() => onUndo(h.job_id)}
                              className="h-7 rounded-md border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[0.6875rem] text-[var(--text)] hover:border-[var(--muted)]"
                            >
                              {t.undoBtn}
                            </button>
                          )
                        )}
                        <button
                          type="button"
                          onClick={() => {
                            void invoke("reveal_file", { path: h.output }).catch((err) =>
                              setNotice(typeof err === "string" ? err : String(err))
                            );
                          }}
                          className="h-7 rounded-md border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[0.6875rem] text-[var(--text)] hover:border-[var(--muted)]"
                        >
                          {t.reveal}
                        </button>
                      </div>
                    </li>
                  ))}
                </ul>
              )}
            </section>
          )}

          <div className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]/70">
            {items.length === 0 ? (
              <div className="prism-empty">
                <div className="prism-empty-icon">
                  <CheckCircle2 className="h-5 w-5" />
                </div>
                <div className="prism-empty-title">
                  {lang === "th" ? "คิวว่างอยู่" : "Queue is empty"}
                </div>
                <div className="prism-empty-sub">{t.empty}</div>
              </div>
            ) : (
              <ul className="divide-y divide-[var(--border)]">
                {items.map((item, idx) => {
                  const name = item.path.split(/[/\\]/).pop() || item.path;
                  const unsupportedCodec =
                    item.probe &&
                    (isHazeDirect
                      ? item.probe.codec.toLowerCase() !== "h264"
                      : !["h264", "hevc", "h265", "av1"].includes(item.probe.codec.toLowerCase()));
                  return (
                    <li
                      key={item.path}
                      style={{ animationDelay: `${Math.min(idx, 5) * 35}ms` }}
                      onContextMenu={(e) => {
                        e.preventDefault();
                        const x = Math.max(8, Math.min(e.clientX, window.innerWidth - 228));
                        const y = Math.max(8, Math.min(e.clientY, window.innerHeight - 230));
                        setCtxMenu({ x, y, item });
                      }}
                      className="x1t-enter space-y-2 px-4 py-3.5"
                    >
                      <div className="flex flex-col gap-2.5 sm:flex-row sm:items-start sm:justify-between">
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="truncate text-sm font-medium text-[var(--text)]">{name}</span>
                            {item.probe && (
                              <span
                                className={`rounded-md px-2 py-0.5 font-mono text-[0.6875rem] font-semibold uppercase ${
                                  unsupportedCodec
                                    ? "bg-amber-500/15 text-amber-300"
                                    : "bg-[var(--raised)] text-[var(--text2)]"
                                }`}
                              >
                                {item.probe.codec}
                              </span>
                            )}
                            {item.score && (
                              <span className="rounded-md bg-[var(--raised)] px-2 py-0.5 text-[0.6875rem] font-medium tabular-nums text-[var(--text2)]">
                                {profile} {item.score.score}/100
                              </span>
                            )}
                          </div>
                          <div className="mt-0.5 truncate text-[0.6875rem] text-[var(--muted)]">
                            {item.output || item.path}
                          </div>
                          {item.probe && (
                            <div className="mt-1 flex flex-wrap gap-x-3 gap-y-0.5 text-[0.6875rem] tabular-nums text-[var(--muted)]">
                              <span>{item.probe.width}x{item.probe.height}</span>
                              <span>{item.probe.fps.toFixed(2)} fps</span>
                              {item.probe.bit_rate && (
                                <span>{(item.probe.bit_rate / 1_000_000).toFixed(1)} Mbps</span>
                              )}
                              <span>ts {item.probe.timescale}</span>
                              <span>{item.probe.audio_codec || "no audio"}</span>
                              {unsupportedCodec && requiresH264 && (
                                <span className={`inline-flex items-center gap-1 ${!isHazeDirect && fixCodec ? "text-amber-300" : "text-[var(--danger)]"}`}>
                                  <AlertTriangle className="h-3 w-3" />
                                  {isHazeDirect
                                    ? lang === "th"
                                      ? "Direct ต้องใช้ H.264 (สลับเป็น Re-encode)"
                                      : "Direct requires H.264 (switch to Re-encode)"
                                    : fixCodec
                                      ? t.av1Notice
                                      : t.av1Warn}
                                </span>
                              )}
                            </div>
                          )}
                          {item.error && (
                            <div className="mt-1.5 text-xs text-[var(--danger)]">{item.error}</div>
                          )}
                          {item.status === "patching" && (
                            <div className="mt-2 space-y-1">
                              <div className="flex items-center justify-between text-[0.6875rem] tabular-nums text-[var(--text2)]">
                                <span>{item.stage || "Encoding…"}</span>
                                <span className="font-semibold text-[var(--text)]">
                                  {Math.round(item.progress ?? 0)}%
                                </span>
                              </div>
                              <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/[0.08]">
                                <div
                                  className="h-full rounded-full bg-[#E5384F] transition-[width] duration-150 ease-out"
                                  style={{ width: `${Math.round(item.progress ?? 0)}%` }}
                                />
                              </div>
                            </div>
                          )}
                        </div>

                        <div className="flex flex-wrap shrink-0 items-center gap-1.5">
                          <span
                            className={`inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-xs font-medium ${
                              item.status === "done"
                                ? "bg-[var(--success)]/15 text-[var(--success)]"
                                : item.status === "error"
                                  ? "bg-[var(--danger)]/15 text-[var(--danger)]"
                                  : item.status === "patching"
                                    ? "bg-[var(--accent-dim)] text-[var(--accent-light)]"
                                    : "bg-[var(--raised)] text-[var(--muted)]"
                            }`}
                          >
                            {item.status === "done" && <CheckCircle2 className="x1t-pop h-3.5 w-3.5" />}
                            {item.status === "error" && <XCircle className="h-3.5 w-3.5" />}
                            {t[item.status]}
                          </span>
                          {item.output && (
                            <>
                              <button
                                type="button"
                                onClick={() => openTikTokStudio(item.output)}
                                className="inline-flex h-8 items-center gap-1 rounded-[8px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-2.5 text-xs font-medium text-[var(--accent-light)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:bg-[var(--accent)] hover:text-white active:scale-[0.98]"
                              >
                                <Upload className="h-3.5 w-3.5" />
                                {t.uploadTikTok}
                              </button>
                              <button
                                type="button"
                                onClick={() => {
                                  if (!item.output) return;
                                  void invoke("reveal_file", { path: item.output }).catch((err) =>
                                    setNotice(typeof err === "string" ? err : String(err))
                                  );
                                }}
                                className="inline-flex h-8 items-center gap-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:border-[var(--muted)] active:scale-[0.98]"
                              >
                                <FolderOpen className="h-3.5 w-3.5" />
                                {t.reveal}
                              </button>
                            </>
                          )}
                          {item.status !== "patching" && !running && (
                            <>
                              <button
                                type="button"
                                onClick={() => patchList([item])}
                                className="h-8 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98]"
                              >
                                {t.patchOne}
                              </button>
                              <button
                                type="button"
                                aria-label="Remove"
                                onClick={() =>
                                  setItems((prev) => prev.filter((x) => x.path !== item.path))
                                }
                                className="inline-flex h-8 w-8 items-center justify-center rounded-[8px] text-[var(--muted)] transition-[border-color,background-color,color,transform] duration-150 ease-[var(--ease-out)] hover:bg-[var(--raised)] hover:text-[var(--text)] active:scale-[0.98]"
                              >
                                <X className="h-3.5 w-3.5" />
                              </button>
                            </>
                          )}
                        </div>
                      </div>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
        </div>
      </div>

      {ctxMenu && (
        <div
          role="menu"
          onMouseDown={(e) => e.stopPropagation()}
          style={{ left: ctxMenu.x, top: ctxMenu.y }}
          className="x1t-menu-in fixed z-50 w-52 origin-top-left overflow-hidden rounded-[12px] border border-[var(--border)] bg-[var(--surface)] p-1.5 text-xs shadow-2xl"
        >
          <button
            type="button"
            disabled={running || ctxMenu.item.status === "patching"}
            onClick={() => {
              const target = ctxMenu.item;
              setCtxMenu(null);
              void patchList([target]);
            }}
            className="flex w-full items-center gap-2 rounded-[8px] px-2.5 py-2 text-left text-[var(--text)] hover:bg-[var(--raised)] disabled:opacity-40"
          >
            <Play className="h-3.5 w-3.5 text-[var(--accent-light)]" />
            <span>{t.ctxPatch}</span>
          </button>
          <button
            type="button"
            onClick={() => {
              const target = ctxMenu.item.output || ctxMenu.item.path;
              setCtxMenu(null);
              void openTikTokStudio(target);
            }}
            className="flex w-full items-center gap-2 rounded-[8px] px-2.5 py-2 text-left text-[var(--text)] hover:bg-[var(--raised)]"
          >
            <Upload className="h-3.5 w-3.5 text-[var(--accent-light)]" />
            <span>{t.ctxUpload}</span>
          </button>
          <button
            type="button"
            onClick={() => {
              const target = ctxMenu.item.output || ctxMenu.item.path;
              setCtxMenu(null);
              void invoke("reveal_file", { path: target }).catch((err) =>
                setNotice(typeof err === "string" ? err : String(err))
              );
            }}
            className="flex w-full items-center gap-2 rounded-[8px] px-2.5 py-2 text-left text-[var(--text2)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
          >
            <FolderOpen className="h-3.5 w-3.5" />
            <span>{t.ctxReveal}</span>
          </button>
          <button
            type="button"
            onClick={() => {
              const target = ctxMenu.item.output || ctxMenu.item.path;
              setCtxMenu(null);
              void navigator.clipboard
                .writeText(target)
                .then(() => setNotice(t.copiedPath))
                .catch((err) =>
                  setNotice(err instanceof Error ? err.message : String(err))
                );
            }}
            className="flex w-full items-center gap-2 rounded-[8px] px-2.5 py-2 text-left text-[var(--text2)] hover:bg-[var(--raised)] hover:text-[var(--text)]"
          >
            <Copy className="h-3.5 w-3.5" />
            <span>{t.ctxCopy}</span>
          </button>
          <div className="my-1 border-t border-[var(--border)]" />
          <button
            type="button"
            disabled={running || ctxMenu.item.status === "patching"}
            onClick={() => {
              const removePath = ctxMenu.item.path;
              setCtxMenu(null);
              setItems((prev) => prev.filter((x) => x.path !== removePath));
            }}
            className="flex w-full items-center gap-2 rounded-[8px] px-2.5 py-2 text-left text-[var(--danger)] hover:bg-[var(--raised)] disabled:opacity-40"
          >
            <Trash2 className="h-3.5 w-3.5" />
            <span>{t.ctxRemove}</span>
          </button>
        </div>
      )}
    </div>
  );
}
