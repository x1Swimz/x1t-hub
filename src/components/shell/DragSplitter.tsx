"use client";

import { useCallback, useEffect, useRef, useState } from "react";

interface DragSplitterProps {
  orientation: "vertical" | "horizontal";
  /** +1 means dragging right/down increases value; -1 means left/up increases value */
  direction?: 1 | -1;
  value: number;
  min: number;
  max: number;
  step?: number;
  label: string;
  onChange: (next: number) => void;
  onDraggingChange?: (dragging: boolean) => void;
  className?: string;
}

export function DragSplitter({
  orientation,
  direction = 1,
  value,
  min,
  max,
  step = 1,
  label,
  onChange,
  onDraggingChange,
  className = "",
}: DragSplitterProps) {
  const [dragging, setDragging] = useState(false);
  const startPosRef = useRef(0);
  const startValRef = useRef(value);
  const cleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => {
      cleanupRef.current?.();
    };
  }, []);

  const handlePointerDown = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      e.preventDefault();
      const isVertical = orientation === "vertical";
      startPosRef.current = isVertical ? e.clientX : e.clientY;
      startValRef.current = value;

      const prevSelect = document.body.style.userSelect;
      const prevCursor = document.body.style.cursor;
      document.body.style.userSelect = "none";
      document.body.style.cursor = isVertical ? "col-resize" : "row-resize";

      setDragging(true);
      onDraggingChange?.(true);

      const handleMove = (moveEvent: PointerEvent) => {
        const currentPos = isVertical ? moveEvent.clientX : moveEvent.clientY;
        const delta = (currentPos - startPosRef.current) * direction;
        const raw = startValRef.current + delta;
        const clamped = Math.min(max, Math.max(min, raw));
        const snapped = Math.round(clamped / step) * step;
        onChange(snapped);
      };

      const finish = () => {
        window.removeEventListener("pointermove", handleMove);
        window.removeEventListener("pointerup", finish);
        window.removeEventListener("pointercancel", finish);
        document.body.style.userSelect = prevSelect;
        document.body.style.cursor = prevCursor;
        setDragging(false);
        onDraggingChange?.(false);
        cleanupRef.current = null;
      };

      cleanupRef.current = finish;
      window.addEventListener("pointermove", handleMove);
      window.addEventListener("pointerup", finish);
      window.addEventListener("pointercancel", finish);
    },
    [direction, max, min, onChange, onDraggingChange, orientation, step, value]
  );

  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLDivElement>) => {
      const isVertical = orientation === "vertical";
      const decKey = isVertical ? "ArrowLeft" : "ArrowUp";
      const incKey = isVertical ? "ArrowRight" : "ArrowDown";
      const nudge = 12;
      if (e.key === decKey) {
        e.preventDefault();
        onChange(Math.min(max, Math.max(min, value - nudge * direction)));
      } else if (e.key === incKey) {
        e.preventDefault();
        onChange(Math.min(max, Math.max(min, value + nudge * direction)));
      }
    },
    [direction, max, min, onChange, orientation, value]
  );

  const isVertical = orientation === "vertical";

  return (
    <div
      role="separator"
      tabIndex={0}
      aria-orientation={isVertical ? "vertical" : "horizontal"}
      aria-label={label}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={Math.round(value)}
      onPointerDown={handlePointerDown}
      onKeyDown={handleKeyDown}
      title={`${label} (drag to resize)`}
      className={[
        "group relative z-20 flex shrink-0 touch-none items-center justify-center outline-none",
        isVertical ? "w-[7px] cursor-col-resize" : "h-[7px] w-full cursor-row-resize",
        className,
      ].join(" ")}
    >
      <div
        className={[
          "x1t-splitter-line rounded-full",
          isVertical ? "h-full w-px" : "h-px w-full",
          dragging
            ? "bg-[#E5384F]"
            : "bg-[var(--border)] group-hover:bg-[#E5384F]/85 group-focus-visible:bg-[#E5384F]",
        ].join(" ")}
      />
      <div
        className={[
          "x1t-splitter-line pointer-events-none absolute rounded-full bg-[#E5384F]",
          isVertical ? "h-10 w-[3px]" : "h-[3px] w-10",
          dragging ? "opacity-100" : "opacity-0 group-hover:opacity-90",
        ].join(" ")}
      />
    </div>
  );
}
