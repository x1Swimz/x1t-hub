"use client";

import { useEffect, useRef, useState } from "react";
import {
  Check,
  CheckCircle2,
  Clock,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  KeyRound,
  ListPlus,
  Music,
  Search,
  ShieldAlert,
  SlidersHorizontal,
  Sparkles,
} from "lucide-react";
import { queueInDownloader } from "@/features/hub/handoff";
import { FpsComparisonCard } from "./FpsComparisonCard";
import { invoke } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";

export interface StreamInfo {
  gear_name: string;
  codec: string;
  width: number;
  height: number;
  fps: number | null;
  resolution: string;
  bitrate_bps: number | null;
  bitrate_mbps: number | null;
  size_bytes: number | null;
  size_mb: number | null;
  source: string;
  is_browser_compatible: boolean;
  urls?: string[];
}

export interface CheckerResult {
  ok: boolean;
  meta?: { url?: string; video_id?: string; shadowban_note?: string };
  statistics: {
    views: number;
    likes: number;
    comments: number;
    favorites: number;
    shares: number;
    downloads: number;
    reposts?: number;
  };
  information: {
    id: string;
    caption: string;
    created_at: string | null;
    author: {
      nickname: string;
      unique_id: string;
      verified: boolean;
      followers: number | null;
    };
    region: string;
    region_name: string;
    region_flag: string;
    source: string;
    shadowban: string;
    restriction_reasons?: string[];
    music_title: string;
    music_url?: string;
    duration_seconds: number | null;
  };
  quality: {
    original: { width?: number; height?: number };
    vq_score: number | null;
    browser: StreamInfo | null;
    phone: StreamInfo | null;
    play_addr_bytevc1: StreamInfo[];
    tiers: StreamInfo[];
    notes: string[];
  };
  health: {
    score: number;
    grade: string;
    issues: string[];
  };
  categories?: string[];
  warnings?: string[];
}

interface BestTimeSlot {
  weekday: string;
  hour: number;
  avg_engagement: number;
  post_count: number;
}

interface BestTimesReport {
  handle: string;
  analyzed_videos: number;
  slots: BestTimeSlot[];
}

const ISSUE_LABELS: Record<Lang, Record<string, string>> = {
  th: {
    no_hevc: "ไม่พบสตรีม HEVC ในข้อมูลสาธารณะ",
    hevc_below_original: "HEVC ต่ำกว่าความละเอียดต้นฉบับ",
    hevc_below_60fps: "HEVC ต่ำกว่า 60fps",
    low_hevc_bitrate: "บิตเรตของ HEVC ต่ำมากเมื่อเทียบกับความละเอียด",
    low_vq: "คะแนน VQ ต่ำกว่า 65",
    very_low_vq: "คะแนน VQ ต่ำกว่า 50",
  },
  en: {
    no_hevc: "No HEVC stream in public data",
    hevc_below_original: "HEVC is below original resolution",
    hevc_below_60fps: "HEVC is below 60fps",
    low_hevc_bitrate: "HEVC bitrate is low for its resolution",
    low_vq: "VQ score is below 65",
    very_low_vq: "VQ score is below 50",
  },
};

const GRADE_LABELS: Record<Lang, Record<string, string>> = {
  th: { excellent: "ยอดเยี่ยม", good: "ดี", fair: "พอใช้", poor: "ควรปรับปรุง" },
  en: { excellent: "Excellent", good: "Good", fair: "Fair", poor: "Needs attention" },
};

const NOTE_TH: Record<string, string> = {
  "Best public HEVC tier is below the original resolution; the 1080p/60fps original may require authenticated creator data.":
    "HEVC สูงสุดที่เปิดเผยต่อสาธารณะต่ำกว่าความละเอียดต้นฉบับ; ไฟล์ 1080p/60fps อาจต้องใช้ cookies ของเจ้าของบัญชี",
  "No HEVC stream was exposed in public data.": "ไม่พบสตรีม HEVC ในข้อมูลสาธารณะ",
  "Best public HEVC tier is below 60fps; the 60fps original may require authenticated creator data.":
    "HEVC สูงสุดที่เปิดเผยต่ำกว่า 60fps; ไฟล์ 60fps อาจต้องใช้ cookies ของเจ้าของบัญชี",
  "Mobile API data unavailable; downloads, original size and source may be incomplete.":
    "ไม่สามารถดึงข้อมูลจาก Mobile API; ยอดดาวน์โหลด ขนาดต้นฉบับ และแหล่งที่มาอาจไม่ครบ",
  "Original dimensions may reflect the browser stream, not the upload.":
    "ขนาดต้นฉบับอาจเป็นของสตรีมเบราว์เซอร์ ไม่ใช่ไฟล์อัปโหลดจริง",
  "VQ score is missing or TikTok reported it as unscored.":
    "ไม่พบคะแนน VQ หรือ TikTok ยังไม่ให้คะแนน",
};

const TH_COUNTRY: Record<string, string> = {
  TH: "ไทย", US: "สหรัฐอเมริกา", GB: "สหราชอาณาจักร", JP: "ญี่ปุ่น",
  KR: "เกาหลีใต้", CN: "จีน", TW: "ไต้หวัน", HK: "ฮ่องกง",
  SG: "สิงคโปร์", MY: "มาเลเซีย", ID: "อินโดนีเซีย", VN: "เวียดนาม",
  PH: "ฟิลิปปินส์", IN: "อินเดีย", AU: "ออสเตรเลีย", CA: "แคนาดา",
  DE: "เยอรมนี", FR: "ฝรั่งเศส",
};

const COPY = {
  en: {
    title: "TikTok Checker",
    sub: "Inspect stats, stream bitrates, health score, and download signed CDN streams.",
    placeholder: "https://www.tiktok.com/@user/video/...",
    inspect: "Inspect",
    checking: "Inspecting...",
    options: "Cookies & Network",
    cookiesFile: "cookies.txt file",
    choose: "Choose",
    clear: "Clear",
    cookieStr: "Cookie header (optional)",
    timeout: "Timeout",
    retries: "Retries",
    views: "Views",
    likes: "Likes",
    comments: "Comments",
    saves: "Saves",
    shares: "Shares",
    downloads: "Downloads",
    health: "Stream Health",
    vqScore: "VQ Score",
    tiers: "Stream Tiers",
    source: "Tier / Gear",
    res: "Resolution",
    fps: "FPS",
    bitrate: "Bitrate",
    codec: "Codec",
    size: "Size",
    action: "Download",
    downloadHevc: "Download HEVC",
    downloadBrowser: "Download Browser",
    downloadAudio: "Audio",
    queueVideo: "Queue Video in Downloader",
    queueAudio: "Queue Audio in Downloader",
    downloading: "Downloading...",
    savedTo: "Saved to",
    reveal: "Reveal",
    noIssues: "No stream quality issues detected.",
    orig: "Original",
    copyJson: "Copy JSON",
    copied: "Copied",
    openTikTok: "Open TikTok",
    followers: "followers",
    bestTimesTitle: "Best times",
    bestTimesSub: "Top 5 UTC+7 (Bangkok) posting slots by average engagement across up to 24 recent videos.",
    bestTimesPlaceholder: "@creator, video URL, or tiktokuser:<channel_id>",
    bestTimesRun: "Analyze",
    bestTimesRunning: "Analyzing...",
    bestTimesCopy: "Copy",
    bestTimesEmpty: "No eligible videos found (0 videos analysed).",
  },
  th: {
    title: "TikTok Checker",
    sub: "เช็กยอดสถิติ บิตเรตแต่ละสตรีม คะแนนสุขภาพไฟล์ และโหลดสตรีมจาก CDN โดยตรง",
    placeholder: "https://www.tiktok.com/@user/video/...",
    inspect: "ตรวจสอบ",
    checking: "กำลังตรวจสอบ...",
    options: "Cookies และเครือข่าย",
    cookiesFile: "ไฟล์ cookies.txt",
    choose: "เลือกไฟล์",
    clear: "ล้าง",
    cookieStr: "Cookie header (ไม่บังคับ)",
    timeout: "Timeout",
    retries: "ลองใหม่",
    views: "ยอดดู",
    likes: "ถูกใจ",
    comments: "คอมเมนต์",
    saves: "บันทึก",
    shares: "แชร์",
    downloads: "ดาวน์โหลด",
    health: "สุขภาพไฟล์วิดีโอ",
    vqScore: "VQ Score",
    tiers: "ตารางคุณภาพสตรีม",
    source: "โปรไฟล์ / แหล่งที่มา",
    res: "ความละเอียด",
    fps: "FPS",
    bitrate: "บิตเรต",
    codec: "Codec",
    size: "ขนาด",
    action: "ดาวน์โหลด",
    downloadHevc: "โหลด HEVC",
    downloadBrowser: "โหลด Browser",
    downloadAudio: "เสียง",
    queueVideo: "ส่งวิดีโอเข้า Downloader",
    queueAudio: "ส่งเสียงเข้า Downloader",
    downloading: "กำลังโหลด...",
    savedTo: "บันทึกที่",
    reveal: "เปิดโฟลเดอร์",
    noIssues: "ไม่พบปัญหาคุณภาพสตรีม",
    orig: "ต้นฉบับ",
    copyJson: "คัดลอก JSON",
    copied: "คัดลอกแล้ว",
    openTikTok: "เปิดใน TikTok",
    followers: "ผู้ติดตาม",
    bestTimesTitle: "Best times",
    bestTimesSub: "5 ช่วงเวลาโพสต์ที่ดีที่สุด (UTC+7 กรุงเทพฯ) จากค่าเฉลี่ย engagement ของวิดีโอล่าสุดสูงสุด 24 คลิป",
    bestTimesPlaceholder: "@creator, ลิงก์วิดีโอ, หรือ tiktokuser:<channel_id>",
    bestTimesRun: "วิเคราะห์",
    bestTimesRunning: "กำลังวิเคราะห์...",
    bestTimesCopy: "คัดลอก",
    bestTimesEmpty: "ไม่พบวิดีโอที่ใช้คำนวณได้ (0 videos analysed)",
  },
} as const;

const fmtNum = (n: number | null | undefined) =>
  typeof n === "number" ? n.toLocaleString() : "-";

function fmtDuration(sec: number | null | undefined): string {
  if (!sec) return "";
  const m = Math.floor(sec / 60);
  const s = Math.floor(sec % 60);
  return `${m}:${String(s).padStart(2, "0")}`;
}

function formatBestTimesText(report: BestTimesReport): string {
  const lines = [`Best times — @${report.handle}`];
  if (report.slots.length === 0) {
    lines.push(`No eligible videos found (${report.analyzed_videos} videos analysed).`);
    return lines.join("\n");
  }
  lines.push(`Ranked by average engagement across **${report.analyzed_videos}** recent videos.`);
  report.slots.forEach((slot, idx) => {
    const hh = String(slot.hour).padStart(2, "0");
    const nextHh = String((slot.hour + 1) % 24).padStart(2, "0");
    lines.push(`**${idx + 1}. ${slot.weekday} ${hh}:00–${nextHh}:00 UTC+7**`);
    lines.push(`— ${slot.avg_engagement.toFixed(2)}% avg · ${slot.post_count} posts`);
  });
  lines.push(`${report.analyzed_videos} videos analysed · times in UTC+7 (Bangkok)`);
  return lines.join("\n");
}

export function CheckerTab({ lang }: { lang: Lang }) {
  const t = COPY[lang];
  const [url, setUrl] = useState("");
  const [showOpts, setShowOpts] = useState(false);
  const [cookiesFile, setCookiesFile] = useState("");
  const [cookieStr, setCookieStr] = useState("");
  const [timeoutSec, setTimeoutSec] = useState(30);
  const [retries, setRetries] = useState(1);

  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [data, setData] = useState<CheckerResult | null>(null);
  const [dlPick, setDlPick] = useState<string | null>(null);
  const [savedPath, setSavedPath] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const copiedTimerRef = useRef<number | null>(null);
  const [btHandle, setBtHandle] = useState("");
  const [btLoading, setBtLoading] = useState(false);
  const [btError, setBtError] = useState<string | null>(null);
  const [btReport, setBtReport] = useState<BestTimesReport | null>(null);
  const [selectedBtSlot, setSelectedBtSlot] = useState(0);
  const [btCopied, setBtCopied] = useState(false);
  const btCopiedTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
      if (btCopiedTimerRef.current !== null) {
        window.clearTimeout(btCopiedTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    try {
      const saved = localStorage.getItem("x1t-checker-cookies-file");
      if (saved) setCookiesFile(saved);
    } catch {}
  }, []);

  function updateCookiesFile(next: string) {
    setCookiesFile(next);
    try {
      if (next) localStorage.setItem("x1t-checker-cookies-file", next);
      else localStorage.removeItem("x1t-checker-cookies-file");
    } catch {}
  }

  async function onPickCookies() {
    const picked = await invoke<string | null>("pick_cookies_file");
    if (picked) updateCookiesFile(picked);
  }

  async function onInspect(e: React.FormEvent) {
    e.preventDefault();
    const trimmed = url.trim();
    if (!trimmed || loading) return;
    setLoading(true);
    setError(null);
    setSavedPath(null);
    try {
      const res = await invoke<CheckerResult>("checker_inspect", {
        url: trimmed,
        cookiesFile: cookiesFile || null,
        cookie: cookieStr.trim() || null,
        timeout: timeoutSec,
        retries,
      });
      setData(res);
      const inspectedUrl = res.meta?.url?.trim() || trimmed;
      if (inspectedUrl && !btHandle.trim()) {
        setBtHandle(inspectedUrl);
      }
    } catch (err) {
      setError(typeof err === "string" ? err : String(err));
    } finally {
      setLoading(false);
    }
  }

  async function onDownloadUrl(tag: string, streamUrl: string, defaultName: string) {
    if (!streamUrl || dlPick) return;
    try {
      const out = await invoke<string | null>("save_video_dialog", { defaultName });
      if (!out) return;
      setDlPick(tag);
      setError(null);
      const saved = await invoke<string>("checker_download", { url: streamUrl, out });
      setSavedPath(saved);
    } catch (err) {
      setError(typeof err === "string" ? err : String(err));
    } finally {
      setDlPick(null);
    }
  }

  async function onCopyJson() {
    if (!data) return;
    try {
      await navigator.clipboard.writeText(JSON.stringify(data, null, 2));
      setCopied(true);
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
      copiedTimerRef.current = window.setTimeout(() => {
        copiedTimerRef.current = null;
        setCopied(false);
      }, 1800);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function onAnalyzeBestTimes(e: React.FormEvent) {
    e.preventDefault();
    const trimmed = btHandle.trim();
    if (!trimmed || btLoading) return;
    setBtLoading(true);
    setBtError(null);
    try {
      const report = await invoke<BestTimesReport>("checker_best_times", {
        handle: trimmed,
        cookiesFile: cookiesFile || null,
      });
      setBtReport(report);
    } catch (err) {
      setBtError(typeof err === "string" ? err : String(err));
    } finally {
      setBtLoading(false);
    }
  }

  async function onCopyBestTimes() {
    if (!btReport) return;
    try {
      await navigator.clipboard.writeText(formatBestTimesText(btReport));
      setBtCopied(true);
      if (btCopiedTimerRef.current !== null) {
        window.clearTimeout(btCopiedTimerRef.current);
      }
      btCopiedTimerRef.current = window.setTimeout(() => {
        btCopiedTimerRef.current = null;
        setBtCopied(false);
      }, 1800);
    } catch (err) {
      setBtError(err instanceof Error ? err.message : String(err));
    }
  }

  const hevc = data?.quality.play_addr_bytevc1?.[0] ?? null;
  const browser = data?.quality.browser ?? null;
  const videoQueueUrl =
    data?.meta?.url?.trim() || url.trim() || hevc?.urls?.[0] || browser?.urls?.[0] || "";
  const audioQueueUrl = data?.information.music_url?.startsWith("https://")
    ? data.information.music_url
    : "";
  const rows: Array<{ label: string; stream: StreamInfo }> = [];
  if (browser) rows.push({ label: "Browser", stream: browser });
  if (data?.quality.phone) rows.push({ label: "Phone", stream: data.quality.phone });
  if (hevc) rows.push({ label: "HEVC (Best)", stream: hevc });
  for (const tier of data?.quality.tiers ?? []) {
    if (
      tier.gear_name === browser?.gear_name ||
      tier.gear_name === data?.quality.phone?.gear_name ||
      tier.gear_name === hevc?.gear_name
    ) {
      continue;
    }
    rows.push({ label: tier.source || "tier", stream: tier });
  }

  const stats = data
    ? [
        [t.views, data.statistics.views],
        [t.likes, data.statistics.likes],
        [t.comments, data.statistics.comments],
        [t.saves, data.statistics.favorites],
        [t.shares, data.statistics.shares],
        [t.downloads, data.statistics.downloads],
      ]
    : [];

  const countryCode = data?.information.region && data.information.region !== "Unknown"
    ? data.information.region
    : "";
  const countryLabel =
    lang === "th" && countryCode && TH_COUNTRY[countryCode]
      ? TH_COUNTRY[countryCode]
      : data?.information.region_name || "";

  return (
    <div className="mx-auto max-w-[1520px] space-y-5 p-[var(--x1t-pad)]">
      <header className="flex flex-wrap items-start justify-between gap-3 border-b border-[var(--border)] pb-4 sm:items-end">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h1 className="text-xl font-semibold tracking-tight text-[var(--text)]">{t.title}</h1>
            <span className="rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[11px] font-medium text-[var(--text2)]">
              H.264 Profile Audit
            </span>
          </div>
          <p className="mt-1 text-sm text-[var(--muted)]">{t.sub}</p>
        </div>
        <button
          type="button"
          onClick={() => setShowOpts((v) => !v)}
          className={`inline-flex h-9 shrink-0 items-center gap-1.5 rounded-[10px] border px-3 text-xs font-medium transition active:scale-[0.98] ${
            showOpts || cookiesFile || cookieStr
              ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
              : "border-[var(--border)] bg-[var(--surface)] text-[var(--text2)] hover:border-[var(--muted)]"
          }`}
        >
          <SlidersHorizontal className="h-3.5 w-3.5" />
          {t.options}
          {cookiesFile && <KeyRound className="h-3 w-3" />}
        </button>
      </header>

      <form onSubmit={onInspect} className="space-y-3">
        <div className="flex flex-col gap-2.5 sm:flex-row">
          <input
            type="url"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder={t.placeholder}
            className="h-11 min-w-0 flex-1 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3.5 text-sm text-[var(--text)] placeholder:text-[var(--muted)] focus:border-[var(--accent-light)] focus:outline-none"
            required
          />
          <button
            type="submit"
            disabled={loading}
            className="prism-btn-primary inline-flex h-11 w-full shrink-0 items-center justify-center gap-2 rounded-[10px] bg-[var(--accent)] px-5 text-sm font-semibold text-white transition duration-150 ease-[cubic-bezier(0.16,1,0.3,1)] hover:bg-[var(--accent-hover)] active:scale-[0.98] disabled:opacity-60 sm:w-auto"
          >
            <Search className="h-4 w-4" />
            {loading ? t.checking : t.inspect}
          </button>
        </div>

        {showOpts && (
          <div className="x1t-enter x1t-cq-checker-opts origin-top rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
            <div className="min-w-0">
              <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.cookiesFile}</div>
              <div className="flex min-w-0 gap-1.5">
                <div className="flex h-9 min-w-0 flex-1 items-center truncate rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)]" title={cookiesFile}>
                  <span className="truncate">{cookiesFile || "-"}</span>
                </div>
                {cookiesFile && (
                  <button
                    type="button"
                    onClick={() => updateCookiesFile("")}
                    className="h-9 shrink-0 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)] hover:border-[var(--muted)]"
                  >
                    {t.clear}
                  </button>
                )}
                <button
                  type="button"
                  onClick={onPickCookies}
                  className="h-9 shrink-0 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs font-medium text-[var(--text)] hover:border-[var(--muted)]"
                >
                  {t.choose}
                </button>
              </div>
            </div>

            <div className="min-w-0">
              <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.cookieStr}</div>
              <input
                type="password"
                value={cookieStr}
                onChange={(e) => setCookieStr(e.target.value)}
                placeholder="sessionid=...; tt_webid=..."
                className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs text-[var(--text)] placeholder:text-[var(--muted)]"
              />
            </div>

            <div>
              <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.timeout}</div>
              <select
                value={timeoutSec}
                onChange={(e) => setTimeoutSec(Number(e.target.value))}
                className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
              >
                {[15, 30, 60, 90].map((s) => (
                  <option key={s} value={s}>{s}s</option>
                ))}
              </select>
            </div>

            <div>
              <div className="mb-1 text-[0.6875rem] text-[var(--muted)]">{t.retries}</div>
              <select
                value={retries}
                onChange={(e) => setRetries(Number(e.target.value))}
                className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
              >
                {[0, 1, 2, 3].map((n) => (
                  <option key={n} value={n}>{n}</option>
                ))}
              </select>
            </div>
          </div>
        )}
      </form>

      {error && (
        <div className="x1t-shake rounded-[12px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-4 py-3 text-sm text-[var(--danger)]">
          {error}
        </div>
      )}

      {!data && !loading && !error && (
        <div className="prism-empty rounded-[14px] border border-[var(--border)] bg-[var(--surface)]/50">
          <div className="prism-empty-icon">
            <Search className="h-5 w-5" />
          </div>
          <div className="prism-empty-title">
            {lang === "th" ? "พร้อมตรวจสอบ" : "Ready to inspect"}
          </div>
          <div className="prism-empty-sub">
            {lang === "th"
              ? "วางลิงก์วิดีโอ TikTok ด้านบนเพื่อตรวจบิตเรต โปรไฟล์สตรีม และคะแนนสุขภาพไฟล์"
              : "Paste a TikTok video URL above to inspect bitrates, codec tiers, and stream health."}
          </div>
        </div>
      )}

      {data && (
        <div className="space-y-4">
          {/* /ui-lab-inspired 3-card KPI Strip */}
          <div className="x1t-cq-3">
            <div className="x1t-card-interactive rounded-[12px] border border-[var(--border)] bg-[var(--surface)] p-4">
              <div className="text-[11px] font-medium text-[var(--muted)]">{t.health}</div>
              <div className="mt-1 text-2xl font-semibold tracking-tight tabular-nums text-[var(--text)]">
                {data.health.score}
                <span className="ml-0.5 text-xs font-normal text-[var(--muted)]">/100</span>
              </div>
              <div className="mt-1 text-xs text-[#E5384F]">
                {GRADE_LABELS[lang][data.health.grade] || data.health.grade}
              </div>
            </div>
            <div className="x1t-card-interactive rounded-[12px] border border-[var(--border)] bg-[var(--surface)] p-4">
              <div className="text-[11px] font-medium text-[var(--muted)]">Shadowban Check</div>
              <div className="mt-1.5 flex items-center gap-1.5 text-base font-semibold text-[var(--text)]">
                {data.information.shadowban &&
                /none|clear|no|clean|ok/i.test(data.information.shadowban) ? (
                  <CheckCircle2 className="h-4 w-4 shrink-0 text-[var(--success)]" />
                ) : (
                  <ShieldAlert className="h-4 w-4 shrink-0 text-[#E5384F]" />
                )}
                <span className="truncate">
                  {data.information.shadowban || "Unknown"}
                </span>
              </div>
              <div className="mt-1 text-xs text-[var(--muted)]">
                {data.health.issues.length === 0 ? t.noIssues : `${data.health.issues.length} issue(s)`}
              </div>
            </div>
            <div className="x1t-card-interactive rounded-[12px] border border-[var(--border)] bg-[var(--surface)] p-4">
              <div className="text-[11px] font-medium text-[var(--muted)]">Best Stream Tier</div>
              <div className="mt-1.5 text-base font-semibold tabular-nums text-[var(--text)]">
                {hevc ? `HEVC ${hevc.resolution}` : browser?.resolution || "-"}
              </div>
              <div className="mt-1 truncate text-xs tabular-nums text-[var(--muted)]">
                {data.quality.vq_score != null
                  ? `${t.vqScore}: ${data.quality.vq_score.toFixed(2)}`
                  : `@${data.information.author.unique_id || "-"}`}
              </div>
            </div>
          </div>

          <div className="x1t-cq-checker-split">
            <section className="rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
              <div className="flex flex-wrap items-start justify-between gap-4">
                <div className="min-w-0 flex-1 space-y-1.5">
                  <div className="flex flex-wrap items-center gap-2 text-sm">
                    <span className="font-semibold text-[var(--text)]">
                      {data.information.author.nickname}
                    </span>
                    {data.information.author.unique_id && (
                      <span className="text-[var(--muted)]">
                        @{data.information.author.unique_id}
                      </span>
                    )}
                    {data.information.author.followers != null && (
                      <span className="text-xs tabular-nums text-[var(--muted)]">
                        {fmtNum(data.information.author.followers)} {t.followers}
                      </span>
                    )}
                    {countryCode && (
                      <span className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border)] bg-[var(--raised)] px-2.5 py-0.5 text-xs text-[var(--text2)]">
                        <span className="font-mono text-[0.625rem] font-semibold text-[var(--accent-light)]">
                          {countryCode}
                        </span>
                        <span>{countryLabel}</span>
                      </span>
                    )}
                    {data.information.shadowban && data.information.shadowban !== "Unknown" && (
                      <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2.5 py-0.5 text-xs text-[var(--text2)]">
                        Shadowban: {data.information.shadowban}
                      </span>
                    )}
                  </div>
                  {data.information.caption && (
                    <p className="max-w-[68ch] text-sm leading-relaxed text-[var(--text2)]">{data.information.caption}</p>
                  )}
                  <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs tabular-nums text-[var(--muted)]">
                    {data.quality.original.width && data.quality.original.height && (
                      <span>
                        {t.orig}: {data.quality.original.width}x{data.quality.original.height}
                      </span>
                    )}
                    {data.information.duration_seconds != null && (
                      <span>{fmtDuration(data.information.duration_seconds)}</span>
                    )}
                    {data.information.created_at && (
                      <span>{data.information.created_at.slice(0, 19).replace("T", " ")}</span>
                    )}
                    {data.information.music_title && <span>{data.information.music_title}</span>}
                  </div>
                </div>

                <div className="flex flex-wrap gap-2">
                  {hevc?.urls?.[0] && (
                    <button
                      type="button"
                      disabled={dlPick !== null}
                      onClick={() =>
                        onDownloadUrl(
                          "hevc",
                          hevc.urls![0],
                          `tiktok_${data.information.id || "video"}_${hevc.resolution}.mp4`
                        )
                      }
                      className="prism-btn-primary inline-flex h-9 items-center gap-1.5 rounded-[10px] bg-[var(--accent)] px-3.5 text-xs font-semibold text-white transition duration-150 ease-[cubic-bezier(0.16,1,0.3,1)] hover:bg-[var(--accent-hover)] active:scale-[0.98] disabled:opacity-60"
                    >
                      <Download className="h-3.5 w-3.5" />
                      {dlPick === "hevc" ? t.downloading : `${t.downloadHevc} ${hevc.resolution}`}
                    </button>
                  )}
                  {browser?.urls?.[0] && (
                    <button
                      type="button"
                      disabled={dlPick !== null}
                      onClick={() =>
                        onDownloadUrl(
                          "browser",
                          browser.urls![0],
                          `tiktok_${data.information.id || "video"}_${browser.resolution}.mp4`
                        )
                      }
                      className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3.5 text-xs font-semibold text-[var(--text)] transition hover:border-[var(--muted)] active:scale-[0.98] disabled:opacity-60"
                    >
                      <Download className="h-3.5 w-3.5" />
                      {dlPick === "browser"
                        ? t.downloading
                        : `${t.downloadBrowser} ${browser.resolution}`}
                    </button>
                  )}
                  {audioQueueUrl && (
                    <button
                      type="button"
                      disabled={dlPick !== null}
                      onClick={() =>
                        onDownloadUrl(
                          "audio",
                          audioQueueUrl,
                          `tiktok_${data.information.id || "audio"}.mp3`
                        )
                      }
                      className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs font-medium text-[var(--text2)] transition hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98]"
                    >
                      <Music className="h-3.5 w-3.5" />
                      {t.downloadAudio}
                    </button>
                  )}
                  {videoQueueUrl && (
                    <button
                      type="button"
                      onClick={() =>
                        queueInDownloader(
                          {
                            url: videoQueueUrl,
                            mediaType: "video",
                            source: "checker",
                            title: data.information.caption || `TikTok ${data.information.id || ""}`.trim(),
                          },
                          { switchTab: true }
                        )
                      }
                      className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-3 text-xs font-medium text-[var(--accent-light)] transition hover:bg-[var(--accent)] hover:text-white active:scale-[0.98]"
                    >
                      <ListPlus className="h-3.5 w-3.5" />
                      {t.queueVideo}
                    </button>
                  )}
                  {audioQueueUrl && (
                    <button
                      type="button"
                      onClick={() =>
                        queueInDownloader(
                          {
                            url: audioQueueUrl,
                            mediaType: "audio",
                            source: "checker",
                            title:
                              data.information.music_title ||
                              `TikTok Audio ${data.information.id || ""}`.trim(),
                          },
                          { switchTab: true }
                        )
                      }
                      className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs font-medium text-[var(--text2)] transition hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98]"
                    >
                      <Music className="h-3.5 w-3.5" />
                      {t.queueAudio}
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={onCopyJson}
                    className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs font-medium text-[var(--text2)] transition hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98]"
                  >
                    {copied ? <Check className="x1t-pop h-3.5 w-3.5 text-[var(--success)]" /> : <Copy className="h-3.5 w-3.5" />}
                    {copied ? t.copied : t.copyJson}
                  </button>
                  {data.meta?.url && (
                    <a
                      href={data.meta.url}
                      target="_blank"
                      rel="noopener noreferrer"
                      className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs font-medium text-[var(--text2)] transition hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98]"
                    >
                      <ExternalLink className="h-3.5 w-3.5" />
                      {t.openTikTok}
                    </a>
                  )}
                </div>
              </div>

              {savedPath && (
                <div className="mt-3 flex items-center justify-between gap-3 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2 text-xs">
                  <span className="truncate text-[var(--success)]">
                    {t.savedTo}: {savedPath}
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      void invoke("reveal_file", { path: savedPath }).catch((err) =>
                        setError(typeof err === "string" ? err : String(err))
                      );
                    }}
                    className="inline-flex shrink-0 items-center gap-1 rounded-md border border-[var(--border)] px-2.5 py-1 text-[var(--text)] transition hover:bg-[var(--hover)] active:scale-[0.98]"
                  >
                    <FolderOpen className="h-3.5 w-3.5" />
                    {t.reveal}
                  </button>
                </div>
              )}
            </section>

            <section className="rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
                  <Sparkles className="h-4 w-4 text-[var(--accent-light)]" />
                  {t.health}
                </div>
                <div className="flex items-center gap-3 text-sm">
                  {data.quality.vq_score != null && (
                    <span className="tabular-nums text-[var(--muted)]">
                      {t.vqScore}: {data.quality.vq_score.toFixed(2)}
                    </span>
                  )}
                  <span className="rounded-full border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-3 py-0.5 font-semibold tabular-nums text-[var(--accent-light)]">
                    {data.health.score}/100 ({GRADE_LABELS[lang][data.health.grade] || data.health.grade})
                  </span>
                </div>
              </div>
              {data.health.issues.length === 0 ? (
                <p className="mt-2 text-xs text-[var(--success)]">{t.noIssues}</p>
              ) : (
                <ul className="mt-2.5 flex flex-wrap gap-2">
                  {data.health.issues.map((issue) => (
                    <li
                      key={issue}
                      className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border)] bg-[var(--raised)] px-3 py-1 text-xs text-[var(--text2)]"
                    >
                      <ShieldAlert className="h-3.5 w-3.5 text-[var(--accent-light)]" />
                      {ISSUE_LABELS[lang][issue] || issue}
                    </li>
                  ))}
                </ul>
              )}
              {data.quality.notes.length > 0 && (
                <div className="mt-2.5 space-y-1 text-xs text-[var(--muted)]">
                  {data.quality.notes.map((n) => (
                    <p key={n}>{lang === "th" ? NOTE_TH[n] || n : n}</p>
                  ))}
                </div>
              )}
            </section>
          </div>

          <section className="x1t-cq-6">
            {stats.map(([label, val], idx) => (
              <div
                key={String(label)}
                style={{ animationDelay: `${idx * 35}ms` }}
                className="x1t-enter rounded-[12px] border border-[var(--border)] bg-[var(--surface)] px-3.5 py-3"
              >
                <div className="text-xs text-[var(--muted)]">{label}</div>
                <div className="mt-1 text-lg font-semibold tabular-nums text-[var(--text)]">
                  {fmtNum(Number(val))}
                </div>
              </div>
            ))}
          </section>

          <FpsComparisonCard data={data} sourceUrl={url} lang={lang} />

          <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
            <div className="border-b border-[var(--border)] px-4 py-3 text-sm font-semibold text-[var(--text)]">
              {t.tiers}
            </div>
            <div className="overflow-x-auto">
              <table className="w-full text-left text-xs">
                <thead className="border-b border-[var(--border)] bg-[var(--raised)] text-[var(--muted)]">
                  <tr>
                    <th className="px-4 py-2.5 font-medium">{t.source}</th>
                    <th className="px-4 py-2.5 font-medium">{t.res}</th>
                    <th className="px-4 py-2.5 font-medium">{t.fps}</th>
                    <th className="px-4 py-2.5 font-medium">{t.bitrate}</th>
                    <th className="px-4 py-2.5 font-medium">{t.codec}</th>
                    <th className="px-4 py-2.5 font-medium">{t.size}</th>
                    <th className="px-4 py-2.5 text-right font-medium">{t.action}</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--border)] text-[var(--text2)]">
                  {rows.map(({ label, stream }, i) => (
                    <tr key={`${label}-${stream.gear_name}-${i}`} className="hover:bg-[var(--raised)]/60">
                      <td className="px-4 py-2.5">
                        <div className="font-medium text-[var(--text)]">{label}</div>
                        <div className="font-mono text-[0.6875rem] text-[var(--muted)]">{stream.gear_name}</div>
                      </td>
                      <td className="whitespace-nowrap px-4 py-2.5 tabular-nums">
                        {stream.width && stream.height ? `${stream.width}x${stream.height}` : stream.resolution}
                      </td>
                      <td className="whitespace-nowrap px-4 py-2.5 tabular-nums">{stream.fps ?? "-"}</td>
                      <td className="whitespace-nowrap px-4 py-2.5 tabular-nums">
                        {stream.bitrate_mbps != null ? `${stream.bitrate_mbps} Mbps` : "-"}
                      </td>
                      <td className="whitespace-nowrap px-4 py-2.5 font-mono uppercase">{stream.codec}</td>
                      <td className="whitespace-nowrap px-4 py-2.5 tabular-nums">
                        {stream.size_mb != null ? `${stream.size_mb} MB` : "-"}
                      </td>
                      <td className="whitespace-nowrap px-4 py-2.5 text-right">
                        {stream.urls?.[0] ? (
                          <button
                            type="button"
                            disabled={dlPick !== null}
                            onClick={() =>
                              onDownloadUrl(
                                `row-${i}`,
                                stream.urls![0],
                                `tiktok_${data.information.id || "video"}_${stream.gear_name || stream.resolution}.mp4`
                              )
                            }
                            className="inline-flex h-7 items-center gap-1 rounded-[7px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[0.6875rem] font-medium text-[var(--text)] transition hover:border-[var(--muted)] active:scale-[0.98] disabled:opacity-50"
                          >
                            <Download className="h-3 w-3" />
                            {dlPick === `row-${i}` ? "..." : "MP4"}
                          </button>
                        ) : (
                          "-"
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </section>
        </div>
      )}

      <section className="rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
              <Clock className="h-4 w-4 text-[var(--accent-light)]" />
              {t.bestTimesTitle}
            </div>
            <p className="mt-0.5 text-xs text-[var(--muted)]">{t.bestTimesSub}</p>
          </div>
          {btReport && (
            <button
              type="button"
              onClick={onCopyBestTimes}
              className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs font-medium text-[var(--text)] transition hover:border-[var(--muted)] active:scale-[0.98]"
            >
              {btCopied ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
              {btCopied ? t.copied : t.bestTimesCopy}
            </button>
          )}
        </div>

        <form onSubmit={onAnalyzeBestTimes} className="mt-3 flex flex-col gap-2.5 sm:flex-row">
          <input
            type="text"
            value={btHandle}
            onChange={(e) => setBtHandle(e.target.value)}
            placeholder={t.bestTimesPlaceholder}
            className="h-10 min-w-0 flex-1 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-sm text-[var(--text)] placeholder:text-[var(--muted)] focus:border-[var(--accent-light)] focus:outline-none"
            required
          />
          <button
            type="submit"
            disabled={btLoading}
            className="inline-flex h-10 shrink-0 items-center justify-center gap-2 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-4 text-xs font-semibold text-[var(--text)] transition hover:border-[var(--muted)] active:scale-[0.98] disabled:opacity-60"
          >
            <Clock className="h-3.5 w-3.5" />
            {btLoading ? t.bestTimesRunning : t.bestTimesRun}
          </button>
        </form>

        {btError && (
          <div className="mt-3 rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-3.5 py-2.5 text-xs text-[var(--danger)]">
            {btError}
          </div>
        )}

        {btReport && (
          <div className="mt-3 space-y-2">
            <div className="text-xs font-medium text-[var(--text2)]">
              Best times — @{btReport.handle}
            </div>
            {btReport.slots.length === 0 ? (
              <div className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3.5 py-2.5 text-xs text-[var(--muted)]">
                {t.bestTimesEmpty}
              </div>
            ) : (
              (() => {
                const maxEng = Math.max(
                  0.01,
                  ...btReport.slots.map((s) => s.avg_engagement)
                );
                const safeIdx = Math.min(selectedBtSlot, btReport.slots.length - 1);
                const activeSlot = btReport.slots[safeIdx];
                const actHh = String(activeSlot.hour).padStart(2, "0");
                const actNextHh = String((activeSlot.hour + 1) % 24).padStart(2, "0");
                return (
                  <div className="space-y-3">
                    <div
                      className="grid items-end gap-2 rounded-[12px] border border-[var(--border)] bg-[var(--bg)] p-3 pt-4"
                      style={{
                        gridTemplateColumns: `repeat(${btReport.slots.length}, minmax(0, 1fr))`,
                        height: 170,
                      }}
                    >
                      {btReport.slots.map((slot, idx) => {
                        const hh = String(slot.hour).padStart(2, "0");
                        const active = idx === safeIdx;
                        const pct = Math.max(16, Math.round((slot.avg_engagement / maxEng) * 100));
                        return (
                          <button
                            key={`${slot.weekday}-${slot.hour}`}
                            type="button"
                            onClick={() => setSelectedBtSlot(idx)}
                            className="group flex h-full flex-col items-center justify-end gap-1.5"
                          >
                            <span
                              className={`text-[10.5px] font-medium tabular-nums ${
                                active
                                  ? "text-[var(--text)]"
                                  : "text-[var(--muted)] group-hover:text-[var(--text2)]"
                              }`}
                            >
                              {slot.avg_engagement.toFixed(1)}%
                            </span>
                            <div
                              className={`x1t-t-surface w-full rounded-t-[6px] border ${
                                active
                                  ? "border-[#E5384F] bg-[#E5384F]"
                                  : "border-[var(--border)] bg-[var(--raised)] group-hover:bg-[var(--hover)]"
                              }`}
                              style={{ height: `${pct}%` }}
                            />
                            <span
                              className={`truncate text-[10.5px] tabular-nums ${
                                active ? "font-semibold text-[var(--text)]" : "text-[var(--muted)]"
                              }`}
                            >
                              {slot.weekday.slice(0, 3)} {hh}h
                            </span>
                          </button>
                        );
                      })}
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-[9px] border border-[#E5384F]/30 bg-[rgba(229,56,79,0.1)] px-3.5 py-2.5 text-xs">
                      <span className="font-semibold tabular-nums text-[var(--text)]">
                        #{safeIdx + 1} · {activeSlot.weekday} {actHh}:00–{actNextHh}:00 UTC+7
                      </span>
                      <span className="tabular-nums text-[var(--text2)]">
                        {activeSlot.avg_engagement.toFixed(2)}% avg · {activeSlot.post_count} posts
                      </span>
                    </div>

                    <ul className="space-y-1.5">
                      {btReport.slots.map((slot, idx) => {
                        const hh = String(slot.hour).padStart(2, "0");
                        const nextHh = String((slot.hour + 1) % 24).padStart(2, "0");
                        const active = idx === safeIdx;
                        return (
                          <li key={`row-${slot.weekday}-${slot.hour}`}>
                            <button
                              type="button"
                              onClick={() => setSelectedBtSlot(idx)}
                              className={`flex w-full flex-wrap items-center justify-between gap-2 rounded-[10px] border px-3.5 py-2 text-left text-xs transition-colors ${
                                active
                                  ? "border-[#E5384F]/45 bg-[rgba(229,56,79,0.14)]"
                                  : "border-[var(--border)] bg-[var(--raised)] hover:border-[var(--border-strong)]"
                              }`}
                            >
                              <span className="font-semibold tabular-nums text-[var(--text)]">
                                {idx + 1}. {slot.weekday} {hh}:00–{nextHh}:00 UTC+7
                              </span>
                              <span className="tabular-nums text-[var(--text2)]">
                                {slot.avg_engagement.toFixed(2)}% avg · {slot.post_count} posts
                              </span>
                            </button>
                          </li>
                        );
                      })}
                    </ul>
                  </div>
                );
              })()
            )}
            <div className="text-[0.6875rem] tabular-nums text-[var(--muted)]">
              {btReport.analyzed_videos} videos analysed · times in UTC+7 (Bangkok)
            </div>
          </div>
        )}
      </section>
    </div>
  );
}
