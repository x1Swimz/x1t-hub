import { useRef } from "react";
import type { PointerEvent as ReactPointerEvent } from "react";

const DRAG_THRESHOLD_PX = 5;
const INTERACTIVE = "button, a, input, select, textarea";

/**
 * Starts an OS file drag out of the webview from a pointer gesture.
 *
 * HTML5 `dragstart` is not usable here: the Tauri window keeps `dragDropEnabled: true`
 * (wry revokes the webview's OLE drop target on Windows, which is what the FPS tab needs
 * for dropped files), so the webview never emits a drag gesture we can hook. A pointer
 * press + small move is delivered regardless, and the Rust side takes over with
 * `DoDragDrop` from there.
 *
 * Pointer downs on controls inside the row are ignored so buttons keep working.
 */
export function useFileDragOut(onDragOut: () => void, enabled: boolean) {
  const origin = useRef<{ x: number; y: number } | null>(null);
  const fired = useRef(false);

  return {
    onPointerDown(event: ReactPointerEvent<HTMLElement>) {
      fired.current = false;
      origin.current = null;
      if (!enabled || event.button !== 0) return;
      if ((event.target as HTMLElement).closest(INTERACTIVE)) return;
      origin.current = { x: event.clientX, y: event.clientY };
    },
    onPointerMove(event: ReactPointerEvent<HTMLElement>) {
      const start = origin.current;
      if (!start || fired.current) return;
      const dx = event.clientX - start.x;
      const dy = event.clientY - start.y;
      if (dx * dx + dy * dy < DRAG_THRESHOLD_PX * DRAG_THRESHOLD_PX) return;
      fired.current = true;
      origin.current = null;
      onDragOut();
    },
    onPointerUp() {
      origin.current = null;
    },
    onPointerCancel() {
      origin.current = null;
      fired.current = true;
    },
  };
}
