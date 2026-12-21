/**
 * A list beside its detail: the left pane holds the list, the right pane what is selected.
 * The divider can be dragged or moved with the arrow keys, and the width is remembered per
 * `storageKey` on this computer. In a narrow window the panes stack (CSS container query).
 */
import { useCallback, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { t } from "@/lib/i18n";
import { cx } from "./ui";

const STEP = 16;

/** Keeps a stored width inside the allowed range; anything unreadable gives the default. */
export function clampWidth(value: unknown, min: number, max: number, fallback: number): number {
  const n = typeof value === "number" ? value : typeof value === "string" && value.trim() !== "" ? Number(value) : Number.NaN;
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, Math.round(n)));
}

/** The width a key press on the divider moves to, or null when the key is not one it handles. */
export function widthForKey(key: string, width: number, min: number, max: number): number | null {
  if (key === "ArrowLeft") return Math.max(min, width - STEP);
  if (key === "ArrowRight") return Math.min(max, width + STEP);
  if (key === "Home") return min;
  if (key === "End") return max;
  return null;
}

function readWidth(key: string | undefined, min: number, max: number, fallback: number): number {
  if (!key) return fallback;
  try {
    return clampWidth(window.localStorage.getItem(`aai.split.${key}`), min, max, fallback);
  } catch {
    return fallback;
  }
}

interface ResizerOptions {
  /** Remembers the width under this name. Leave out to always start at `defaultWidth`. */
  storageKey?: string;
  defaultWidth: number;
  minWidth: number;
  maxWidth: number;
}

/** The width of a column the user can resize, with what its handle needs. Draw it with ResizeHandle. */
export function useResizer({ storageKey, defaultWidth, minWidth, maxWidth }: ResizerOptions) {
  const [width, setWidth] = useState(() => readWidth(storageKey, minWidth, maxWidth, defaultWidth));
  const drag = useRef<{ x: number; width: number } | null>(null);

  const commit = useCallback(
    (next: number) => {
      setWidth(next);
      if (!storageKey) return;
      try {
        window.localStorage.setItem(`aai.split.${storageKey}`, String(next));
      } catch {
        // Not remembered; the width still applies until the window closes.
      }
    },
    [storageKey],
  );

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const next = widthForKey(e.key, width, minWidth, maxWidth);
    if (next === null) return;
    e.preventDefault();
    commit(next);
  };
  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, width };
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    setWidth(clampWidth(drag.current.width + e.clientX - drag.current.x, minWidth, maxWidth, width));
  };
  const onPointerUp = () => {
    if (!drag.current) return;
    drag.current = null;
    commit(width);
  };
  return { width, minWidth, maxWidth, handlers: { onKeyDown, onPointerDown, onPointerMove, onPointerUp, onPointerCancel: onPointerUp } };
}

/** The divider on the right edge of a resizable column: drag it, or focus it and use the arrow keys. */
export function ResizeHandle({ resizer }: { resizer: ReturnType<typeof useResizer> }) {
  return (
    <div
      className="split-divider"
      role="separator"
      aria-orientation="vertical"
      aria-label={t("ui.resizeList")}
      aria-valuenow={resizer.width}
      aria-valuemin={resizer.minWidth}
      aria-valuemax={resizer.maxWidth}
      tabIndex={0}
      {...resizer.handlers}
    />
  );
}

interface SplitViewProps {
  list: ReactNode;
  detail: ReactNode;
  /** Remembers the list width under this name. Leave out to always start at `defaultWidth`. */
  storageKey?: string;
  defaultWidth?: number;
  minWidth?: number;
  maxWidth?: number;
  /** Accessible names of the two panes. */
  listLabel: string;
  detailLabel: string;
  className?: string;
}

export function SplitView({ list, detail, storageKey, defaultWidth = 360, minWidth = 240, maxWidth = 640, listLabel, detailLabel, className }: SplitViewProps) {
  const resizer = useResizer({ storageKey, defaultWidth, minWidth, maxWidth });
  return (
    <div className={cx("split", className)} style={{ "--split-w": `${resizer.width}px` } as CSSProperties}>
      <section className="split-list" aria-label={listLabel}>
        {list}
      </section>
      <ResizeHandle resizer={resizer} />
      <section className="split-detail" aria-label={detailLabel}>
        {detail}
      </section>
    </div>
  );
}
