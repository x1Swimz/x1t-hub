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
