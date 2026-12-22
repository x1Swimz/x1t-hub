"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowRight,
  Clock,
  Download,
  Globe,
  Layers,
  LayoutGrid,
  ListOrdered,
  Play,
  Plus,
  Search,
  Settings,
  SlidersHorizontal,
} from "lucide-react";
import type { SidebarView } from "@/features/downloader/components/Sidebar";
import type { HandoffTarget } from "@/features/hub/handoff";
import {
  SHELL_LAYOUT_OPTIONS,
  SHELL_MODULES,
  type ShellLayoutId,
} from "./shellPrefs";

interface CommandItem {
  id: string;
  group: "Modules" | "Downloader" | "Layouts" | "Actions";
  title: string;
  subtitle: string;
  hint?: string;
  onSelect: () => void;
}

interface ShellCommandPaletteProps {
  open: boolean;
  onClose: () => void;
  onSelectTab: (tab: HandoffTarget) => void;
  onSelectDlView: (view: SidebarView) => void;
  onSelectLayout: (layout: ShellLayoutId) => void;
  onAddUrl: () => void;
  onPickVideos: () => void;
  onOpenUiSettings: () => void;
  onOpenHubSettings: () => void;
  onReplayStartup: () => void;
  onToggleQueueDrawer: () => void;
  onToggleLang: () => void;
  lang: "th" | "en";
}

export function ShellCommandPalette({
  open,
  onClose,
  onSelectTab,
  onSelectDlView,
  onSelectLayout,
  onAddUrl,
  onPickVideos,
  onOpenUiSettings,
  onOpenHubSettings,
  onReplayStartup,
  onToggleQueueDrawer,
  onToggleLang,
  lang,
}: ShellCommandPaletteProps) {
  const [query, setQuery] = useState("");
  const [selectedIndex, setSelectedIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  const items = useMemo<CommandItem[]>(() => {
    const moduleItems: CommandItem[] = SHELL_MODULES.map((m) => ({
      id: `mod-${m.id}`,
      group: "Modules",
      title: m.label,
      subtitle: m.subtitle,
      hint: m.keyHint,
      onSelect: () => onSelectTab(m.id),
    }));

    const dlItems: CommandItem[] = [
      {
        id: "dl-dl",
        group: "Downloader",
        title: "Downloader: Download",
        subtitle: "Paste URL and fetch media via yt-dlp",
        onSelect: () => onSelectDlView("dl"),
      },
      {
        id: "dl-q",
        group: "Downloader",
        title: "Downloader: Queue",
        subtitle: "Active and pending yt-dlp downloads",
        onSelect: () => onSelectDlView("q"),
      },
      {
        id: "dl-h",
        group: "Downloader",
        title: "Downloader: History",
        subtitle: "Completed downloads and reveal file",
        onSelect: () => onSelectDlView("h"),
      },
      {
        id: "dl-s",
        group: "Downloader",
        title: "Downloader: Engine Settings",
        subtitle: "Output folder, cookies, concurrency, proxy",
        onSelect: () => onSelectDlView("s"),
      },
    ];

    const layoutItems: CommandItem[] = SHELL_LAYOUT_OPTIONS.map((l) => ({
      id: `layout-${l.id}`,
      group: "Layouts",
      title: `Layout ${l.short}: ${l.label}`,
      subtitle: l.desc,
      onSelect: () => onSelectLayout(l.id),
    }));

    const actionItems: CommandItem[] = [
      {
        id: "act-add-url",
        group: "Actions",
        title: "Add Download URL",
        subtitle: "Jump to Downloader and focus URL input",
        onSelect: onAddUrl,
      },
      {
        id: "act-pick-videos",
        group: "Actions",
        title: "Pick Videos for Batch Queue",
        subtitle: "Open native file dialog and enqueue blur jobs",
        onSelect: onPickVideos,
      },
      {
        id: "act-ui-settings",
        group: "Actions",
        title: "Open UI Settings",
        subtitle: "Layout, motion preset, startup animation, font scale, panels",
        hint: "Ctrl+,",
        onSelect: onOpenUiSettings,
      },
      {
        id: "act-hub-settings",
        group: "Actions",
        title: "Open Hub System Settings",
        subtitle: "Close-to-tray, startup with Windows, theme, updater",
        onSelect: onOpenHubSettings,
      },
      {
        id: "act-replay",
        group: "Actions",
        title: "Replay Startup Animation",
        subtitle: "Re-run staggered shell intro reveal",
        onSelect: onReplayStartup,
      },
      {
        id: "act-drawer",
        group: "Actions",
        title: "Toggle Render Queue Drawer",
        subtitle: "Show or hide batch queue panel (Layout A / B)",
        hint: "Ctrl+J",
        onSelect: onToggleQueueDrawer,
      },
      {
        id: "act-lang",
        group: "Actions",
        title: `Switch Language (${lang === "th" ? "EN" : "TH"})`,
        subtitle: "Toggle interface language between Thai and English",
        onSelect: onToggleLang,
      },
    ];

    return [...moduleItems, ...dlItems, ...layoutItems, ...actionItems];
  }, [
    lang,
    onAddUrl,
    onOpenHubSettings,
    onOpenUiSettings,
    onPickVideos,
    onReplayStartup,
    onSelectDlView,
    onSelectLayout,
    onSelectTab,
    onToggleLang,
    onToggleQueueDrawer,
  ]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return items;
    return items.filter(
      (item) =>
        item.title.toLowerCase().includes(q) ||
        item.subtitle.toLowerCase().includes(q) ||
        item.group.toLowerCase().includes(q)
    );
  }, [items, query]);

  useEffect(() => {
    if (open) {
      setQuery("");
      setSelectedIndex(0);
      const id = window.setTimeout(() => inputRef.current?.focus(), 10);
      return () => window.clearTimeout(id);
    }
  }, [open]);

  useEffect(() => {
    setSelectedIndex(0);
  }, [query]);

  if (!open) return null;

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelectedIndex((prev) => (filtered.length ? (prev + 1) % filtered.length : 0));
      return;
    }
    if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelectedIndex((prev) =>
        filtered.length ? (prev - 1 + filtered.length) % filtered.length : 0
      );
      return;
    }
    if (e.key === "Enter" && filtered[selectedIndex]) {
      e.preventDefault();
      filtered[selectedIndex].onSelect();
      onClose();
    }
  };

  const renderIcon = (group: CommandItem["group"], id: string) => {
    if (group === "Layouts") return <LayoutGrid className="h-3.5 w-3.5 text-[#E5384F]" strokeWidth={1.75} />;
    if (id === "dl-q") return <ListOrdered className="h-3.5 w-3.5 text-[#A8A8B6]" strokeWidth={1.75} />;
    if (id === "dl-h") return <Clock className="h-3.5 w-3.5 text-[#A8A8B6]" strokeWidth={1.75} />;
    if (id === "dl-dl" || id === "act-add-url") return <Download className="h-3.5 w-3.5 text-[#E5384F]" strokeWidth={1.75} />;
    if (id === "act-pick-videos") return <Plus className="h-3.5 w-3.5 text-[#E5384F]" strokeWidth={1.75} />;
    if (id === "act-ui-settings" || id === "act-hub-settings") return <Settings className="h-3.5 w-3.5 text-[#E5384F]" strokeWidth={1.75} />;
    if (id === "act-replay") return <Play className="h-3.5 w-3.5 text-[#E5384F]" strokeWidth={1.75} />;
    if (id === "act-drawer") return <Layers className="h-3.5 w-3.5 text-[#A8A8B6]" strokeWidth={1.75} />;
    if (id === "act-lang") return <Globe className="h-3.5 w-3.5 text-[#A8A8B6]" strokeWidth={1.75} />;
    return <SlidersHorizontal className="h-3.5 w-3.5 text-[#A8A8B6]" strokeWidth={1.75} />;
  };

  const groups: CommandItem["group"][] = ["Modules", "Downloader", "Layouts", "Actions"];

  return (
    <div
      className="fixed inset-0 z-[70] flex items-start justify-center bg-[#0B0B0D]/75 px-4 pt-[14vh] backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
      aria-label="Command palette"
      onClick={onClose}
    >
      <div
        className="x1t-modal-in w-full max-w-[580px] overflow-hidden rounded-[14px] border border-[var(--border-strong)] bg-[var(--panel)]"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={handleKeyDown}
      >
        <div className="flex items-center gap-2.5 border-b border-[var(--border)] px-3.5 py-2.5">
          <Search className="h-4 w-4 shrink-0 text-[var(--muted)]" strokeWidth={1.75} />
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Jump to module, downloader view, layout, or action..."
            className="x1t-t-sm w-full bg-transparent text-[var(--text)] placeholder-[var(--muted)] outline-none"
          />
          <kbd className="shrink-0 rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--text2)]">
            Esc
          </kbd>
        </div>

        <div className="x1t-scroll max-h-[390px] overflow-y-auto p-1.5">
          {filtered.length === 0 ? (
            <div className="x1t-t-sm px-3 py-8 text-center text-[var(--muted)]">
              No matching commands for &ldquo;{query}&rdquo;
            </div>
          ) : (
            groups.map((group) => {
              const groupItems = filtered.filter((item) => item.group === group);
              if (groupItems.length === 0) return null;
              return (
                <div key={group} className="mb-1.5 last:mb-0">
                  <div className="x1t-t-xs px-2.5 py-1 font-medium text-[var(--muted)]">
                    {group}
                  </div>
                  {groupItems.map((item) => {
                    const flatIdx = filtered.indexOf(item);
                    const active = flatIdx === selectedIndex;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        onMouseEnter={() => setSelectedIndex(flatIdx)}
                        onClick={() => {
                          item.onSelect();
                          onClose();
                        }}
                        className={[
                          "x1t-t-surface flex w-full items-center justify-between gap-3 rounded-[9px] border px-2.5 py-2 text-left",
                          active
                            ? "border-[#E5384F]/40 bg-[rgba(229,56,79,0.14)] text-[var(--text)]"
                            : "border-transparent text-[var(--text2)] hover:bg-white/[0.04]",
                        ].join(" ")}
                      >
                        <div className="flex min-w-0 items-center gap-2.5">
                          <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-[7px] border border-[var(--border)] bg-[var(--raised)]">
                            {renderIcon(item.group, item.id)}
                          </span>
                          <div className="min-w-0">
                            <div className="x1t-t-sm truncate font-medium text-[var(--text)]">
                              {item.title}
                            </div>
                            <div className="x1t-t-xs truncate text-[var(--muted)]">
                              {item.subtitle}
                            </div>
                          </div>
                        </div>
                        <div className="flex shrink-0 items-center gap-2">
                          {item.hint ? (
                            <span className="x1t-num x1t-t-xs rounded-[6px] border border-[var(--border)] bg-[var(--raised)] px-1.5 py-0.5 text-[var(--text2)]">
                              {item.hint}
                            </span>
                          ) : null}
                          {active ? (
                            <ArrowRight className="h-3.5 w-3.5 text-[#E5384F]" strokeWidth={1.75} />
                          ) : null}
                        </div>
                      </button>
                    );
                  })}
                </div>
              );
            })
          )}
        </div>

        <div className="x1t-t-xs flex items-center justify-between border-t border-[var(--border)] bg-[var(--surface)] px-3.5 py-2 text-[var(--muted)]">
          <span>Use Arrow keys to navigate, Enter to run</span>
          <span className="x1t-num">{filtered.length} commands</span>
        </div>
      </div>
    </div>
  );
}
