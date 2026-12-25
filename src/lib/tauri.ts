export type HazeMode = "direct" | "nvenc" | "cpu-2pass";

type DragDropPayload = { type: string; paths?: string[] };

export interface TauriWindowHandle {
  minimize: () => Promise<void>;
  toggleMaximize: () => Promise<void>;
  isMaximized: () => Promise<boolean>;
  close: () => Promise<void>;
  startDragging: () => Promise<void>;
  onResized: (handler: () => void) => Promise<() => void>;
}

type TauriGlobal = {
  core: { invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T> };
  event?: {
    listen: <T = DragDropPayload>(
      event: string,
      handler: (event: { payload: T }) => void
    ) => Promise<() => void>;
  };
  webview?: {
    getCurrentWebview: () => {
      onDragDropEvent: (
        handler: (event: { payload: DragDropPayload }) => void
      ) => Promise<() => void>;
    };
  };
  window?: {
    getCurrentWindow: () => TauriWindowHandle;
  };
};

export function getTauri(): TauriGlobal | null {
  if (typeof window === "undefined") return null;
  return (window as unknown as { __TAURI__?: TauriGlobal }).__TAURI__ ?? null;
}

export function getCurrentWindow(): TauriWindowHandle | null {
  return getTauri()?.window?.getCurrentWindow() ?? null;
}

export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const t = getTauri();
  if (!t) throw new Error("Tauri runtime unavailable");
  return t.core.invoke<T>(cmd, args);
}

export async function listen<T = unknown>(
  event: string,
  handler: (payload: T) => void
): Promise<() => void> {
  const t = getTauri();
  if (!t?.event?.listen) return () => {};
  return t.event.listen<T>(event, (ev) => handler(ev.payload));
}

export type CompressFormat = "mp4H264" | "mp4Av1" | "webmAv1" | "gif";
export type QualityMode = "fastGpu" | "extraQuality2Pass";
export type CompressPriority = "auto" | "smoothMotion" | "sharpPicture";

export interface TargetCompressRequest {
  inputPath: string;
  outputPath: string | null;
  targetSizeMb: number;
  format: CompressFormat;
  qualityMode: QualityMode;
  priority: CompressPriority;
  muteAudio: boolean;
  skipStartSec: number | null;
  skipEndSec: number | null;
  autoDownscale: boolean;
  copyToClipboard: boolean;
  maxRetries: number | null;
}

export interface CompressPlan {
  effectiveDurationSec: number;
  videoBitrateKbps: number;
  audioBitrateKbps: number;
  targetHeight: number | null;
  targetFps: number | null;
  encoder: string;
  estimatedSizeMb: number;
  warning: string | null;
}

export interface CompressFileSummary {
  path: string;
  name: string;
  sizeBytes: number;
  durationSec: number;
  width: number;
  height: number;
  fps: number;
  hasAudio: boolean;
}

export async function previewCompressPlan(req: TargetCompressRequest): Promise<CompressPlan> {
  return invoke<CompressPlan>("preview_compress_plan", { req });
}

export async function enqueueTargetCompress(req: TargetCompressRequest): Promise<string> {
  return invoke<string>("enqueue_target_compress", { req });
}

export async function copyFileToClipboard(path: string): Promise<void> {
  return invoke<void>("copy_file_to_clipboard", { path });
}

export async function probeCompressFiles(paths: string[]): Promise<CompressFileSummary[]> {
  return invoke<CompressFileSummary[]>("probe_compress_files", { paths });
}

export async function revealFileInExplorer(path: string): Promise<void> {
  return invoke<void>("reveal_file_in_explorer", { path });
}
