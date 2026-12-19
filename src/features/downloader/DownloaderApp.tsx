"use client";

import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import dynamic from "next/dynamic";
import {
  fetchInfo,
  previewUrls,
  enqueueDownload,
  cancelQueueItem,
  pauseQueueItem,
  resumeQueueItem,
  retryQueueItem,
  clearFinishedQueue,
  deleteHistoryItem,
  fetchHistory,
  clearHistory,
  getAppSettings,
  updateAppSettings,
  DEFAULT_FALLBACK_SETTINGS,
  readStoredSettings,
  openSaveFolder,
  downloadFile,
  createQueueEventSource,
  clearBridgeSession,
  getYtDlpStatus,
  updateYtDlp,
  ApiRequestError,
  MediaInfo,
  PreviewEntry,
  QueueItem,
  DownloadFormat,
  AppSettings,
  HistoryItem,
  YtDlpStatus,
} from "./api";
import { invoke } from "@/lib/tauri";
import {
  AUTO_QUEUE_CHANGE_EVENT,
  AutoQueueConfig,
  buildAutoQueueDedupKey,
  DEFAULT_AUTO_QUEUE_CONFIG,
  inferPlatformProfile,
  isPatchableVideoFile,
  readAutoQueueConfig,
  shouldAutoQueueDownload,
} from "@/features/hub/autoQueue";
import { sendToFpsPatcher, useHandoff } from "@/features/hub/handoff";
import { CheckCircle2 } from "lucide-react";
import { readStoredLang } from "@/features/system/lang";
import type { Lang } from "@/lib/theme";
import type { DownloaderTelemetry } from "./BridgeGate";
import { SvgSprite, Icon } from "./components/Icons";
import { Sidebar, SidebarView } from "./components/Sidebar";
import { UrlBar } from "./components/UrlBar";
import { PreviewCard, DownloadChoices, DownloadMode } from "./components/PreviewCard";
import { DownloadCard } from "./components/DownloadCard";
import { Switch } from "./components/Switch";

const HistoryView = dynamic(
  () => import("./components/HistoryView").then((m) => m.HistoryView),
  { ssr: false }
);
const SettingsView = dynamic(
  () => import("./components/SettingsView").then((m) => m.SettingsView),
  { ssr: false }
);
import {
  APPEARANCE_CHANGE_EVENT,
  AppearanceSettings,
  DEFAULT_APPEARANCE,
  applyAppearance,
  readAppearance,
  saveAppearance,
} from "./appearance";

const HISTORY_STORAGE_KEY = "ud_history_v1";

const PLATFORM_PATTERNS: Array<[string, RegExp]> = [
  ["YouTube", /youtu/i],
  ["Spotify", /spotify/i],
  ["Apple Music", /music\.apple\.com|apple music/i],
  ["TikTok", /tiktok/i],
  ["Instagram", /instagram/i],
  ["X", /twitter\.com|\bx\.com/i],
  ["Facebook", /facebook|fb\./i],
  ["Twitch", /twitch/i],
  ["Kick", /kick\.com/i],
  ["Bilibili", /bilibili/i],
  ["Reddit", /reddit/i],
  ["Pinterest", /pinterest|pin\.it/i],
  ["Vimeo", /vimeo/i],
  ["SoundCloud", /soundcloud/i],
  ["Bandcamp", /bandcamp/i],
];

function detectPlatformName(url: string): string {
  const found = PLATFORM_PATTERNS.find(([, re]) => re.test(url));
  return found ? found[0] : "";
}

function isMusicPlatform(value?: string): boolean {
  return /spotify|apple/i.test(value || "");
}

function parseUrls(value: string): string[] {
  const urls: string[] = [];
  for (const part of value.split(/[\s,]+/)) {
    const candidate = part.trim();
    if (/^https?:\/\//i.test(candidate) && !urls.includes(candidate)) {
      urls.push(candidate);
    }
  }
  return urls;
}

async function readClipboardText(): Promise<string> {
  try {
    return await invoke<string>("read_clipboard_text");
  } catch {
    return navigator.clipboard.readText();
  }
}

const AUTH_FETCH_ERROR_RE =
  /login|log in|cookie|403|forbidden|rate.?limit|too many requests|could not copy/i;

function friendlyFetchError(message: string): string {
  if (!AUTH_FETCH_ERROR_RE.test(message)) return message;
  if (/could not copy|cookie.{0,40}(lock|in use)/i.test(message)) {
    return "The browser's cookie database is locked. Close Chrome or Edge, then retry.";
  }
  if (/rate.?limit|too many requests/i.test(message)) {
    return "The site is rate-limiting anonymous requests. Wait a minute, then retry.";
  }
  return "This link may need a signed-in browser session. Use the installed app for cookie support.";
}

function PreviewSkeleton() {
  return (
    <div className="sk" role="status" aria-label="Loading preview">
      <div className="sk-thumb" />
      <div className="sk-body">
        <div className="sk-line w80" />
        <div className="sk-line w40" />
        <div className="sk-line w60" />
      </div>
    </div>
  );
}

function mapSelectionToFormatQuality(
  mode: DownloadMode,
  selectedOption: string
): { format: DownloadFormat; quality: string } {
  if (mode === "Images") {
    return { format: "images", quality: "" };
  }
  if (mode === "Audio") {
    if (selectedOption === "M4A") return { format: "m4a", quality: "0" };
    if (selectedOption === "OPUS") return { format: "opus", quality: "0" };
    return { format: "mp3", quality: "320" };
  }
  const q = selectedOption.toLowerCase() === "best"
    ? "best"
    : selectedOption.replace(/p$/i, "") || "best";
  return { format: "mp4", quality: q };
}

export interface DownloaderAppProps {
  embedded?: boolean;
  activeView?: SidebarView;
  onSelectView?: (v: SidebarView) => void;
  onTelemetry?: (telemetry: DownloaderTelemetry) => void;
  focusUrlSignal?: number;
}

type QueueFilter = "all" | "active" | "waiting" | "completed" | "failed";

export default function DownloaderApp({
  embedded = false,
  activeView: controlledView,
  onSelectView,
  onTelemetry,
  focusUrlSignal = 0,
}: DownloaderAppProps) {
  const [internalView, setInternalView] = useState<SidebarView>("dl");
  const activeView = controlledView ?? internalView;
  const [visitedViews, setVisitedViews] = useState<Record<SidebarView, boolean>>({
    dl: true,
    q: false,
    h: false,
    s: false,
  });
  const [queueFilter, setQueueFilter] = useState<QueueFilter>("all");
  const [url, setUrl] = useState("");
  const [detectedPlatform, setDetectedPlatform] = useState("");
  const [loadingInfo, setLoadingInfo] = useState(false);
  const [errorMsg, setErrorMsg] = useState("");
  const [info, setInfo] = useState<MediaInfo | null>(null);
  const [mode, setMode] = useState<DownloadMode>("Video");
  const [selectedOption, setSelectedOption] = useState("Best");
  const [startingDownload, setStartingDownload] = useState(false);

  const [queueItems, setQueueItems] = useState<QueueItem[]>([]);
  const [historyItems, setHistoryItems] = useState<HistoryItem[]>([]);
  const [connectionError, setConnectionError] = useState<string | null>(null);
  const [appearance, setAppearance] = useState<AppearanceSettings>(DEFAULT_APPEARANCE);
  const [appearanceReady, setAppearanceReady] = useState(false);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_FALLBACK_SETTINGS);
  const [ytDlpStatus, setYtDlpStatus] = useState<YtDlpStatus | null>(null);
  const [installingYtDlp, setInstallingYtDlp] = useState(false);
  const [lang, setLang] = useState<Lang>(readStoredLang);
  const [autoQueueConfig, setAutoQueueConfig] = useState<AutoQueueConfig>(DEFAULT_AUTO_QUEUE_CONFIG);
  const [autoQueueToast, setAutoQueueToast] = useState<string | null>(null);

  const prevQueueStatusRef = useRef<Map<string, QueueItem["status"]>>(new Map());
  const autoQueuedKeysRef = useRef<Set<string>>(new Set());
  const autoQueueToastTimerRef = useRef<number | null>(null);
  const queueItemsRef = useRef<QueueItem[]>(queueItems);
  queueItemsRef.current = queueItems;
  const handoffInFlightRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    setAutoQueueConfig(readAutoQueueConfig());
    const syncAutoQueue = (event: Event) => {
      const detail = (event as CustomEvent<AutoQueueConfig>).detail;
      setAutoQueueConfig(detail ?? readAutoQueueConfig());
    };
    window.addEventListener(AUTO_QUEUE_CHANGE_EVENT, syncAutoQueue);
    return () => {
      window.removeEventListener(AUTO_QUEUE_CHANGE_EVENT, syncAutoQueue);
      if (autoQueueToastTimerRef.current !== null) {
        window.clearTimeout(autoQueueToastTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    const onLangChange = (event: Event) => {
      const next = (event as CustomEvent<unknown>).detail;
      if (next === "th" || next === "en") setLang(next);
    };
    window.addEventListener("x1t:lang-change", onLangChange);
    return () => window.removeEventListener("x1t:lang-change", onLangChange);
  }, []);

  const lastClipboardRef = useRef("");
  const settingsRef = useRef<AppSettings>(settings);
  settingsRef.current = settings;
  const urlRef = useRef(url);
  urlRef.current = url;
  const infoRef = useRef(info);
  infoRef.current = info;
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const selectedOptionRef = useRef(selectedOption);
  selectedOptionRef.current = selectedOption;

  const selectView = useCallback(
    (next: SidebarView) => {
      if (onSelectView) {
        onSelectView(next);
      } else {
        setInternalView(next);
      }
      setVisitedViews((prev) => (prev[next] ? prev : { ...prev, [next]: true }));
    },
    [onSelectView]
  );

  const showTimedToast = useCallback((message: string) => {
    setAutoQueueToast(message);
    if (autoQueueToastTimerRef.current !== null) {
      window.clearTimeout(autoQueueToastTimerRef.current);
    }
    autoQueueToastTimerRef.current = window.setTimeout(() => {
      setAutoQueueToast(null);
      autoQueueToastTimerRef.current = null;
    }, 3500);
  }, []);

  useHandoff("downloader", (payload) => {
    const targetUrl = payload.url?.trim();
    if (!targetUrl) return;
    const mediaType = payload.mediaType === "audio" ? "audio" : "video";
    const format: DownloadFormat = mediaType === "audio" ? "mp3" : "mp4";
    const quality = mediaType === "audio" ? "320" : "best";
    const dedupKey = `${mediaType}:${targetUrl.toLowerCase()}`;

    const alreadyQueued = queueItemsRef.current.some((item) => {
      if (
        item.status !== "queued" &&
        item.status !== "downloading" &&
        item.status !== "paused"
      ) {
        return false;
      }
      const sameUrl = item.url.trim().toLowerCase() === targetUrl.toLowerCase();
      if (!sameUrl) return false;
      const itemIsAudio = item.format === "mp3" || item.format === "m4a" || item.format === "opus";
      return mediaType === "audio" ? itemIsAudio : item.format === "mp4";
    });

    if (alreadyQueued || handoffInFlightRef.current.has(dedupKey)) {
      selectView("q");
      showTimedToast(
        lang === "th"
          ? "ลิงก์นี้อยู่ในคิวดาวน์โหลดแล้ว"
          : "This link is already in your download queue."
      );
      return;
    }

    handoffInFlightRef.current.add(dedupKey);
    setUrl(targetUrl);
    setDetectedPlatform(detectPlatformName(targetUrl));
    setMode(mediaType === "audio" ? "Audio" : "Video");
    setSelectedOption(mediaType === "audio" ? "MP3 320k" : "Best");
    setErrorMsg("");

    void enqueueDownload(targetUrl, format, quality, payload.title, {
      socialBypass: settingsRef.current.socialBypass,
    })
      .then(() => {
        selectView("q");
        showTimedToast(
          lang === "th"
            ? mediaType === "audio"
              ? "ส่งเสียงจาก TikTok Checker เข้าคิวแล้ว"
              : "ส่งวิดีโอจาก TikTok Checker เข้าคิวแล้ว"
            : mediaType === "audio"
              ? "Queued audio track from TikTok Checker."
              : "Queued video from TikTok Checker."
        );
      })
      .catch((e: unknown) => {
        selectView("dl");
        setErrorMsg(e instanceof Error ? e.message : "Failed to queue link from Checker");
      })
      .finally(() => {
        handoffInFlightRef.current.delete(dedupKey);
      });
  });

  useEffect(() => {
    setVisitedViews((prev) => (prev[activeView] ? prev : { ...prev, [activeView]: true }));
  }, [activeView]);

  useEffect(() => {
    if (focusUrlSignal <= 0) return;
    selectView("dl");
    const raf = window.requestAnimationFrame(() => {
      const input = document.getElementById("url") as HTMLInputElement | null;
      input?.focus();
      input?.select();
    });
    return () => window.cancelAnimationFrame(raf);
  }, [focusUrlSignal, selectView]);

  const lastAppearanceJsonRef = useRef("");

  useEffect(() => {
    const initial = readAppearance();
    lastAppearanceJsonRef.current = JSON.stringify(initial);
    setAppearance(initial);
    setAppearanceReady(true);

    const onExternalAppearance = (event: Event) => {
      const detail = (event as CustomEvent<AppearanceSettings>).detail ?? readAppearance();
      const serialized = JSON.stringify(detail);
      if (serialized === lastAppearanceJsonRef.current) return;
      lastAppearanceJsonRef.current = serialized;
      setAppearance(detail);
    };
    window.addEventListener(APPEARANCE_CHANGE_EVENT, onExternalAppearance);
    return () => window.removeEventListener(APPEARANCE_CHANGE_EVENT, onExternalAppearance);
  }, []);

  useEffect(() => {
    if (!appearanceReady) return;
    const serialized = JSON.stringify(appearance);
    if (serialized !== lastAppearanceJsonRef.current) {
      lastAppearanceJsonRef.current = serialized;
      saveAppearance(appearance);
    } else {
      applyAppearance(appearance);
    }
    if (appearance.theme !== "system") return;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const syncSystemTheme = () => applyAppearance(appearance);
    media.addEventListener("change", syncSystemTheme);
    return () => media.removeEventListener("change", syncSystemTheme);
  }, [appearance, appearanceReady]);

  useEffect(() => {
    const loadLegacy = () => {
      try {
        const raw = localStorage.getItem(HISTORY_STORAGE_KEY);
        if (!raw) return;
        const parsed: HistoryItem[] = JSON.parse(raw);
        if (Array.isArray(parsed)) {
          setHistoryItems(parsed);
        }
      } catch {}
    };

    fetchHistory()
      .then((items) => {
        if (items.length > 0) {
          setHistoryItems(items);
        } else {
          loadLegacy();
        }
      })
      .catch(loadLegacy);

    getAppSettings().then(async (loaded) => {
      setSettings((prev) => ({
        ...prev,
        ...loaded,
        autoDetectClipboard: prev.autoDetectClipboard,
        notifyWhenFinished: prev.notifyWhenFinished,
        autoDownloadToBrowser: prev.autoDownloadToBrowser,
      }));
      const stored = readStoredSettings();
      const pushPatch: Partial<AppSettings> = {};
      if (stored.saveFolder) pushPatch.saveFolder = stored.saveFolder;
      if (stored.cookiesFromBrowser) pushPatch.cookiesFromBrowser = stored.cookiesFromBrowser;
      if (stored.cookiesFile !== undefined) pushPatch.cookiesFile = stored.cookiesFile;
      if (stored.audioFilenameTemplate) pushPatch.audioFilenameTemplate = stored.audioFilenameTemplate;
      if (stored.maxConcurrent) pushPatch.maxConcurrent = stored.maxConcurrent;
      if (Object.keys(pushPatch).length > 0) {
        try {
          const synced = await updateAppSettings(pushPatch);
          setSettings((prev) => ({ ...prev, ...synced }));
        } catch {}
      }
    });
  }, []);

  // Queue stream: UD serves SSE updates without token enforcement.
  useEffect(() => {
    let source: EventSource | null = null;
    let reconnectTimer: number | null = null;

    const connect = () => {
      try {
        source = createQueueEventSource();
        source.onopen = () => setConnectionError(null);
        source.onmessage = (event) => {
          try {
            const data = JSON.parse(event.data);
            const updates: QueueItem[] = Array.isArray(data)
              ? data
              : data && typeof data === "object"
                ? [data as QueueItem]
                : [];
            if (updates.length === 0) return;
            setQueueItems((prev) => {
              const next = [...prev];
              for (const update of updates) {
                const index = next.findIndex((item) => item.id === update.id);
                if (index >= 0) {
                  next[index] = { ...next[index], ...update };
                } else if (
                  update.id &&
                  (update.status === "queued" ||
                    update.status === "downloading" ||
                    update.status === "paused")
                ) {
                  next.push(update);
                }
              }
              return next;
            });
          } catch {
            // Ignore malformed SSE payloads.
          }
        };
        source.onerror = () => {
          setConnectionError("Connection to Universal Downloader lost. Reconnecting…");
          try {
            window.dispatchEvent(new CustomEvent("ud:reconnect"));
          } catch {}
          if (source) {
            source.close();
            source = null;
          }
          reconnectTimer = window.setTimeout(connect, 3000);
        };
      } catch {
        setConnectionError("Unable to open queue stream.");
      }
    };

    connect();

    return () => {
      if (reconnectTimer) window.clearTimeout(reconnectTimer);
      if (source) source.close();
    };
  }, []);

  useEffect(() => {
    let active = true;
    const poll = () => {
      getYtDlpStatus()
        .then((status) => {
          if (active) setYtDlpStatus(status);
        })
        .catch(() => {});
    };
    poll();
    const shouldPoll = Boolean(ytDlpStatus?.updating || loadingInfo || installingYtDlp);
    const timer = shouldPoll ? window.setInterval(poll, 1000) : null;
    return () => {
      active = false;
      if (timer !== null) window.clearInterval(timer);
    };
  }, [ytDlpStatus?.updating, loadingInfo, installingYtDlp]);

  const handleInstallYtDlp = useCallback(async () => {
    setInstallingYtDlp(true);
    try {
      await updateYtDlp();
      const fresh = await getYtDlpStatus().catch(() => null);
      if (fresh) setYtDlpStatus(fresh);
      setErrorMsg("");
    } catch (e: unknown) {
      const fresh = await getYtDlpStatus().catch(() => null);
      if (fresh) setYtDlpStatus(fresh);
      setErrorMsg(e instanceof Error ? e.message : "Failed to install yt-dlp.exe");
    } finally {
      setInstallingYtDlp(false);
    }
  }, []);

  const handleFetchInfo = useCallback(
    async (overrideUrl?: string) => {
      const urls = parseUrls(overrideUrl !== undefined ? overrideUrl : urlRef.current);
      setInfo(null);
      if (urls.length === 0) {
        setErrorMsg("That doesn't look like a link. Paste a full URL starting with https://");
        return;
      }
      setErrorMsg("");
      const singlePlatform = urls.length === 1 ? detectPlatformName(urls[0]) : "";
      setDetectedPlatform(singlePlatform);
      setLoadingInfo(true);
      try {
        if (urls.length === 1) {
          const media = await fetchInfo(urls[0]);
          setInfo(media);
          if (!singlePlatform && media.platform) {
            setDetectedPlatform(media.platform);
          }
          const isImagePost = media.media_type === "image" || media.media_type === "carousel";
          const isPlaylist = Boolean(media.entries?.length);
          const hasVideo = media.formats?.some(
            (f) => f.resolution && f.resolution !== "audio"
          );
          const music = isMusicPlatform(media.platform) || isMusicPlatform(urls[0]);
          if (music) {
            setMode("Audio");
            setSelectedOption("MP3 320k");
          } else if (isImagePost) {
            setMode("Images");
            setSelectedOption("Best");
          } else if (isPlaylist) {
            setMode("Video");
            setSelectedOption("Best");
          } else if (!hasVideo || media.platform === "soundcloud") {
            setMode("Audio");
            setSelectedOption("MP3 320k");
          } else {
            setMode("Video");
            setSelectedOption("Best");
          }
        } else {
          const preview = await previewUrls(urls);
          const musicBatch =
            preview.items.length > 0 &&
            preview.items.every((entry) => isMusicPlatform(entry.platform));
          setInfo({
            title: `${urls.length} links`,
            media_type: "playlist",
            platform: "Multiple",
            entries: preview.items,
            formats: [],
          });
          setMode(musicBatch ? "Audio" : "Video");
          setSelectedOption(musicBatch ? "MP3 320k" : "Best");
          if (preview.failed?.length) {
            setErrorMsg(
              `Skipped ${preview.failed.length} link${
                preview.failed.length === 1 ? "" : "s"
              } that could not be inspected.`
            );
          }
        }
      } catch (e: unknown) {
        const message = e instanceof Error ? e.message : "Failed to fetch link info";
        const backendAction = e instanceof ApiRequestError ? e.action : undefined;
        const needsSettings = backendAction === "open_settings" || AUTH_FETCH_ERROR_RE.test(message);
        setErrorMsg(
          backendAction === "open_settings" ? message : friendlyFetchError(message)
        );
        if (needsSettings) {
          // No Settings view in this phase; keep the friendly message only.
        }
      } finally {
        setLoadingInfo(false);
      }
    },
    []
  );

  useEffect(() => {
    if (!settings.autoDetectClipboard) return;
    let cancelled = false;
    let seeded = lastClipboardRef.current !== "";
    const checkClipboard = async () => {
      try {
        const text = (await readClipboardText()).trim();
        if (cancelled) return;
        const urls = parseUrls(text);
        if (urls.length === 0) {
          seeded = true;
          return;
        }
        const detected = urls[0];
        if (!seeded) {
          seeded = true;
          lastClipboardRef.current = detected;
          return;
        }
        if (detected === lastClipboardRef.current) return;
        lastClipboardRef.current = detected;
        if (document.activeElement?.id === "url") return;
        setUrl(detected);
        setDetectedPlatform(detectPlatformName(detected));
        selectView("dl");
        await handleFetchInfo(detected);
      } catch {
        // Clipboard unavailable; manual paste still works.
      }
    };
    void checkClipboard();
    window.addEventListener("focus", checkClipboard);
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void checkClipboard();
    }, 1500);
    return () => {
      cancelled = true;
      window.removeEventListener("focus", checkClipboard);
      window.clearInterval(timer);
    };
  }, [settings.autoDetectClipboard, handleFetchInfo, selectView]);

  const handleUrlChange = useCallback((val: string) => {
    setUrl(val);
    setDetectedPlatform(detectPlatformName(val));
    setErrorMsg((prev) => (prev ? "" : prev));
  }, []);

  const handlePaste = useCallback(async () => {
    try {
      const text = (await readClipboardText()).trim();
      if (text) {
        setUrl(text);
        setDetectedPlatform(detectPlatformName(text));
        await handleFetchInfo(text);
      }
    } catch {
      setErrorMsg("Clipboard access was blocked. Paste with Ctrl+V instead.");
    }
  }, [handleFetchInfo]);

  const handleModeChange = useCallback((nextMode: DownloadMode) => {
    setMode(nextMode);
    setSelectedOption(
      nextMode === "Video" ? "Best" : nextMode === "Audio" ? "MP3 320k" : "Best"
    );
  }, []);

  const handleStartDownload = useCallback(
    async (choices?: DownloadChoices) => {
      const currentInfo = infoRef.current;
      const currentUrl = urlRef.current.trim();
      if (!currentInfo || !currentUrl) return;
      setStartingDownload(true);
      setErrorMsg("");
      try {
        const { format, quality } = mapSelectionToFormatQuality(
          modeRef.current,
          selectedOptionRef.current
        );
        await enqueueDownload(currentUrl, format, quality, currentInfo.title, {
          ...choices,
          socialBypass: settingsRef.current.socialBypass,
          ...(isMusicPlatform(currentInfo.platform) || isMusicPlatform(currentUrl)
            ? {
                artist: currentInfo.artist,
                album: currentInfo.album,
                trackNumber: currentInfo.track_number,
                searchQuery: currentInfo.search_query,
                thumbnail: currentInfo.thumbnail,
              }
            : {}),
        });
        selectView("q");
      } catch (e: unknown) {
        setErrorMsg(e instanceof Error ? e.message : "Failed to start download");
      } finally {
        setStartingDownload(false);
      }
    },
    [selectView]
  );

  const handleEnqueueSelected = useCallback(
    async (entries: PreviewEntry[], choices?: DownloadChoices) => {
      const currentInfo = infoRef.current;
      if (!currentInfo || entries.length === 0) return;
      setStartingDownload(true);
      setErrorMsg("");
      try {
        const { format, quality } = mapSelectionToFormatQuality(
          modeRef.current,
          selectedOptionRef.current
        );
        const allEntries = currentInfo.entries || [];
        const isBatch = currentInfo.platform === "Multiple";
        let enqueuedCount = 0;
        let failedCount = 0;
        let lastError = "";

        for (let position = 0; position < entries.length; position += 1) {
          const entry = entries[position];
          const entryIsMusic = Boolean(entry.search_query) || isMusicPlatform(entry.platform);
          const playlistIndex = allEntries.findIndex((candidate) => candidate.url === entry.url);
          const trackNumber = isBatch
            ? undefined
            : entry.index ?? entry.track_number ?? (playlistIndex >= 0 ? playlistIndex : position) + 1;
          try {
            await enqueueDownload(entry.url, format, quality, entry.title, {
              ...choices,
              socialBypass: settingsRef.current.socialBypass,
              trackNumber,
              ...(entryIsMusic
                ? {
                    artist: entry.artist,
                    album: entry.album,
                    searchQuery: entry.search_query,
                    thumbnail: entry.thumbnail,
                  }
                : {}),
              ...(isBatch
                ? {}
                : {
                    playlistTitle: currentInfo.title,
                    saveInSubfolder: choices?.saveInSubfolder ?? true,
                  }),
            });
            enqueuedCount += 1;
          } catch (err: unknown) {
            failedCount += 1;
            lastError = err instanceof Error ? err.message : "Failed to enqueue link";
          }
        }

        if (enqueuedCount > 0) {
          selectView("q");
          if (failedCount > 0) {
            showTimedToast(
              `Queued ${enqueuedCount} item${enqueuedCount === 1 ? "" : "s"}; skipped ${failedCount} unavailable.`
            );
          }
        } else {
          setErrorMsg(lastError || "Failed to enqueue selected links");
        }
      } finally {
        setStartingDownload(false);
      }
    },
    [selectView, showTimedToast]
  );

  const handleCancelQueueItem = useCallback(async (jobId: string) => {
    setQueueItems((prev) => prev.filter((i) => i.id !== jobId));
    try {
      await cancelQueueItem(jobId);
    } catch {}
  }, []);

  const handlePauseQueueItem = useCallback(async (jobId: string) => {
    setQueueItems((prev) =>
      prev.map((item) =>
        item.id === jobId
          ? {
              ...item,
              status: "paused" as const,
              speed: 0,
              speed_bps: 0,
              eta: undefined,
              stage: undefined,
            }
          : item
      )
    );
    try {
      await pauseQueueItem(jobId);
    } catch {}
  }, []);

  const handleResumeQueueItem = useCallback(async (jobId: string) => {
    setQueueItems((prev) =>
      prev.map((item) =>
        item.id === jobId
          ? {
              ...item,
              status: "queued" as const,
              speed: 0,
              speed_bps: 0,
              eta: undefined,
              stage: undefined,
              error: undefined,
              error_code: undefined,
            }
          : item
      )
    );
    try {
      await resumeQueueItem(jobId);
    } catch {}
  }, []);

  const handleRetryQueueItem = useCallback(async (jobId: string) => {
    setQueueItems((prev) =>
      prev.map((item) =>
        item.id === jobId
          ? {
              ...item,
              status: "queued" as const,
              progress: 0,
              speed: 0,
              speed_bps: 0,
              eta: undefined,
              stage: undefined,
              filename: undefined,
              error: undefined,
              error_code: undefined,
              retry_count: 0,
            }
          : item
      )
    );
    try {
      await retryQueueItem(jobId);
    } catch {}
  }, []);

  const handleClearFinished = useCallback(async () => {
    setQueueItems((prev) => prev.filter((item) => item.status !== "completed" && item.status !== "done"));
    try {
      await clearFinishedQueue();
    } catch {}
  }, []);

  const handleRedownload = useCallback(
    async (item: HistoryItem) => {
      try {
        await enqueueDownload(item.url, item.format, item.quality, item.title, {
          startTime: item.start_time,
          endTime: item.end_time,
          preset: item.preset,
          socialBypass: item.social_bypass,
        });
        selectView("q");
      } catch {}
    },
    [selectView]
  );

  const handleDeleteHistoryItem = useCallback((item: HistoryItem) => {
    setHistoryItems((prev) => {
      const updated = prev.filter((entry) => entry.id !== item.id);
      try {
        localStorage.setItem(HISTORY_STORAGE_KEY, JSON.stringify(updated));
      } catch {}
      return updated;
    });
    deleteHistoryItem(item.id).catch(() => {});
  }, []);

  const handleClearHistory = useCallback(() => {
    setHistoryItems([]);
    try {
      localStorage.setItem(HISTORY_STORAGE_KEY, JSON.stringify([]));
    } catch {}
    clearHistory().catch(() => {});
  }, []);

  const handleUpdateSettings = useCallback(async (patch: Partial<AppSettings>) => {
    const previous = settingsRef.current;
    setSettings((prev) => ({ ...prev, ...patch }));
    try {
      const saved = await updateAppSettings(patch);
      setSettings((prev) => ({
        ...saved,
        autoDetectClipboard: prev.autoDetectClipboard,
        notifyWhenFinished: prev.notifyWhenFinished,
        autoDownloadToBrowser: prev.autoDownloadToBrowser,
      }));
    } catch (e: unknown) {
      setSettings(previous);
      setConnectionError(e instanceof Error ? e.message : "Failed to save settings");
    }
  }, []);

  const handleUpdateAppearance = useCallback((patch: Partial<AppearanceSettings>) => {
    setAppearance((current) => ({ ...current, ...patch }));
  }, []);

  const handleToggleTheme = useCallback(() => {
    const currentTheme = document.documentElement.dataset.theme === "light" ? "light" : "dark";
    handleUpdateAppearance({ theme: currentTheme === "dark" ? "light" : "dark" });
  }, [handleUpdateAppearance]);

  const handlePickFolder = useCallback(async () => {
    try {
      const picked = await invoke<string | null>("pick_folder", {
        current: settingsRef.current.saveFolder,
      });
      if (picked) await handleUpdateSettings({ saveFolder: picked });
    } catch {}
  }, [handleUpdateSettings]);

  const handlePickCookiesFile = useCallback(async () => {
    try {
      const picked = await invoke<string | null>("pick_cookies_file");
      if (picked) await handleUpdateSettings({ cookiesFile: picked });
    } catch {}
  }, [handleUpdateSettings]);

  const {
    activeQueueCount,
    downloadingCount,
    waitingCount,
    finishedQueueCount,
    failedQueueCount,
    totalSpeedBps,
  } = useMemo(() => {
    let active = 0;
    let downloading = 0;
    let waiting = 0;
    let finished = 0;
    let failed = 0;
    let speedBps = 0;
    for (const item of queueItems) {
      if (item.status === "downloading") {
        active += 1;
        downloading += 1;
        speedBps += item.speed_bps ?? Math.round((item.speed || 0) * 1024 * 1024);
      } else if (item.status === "queued") {
        active += 1;
        waiting += 1;
      } else if (item.status === "completed" || item.status === "done") {
        finished += 1;
      } else if (item.status === "error") {
        failed += 1;
      }
    }
    return {
      activeQueueCount: active,
      downloadingCount: downloading,
      waitingCount: waiting,
      finishedQueueCount: finished,
      failedQueueCount: failed,
      totalSpeedBps: speedBps,
    };
  }, [queueItems]);

  const filteredQueueItems = useMemo(() => {
    if (queueFilter === "all") return queueItems;
    if (queueFilter === "active") return queueItems.filter((i) => i.status === "downloading" || i.status === "paused");
    if (queueFilter === "waiting") return queueItems.filter((i) => i.status === "queued");
    if (queueFilter === "completed") return queueItems.filter((i) => i.status === "completed" || i.status === "done");
    return queueItems.filter((i) => i.status === "error");
  }, [queueItems, queueFilter]);

  useEffect(() => {
    onTelemetry?.({
      bridgeOnline: !connectionError,
      activeCount: downloadingCount,
      queuedCount: waitingCount,
      completedCount: finishedQueueCount,
      failedCount: failedQueueCount,
      historyCount: historyItems.length,
      totalSpeedBps,
      maxConcurrent: settings.maxConcurrent,
    });
  }, [
    onTelemetry,
    connectionError,
    downloadingCount,
    waitingCount,
    finishedQueueCount,
    failedQueueCount,
    historyItems.length,
    totalSpeedBps,
    settings.maxConcurrent,
  ]);

  const handleRetryFailed = useCallback(async () => {
    const failed = queueItems.filter((item) => item.status === "error");
    for (const item of failed) {
      try {
        await handleRetryQueueItem(item.id);
      } catch {}
    }
  }, [queueItems, handleRetryQueueItem]);

  const handleDownloadFile = useCallback(async (item: QueueItem) => {
    try {
      setErrorMsg("");
      await downloadFile(item.id, item.filename || item.title || `${item.platform || "file"}`);
    } catch (e: unknown) {
      const message = e instanceof Error ? e.message : "Failed to download file";
      setErrorMsg(message);
    }
  }, []);

  const handleOpenFolder = useCallback(async (filepath?: string) => {
    try {
      await openSaveFolder(filepath);
    } catch (e: unknown) {
      const message = e instanceof Error ? e.message : "";
      if (/403|forbidden|invalid token/i.test(message)) {
        clearBridgeSession();
      }
    }
  }, []);

  const handleOpenSaveFolder = useCallback(() => {
    void handleOpenFolder();
  }, [handleOpenFolder]);

  // The engine reports bare filenames; reveal and drag need an absolute path.
  const resolveDownloadPath = useCallback((filename?: string) => {
    if (!filename) return undefined;
    if (/^[a-zA-Z]:[\\/]/.test(filename) || filename.startsWith("\\\\")) return filename;
    const folder = settingsRef.current.saveFolder.replace(/[\\/]+$/, "");
    return folder ? `${folder}\\${filename}` : undefined;
  }, []);

  // shortcut: assumes the engine writes straight into the save folder; playlist subfolders fall back to it.
  // The engine's /api/open-folder only accepts directories, so files are revealed through the opener instead.
  const handleRevealFile = useCallback(
    (filename?: string) => {
      const absolute = resolveDownloadPath(filename);
      if (!absolute) {
        void handleOpenFolder();
        return;
      }
      invoke("reveal_file", { path: absolute }).catch(() => {
        void handleOpenFolder();
      });
    },
    [resolveDownloadPath, handleOpenFolder]
  );

  const handleDragOut = useCallback(
    (filename?: string) => {
      const absolute = resolveDownloadPath(filename);
      if (!absolute) return;
      invoke("drag_file_out", { path: absolute }).catch(() => {
        void handleOpenFolder();
      });
    },
    [resolveDownloadPath, handleOpenFolder]
  );

  const handleDragOutItem = useCallback(
    (item: { filename?: string }) => {
      handleDragOut(item.filename);
    },
    [handleDragOut]
  );

  const handleSendToFps = useCallback(
    (item: { filename?: string; format?: string; platform?: string; url?: string }) => {
      const filePath = resolveDownloadPath(item.filename);
      if (!filePath || !isPatchableVideoFile(filePath)) return;
      sendToFpsPatcher(
        {
          filePath,
          source: "downloader",
          suggestedProfile: inferPlatformProfile(item.platform, item.url),
          autoQueue: false,
        },
        { switchTab: true }
      );
    },
    [resolveDownloadPath]
  );

  useEffect(() => {
    for (const item of queueItems) {
      const prevStatus = prevQueueStatusRef.current.get(item.id);
      prevQueueStatusRef.current.set(item.id, item.status);
      const justCompleted =
        (item.status === "completed" || item.status === "done") &&
        prevStatus !== "completed" &&
        prevStatus !== "done";
      if (!justCompleted) continue;

      const filePath = resolveDownloadPath(item.filename);
      if (!filePath) continue;

      const dedupKey = buildAutoQueueDedupKey(item.id, filePath);
      if (autoQueuedKeysRef.current.has(dedupKey)) continue;

      if (shouldAutoQueueDownload({ ...item, filePath }, autoQueueConfig)) {
        autoQueuedKeysRef.current.add(dedupKey);
        sendToFpsPatcher(
          {
            filePath,
            source: "downloader",
            suggestedProfile: inferPlatformProfile(item.platform, item.url),
            autoQueue: true,
          },
          { switchTab: false }
        );
        const displayName = item.title || item.filename || filePath.split(/[/\\]/).pop() || filePath;
        setAutoQueueToast(
          lang === "th"
            ? `Auto-Queue ส่งเข้า FPS Patcher แล้ว: ${displayName}`
            : `Auto-queued to FPS Patcher: ${displayName}`
        );
        if (autoQueueToastTimerRef.current !== null) {
          window.clearTimeout(autoQueueToastTimerRef.current);
        }
        autoQueueToastTimerRef.current = window.setTimeout(() => {
          setAutoQueueToast(null);
          autoQueueToastTimerRef.current = null;
        }, 3500);
      }
    }
  }, [queueItems, autoQueueConfig, resolveDownloadPath, lang]);

  const clearError = useCallback(() => setConnectionError(null), []);

  return (
    <>
      <SvgSprite />
      <div className="app">
        {!embedded && (
          <Sidebar
            activeView={activeView}
            onSelectView={selectView}
            activeQueueCount={activeQueueCount}
            onToggleTheme={handleToggleTheme}
            versionText="v2.0.0"
          />
        )}

        <main>
          <div className="wrap">
            {connectionError && (
              <div className="conn-err" role="alert">
                <Icon name="x" />
                <span>{connectionError}</span>
                <button type="button" className="chip" onClick={clearError}>
                  Dismiss
                </button>
              </div>
            )}
            {autoQueueToast && (
              <div className="settings-note" role="status">
                {autoQueueToast}
              </div>
            )}
            <section className={`v ${activeView === "dl" ? "show" : ""}`} id="v-dl">
              <div className="page-head">
                <h1>Paste a link. Get the file.</h1>
                <p className="sub">Video, audio, and playlists — saved locally.</p>
              </div>

              <div className="card">
                <UrlBar
                  url={url}
                  onChange={handleUrlChange}
                  onFetch={handleFetchInfo}
                  onPaste={handlePaste}
                  loading={loadingInfo}
                  detectedPlatform={detectedPlatform}
                  error={errorMsg}
                />

                {(ytDlpStatus?.updating || installingYtDlp) && (
                  <div className="settings-note" role="status">
                    {lang === "th" ? "กำลังดาวน์โหลด yt-dlp.exe" : "Downloading yt-dlp.exe"}
                    {ytDlpStatus?.progress_pct != null
                      ? ` (${ytDlpStatus.progress_pct}%)…`
                      : "…"}
                  </div>
                )}

                {ytDlpStatus && !ytDlpStatus.installed && !ytDlpStatus.updating && !installingYtDlp && (
                  <div className="conn-err" role="status" style={{ marginTop: 12 }}>
                    <Icon name="alert" />
                    <span>
                      {ytDlpStatus.last_error
                        ? lang === "th"
                          ? `ดาวน์โหลด yt-dlp.exe อัตโนมัติไม่สำเร็จ: ${ytDlpStatus.last_error}`
                          : `yt-dlp.exe auto-download failed: ${ytDlpStatus.last_error}`
                        : lang === "th"
                          ? "ไม่พบ yt-dlp.exe ซึ่งจำเป็นสำหรับการดึงลิงก์"
                          : "yt-dlp.exe is missing and required for link extraction."}
                    </span>
                    <button
                      type="button"
                      className="chip"
                      onClick={handleInstallYtDlp}
                      disabled={installingYtDlp}
                    >
                      {ytDlpStatus.last_error
                        ? lang === "th"
                          ? "ลองติดตั้งใหม่"
                          : "Retry install"
                        : lang === "th"
                          ? "ติดตั้ง yt-dlp"
                          : "Install yt-dlp"}
                    </button>
                  </div>
                )}

                <div className="watch">
                  <div>
                    <span className="watch-label">Clipboard watch</span>
                    <span className="watch-status">
                      {settings.autoDetectClipboard
                        ? "On · copied links are detected"
                        : "Off · paste a link manually"}
                    </span>
                  </div>
                  <Switch
                    checked={settings.autoDetectClipboard}
                    onChange={(val) => handleUpdateSettings({ autoDetectClipboard: val })}
                    ariaLabel="Auto-detect copied links"
                  />
                </div>

                {loadingInfo && !info && <PreviewSkeleton />}

                {info && (
                  <PreviewCard
                    info={info}
                    mode={mode}
                    onModeChange={handleModeChange}
                    selectedOption={selectedOption}
                    onSelectOption={setSelectedOption}
                    saveFolder={settings.saveFolder}
                    onDownload={handleStartDownload}
                    downloading={startingDownload}
                    onEnqueueSelected={handleEnqueueSelected}
                    enqueueing={startingDownload}
                  />
                )}
              </div>

              {settings.autoDetectClipboard && (
                <div className="hint">
                  <Icon name="c" />
                  Tip: copy a link and it&apos;s detected automatically.
                </div>
              )}
            </section>

            <section className={`v ${activeView === "q" ? "show" : ""}`} id="v-q">
              <div className="page-head queue-head">
                <div>
                  <div className="cap">Queue</div>
                  <h2>Active downloads</h2>
                </div>
                <div className="queue-tools flex-wrap">
                  <div className="inline-flex items-center rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-0.5 text-xs tabular-nums">
                    {(
                      [
                        ["all", "All", queueItems.length],
                        ["active", "Active", downloadingCount],
                        ["waiting", "Waiting", waitingCount],
                        ["completed", "Completed", finishedQueueCount],
                        ["failed", "Failed", failedQueueCount],
                      ] as Array<[QueueFilter, string, number]>
                    ).map(([id, label, count]) => (
                      <button
                        key={id}
                        type="button"
                        onClick={() => setQueueFilter(id)}
                        className={`rounded-[7px] px-2.5 py-1 text-xs font-medium transition-colors ${
                          queueFilter === id
                            ? "bg-[var(--surface)] text-[var(--text)] ring-1 ring-[var(--border)]"
                            : "text-[var(--muted)] hover:text-[var(--text)]"
                        }`}
                      >
                        {label} <span className="ml-0.5 opacity-70">{count}</span>
                      </button>
                    ))}
                  </div>
                  {failedQueueCount > 0 && (
                    <button type="button" className="btn sm" onClick={handleRetryFailed}>
                      Retry failed ({failedQueueCount})
                    </button>
                  )}
                  {finishedQueueCount > 0 && (
                    <button type="button" className="btn sm" onClick={handleClearFinished}>
                      Clear finished
                    </button>
                  )}
                </div>
              </div>
              {filteredQueueItems.length === 0 ? (
                <div className="prism-empty rounded-[var(--r-card)] border border-[var(--border)] bg-[var(--surface)]/50">
                  <div className="prism-empty-icon">
                    <CheckCircle2 className="h-5 w-5" />
                  </div>
                  <div className="prism-empty-title">All caught up</div>
                  <div className="prism-empty-sub">
                    {queueItems.length === 0
                      ? "Nothing downloading. Paste a link to start."
                      : "No downloads match this filter."}
                  </div>
                </div>
              ) : (
                <div className="group" id="ql">
                  {filteredQueueItems.map((item) => (
                    <DownloadCard
                      key={item.id}
                      item={item}
                      lang={lang}
                      onCancel={handleCancelQueueItem}
                      onPause={handlePauseQueueItem}
                      onResume={handleResumeQueueItem}
                      onRetry={handleRetryQueueItem}
                      onDownload={handleDownloadFile}
                      onDragOut={handleDragOutItem}
                      onSendToFps={handleSendToFps}
                    />
                  ))}
                </div>
              )}
            </section>

            <section className={`v ${activeView === "h" ? "show" : ""}`} id="v-h">
              {visitedViews.h && (
                <HistoryView
                  items={historyItems}
                  lang={lang}
                  onOpenFolder={handleRevealFile}
                  onDragOut={handleDragOutItem}
                  onSendToFps={handleSendToFps}
                  onRedownload={handleRedownload}
                  onDelete={handleDeleteHistoryItem}
                  onClearAll={handleClearHistory}
                />
              )}
            </section>

            <section className={`v ${activeView === "s" ? "show" : ""}`} id="v-s">
              {visitedViews.s && (
                <SettingsView
                  settings={settings}
                  appearance={appearance}
                  active={activeView === "s"}
                  onUpdate={handleUpdateSettings}
                  onUpdateAppearance={handleUpdateAppearance}
                  onPickFolder={handlePickFolder}
                  onOpenFolder={handleOpenSaveFolder}
                  onPickCookiesFile={handlePickCookiesFile}
                />
              )}
            </section>
          </div>
        </main>
      </div>
    </>
  );
}
