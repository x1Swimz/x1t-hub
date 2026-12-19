import React, { useRef, useState } from "react";
import { ChevronDown } from "lucide-react";
import { Icon } from "./Icons";

const PLATFORMS = [
  "YouTube",
  "Spotify",
  "Apple Music",
  "TikTok",
  "Instagram",
  "X",
  "Facebook",
  "Twitch",
  "Kick",
  "Bilibili",
  "Reddit",
  "Pinterest",
  "Vimeo",
  "SoundCloud",
  "Bandcamp",
] as const;

export interface UrlBarProps {
  url: string;
  onChange: (val: string) => void;
  onFetch: (overrideUrl?: string) => void;
  onPaste: () => void;
  loading: boolean;
  detectedPlatform: string;
  error: string;
}

export const UrlBar = React.memo(function UrlBar({
  url,
  onChange,
  onFetch,
  onPaste,
  loading,
  detectedPlatform,
  error,
}: UrlBarProps) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [showSites, setShowSites] = useState(false);

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      e.preventDefault();
      onFetch();
    }
  };

  const handleInputPaste = (e: React.ClipboardEvent<HTMLInputElement>) => {
    const text = e.clipboardData.getData("text");
    if (!/[\r\n\t]/.test(text)) return;
    e.preventDefault();
    const input = e.currentTarget;
    const start = input.selectionStart ?? input.value.length;
    const end = input.selectionEnd ?? start;
    const collapsed = text.replace(/[\r\n\t]+/g, " ").trim();
    onChange(input.value.slice(0, start) + collapsed + input.value.slice(end));
    const caret = start + collapsed.length;
    requestAnimationFrame(() => {
      inputRef.current?.setSelectionRange(caret, caret);
    });
  };

  return (
    <>
      <div className="bar">
        <label className="in" htmlFor="url">
          <Icon name="dl" />
          <span hidden>Video or audio URL</span>
          <input
            ref={inputRef}
            id="url"
            placeholder="Paste one or more links…"
            autoComplete="off"
            value={url}
            onChange={(e) => onChange(e.target.value)}
            onKeyDown={handleKeyDown}
            onPaste={handleInputPaste}
          />
        </label>
        <button
          type="button"
          className="btn"
          id="paste"
          aria-label="Paste from clipboard"
          onClick={onPaste}
          disabled={loading}
        >
          <Icon name="c" />
          Paste
        </button>
        <button
          type="button"
          className="btn p"
          id="fetch"
          onClick={() => onFetch()}
          disabled={loading}
        >
          {loading ? "Fetching…" : "Fetch"}
        </button>
      </div>

      <div className="mt-3 flex flex-wrap items-center justify-between gap-2">
        <button
          type="button"
          aria-expanded={showSites}
          onClick={() => setShowSites((prev) => !prev)}
          className="inline-flex items-center gap-1.5 text-xs font-medium text-[var(--muted)] transition-colors hover:text-[var(--text)]"
        >
          <span>Supported sites ({PLATFORMS.length})</span>
          <ChevronDown
            className={`h-3.5 w-3.5 transition-transform duration-150 ${
              showSites ? "rotate-180" : ""
            }`}
          />
        </button>

        {detectedPlatform && (
          <span className="chip on">{detectedPlatform}</span>
        )}
      </div>

      {showSites && (
        <div className="chips" id="plats" aria-label="Supported sites">
          {PLATFORMS.map((platform) => {
            const isOn =
              detectedPlatform.trim().toLowerCase() === platform.toLowerCase() ||
              (platform === "X" && detectedPlatform.trim().toLowerCase() === "twitter");
            return (
              <span key={platform} className={`chip ${isOn ? "on" : ""}`}>
                {platform}
              </span>
            );
          })}
        </div>
      )}

      <div className="err" id="err" role="alert">
        {error && (
          <div className="err-box">
            <Icon name="x" />
            <span>{error}</span>
            <button
              type="button"
              className="btn sm"
              onClick={() => onFetch()}
              disabled={loading}
            >
              Retry
            </button>
          </div>
        )}
      </div>
    </>
  );
});
