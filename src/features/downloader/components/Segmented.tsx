import React, { useRef } from "react";

export interface SegmentOption {
  value: string;
  label: string;
}

export interface SegmentedProps {
  label: string;
  options: SegmentOption[];
  value: string;
  onChange: (value: string) => void;
  className?: string;
  maxWidth?: number;
}

export function Segmented({
  label,
  options,
  value,
  onChange,
  className,
  maxWidth,
}: SegmentedProps) {
  const index = Math.max(
    0,
    options.findIndex((option) => option.value === value)
  );
  const buttons = useRef<Array<HTMLButtonElement | null>>([]);
  const style = {
    "--seg-count": options.length,
    "--seg-index": index,
    ...(maxWidth ? { maxWidth } : {}),
  } as React.CSSProperties;

  const move = (nextIndex: number) => {
    const next = options[nextIndex];
    if (!next) return;
    onChange(next.value);
    buttons.current[nextIndex]?.focus();
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const key = event.key;
    if (key === "ArrowRight" || key === "ArrowDown") {
      event.preventDefault();
      move((index + 1) % options.length);
    } else if (key === "ArrowLeft" || key === "ArrowUp") {
      event.preventDefault();
      move((index - 1 + options.length) % options.length);
    } else if (key === "Home") {
      event.preventDefault();
      move(0);
    } else if (key === "End") {
      event.preventDefault();
      move(options.length - 1);
    }
  };

  return (
    <div
      className={`segmented ${className || ""}`}
      role="radiogroup"
      aria-label={label}
      style={style}
      onKeyDown={handleKeyDown}
    >
      <span className="seg-thumb" aria-hidden="true" />
      {options.map((option, optionIndex) => {
        const selected = option.value === value;
        return (
          <button
            key={option.value}
            ref={(node) => {
              buttons.current[optionIndex] = node;
            }}
            type="button"
            role="radio"
            aria-checked={selected}
            tabIndex={selected ? 0 : -1}
            className="seg-opt"
            onClick={() => onChange(option.value)}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
