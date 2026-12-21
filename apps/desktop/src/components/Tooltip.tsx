/**
 * A styled tooltip in place of the native `title`: it appears after --delay-tooltip on hover and
 * at once on keyboard focus, shows the shortcut, stays while the pointer is on it, and Esc
 * dismisses it (WCAG 1.4.13).
 *
 * It repeats the control's accessible name for sighted users, so it is hidden from assistive
 * technology: the control must carry its own `aria-label` (IconButton and the rail do).
 */
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Kbd, cx } from "./ui";

export type TooltipSide = "top" | "right" | "bottom";

interface Position {
  top: number;
  left: number;
}

type Rect = Pick<DOMRect, "top" | "left" | "right" | "bottom" | "width" | "height">;
type Size = { width: number; height: number };

/** Where the tooltip goes for an anchor rectangle, kept inside the window. Pure, unit tested. */
export function tooltipPosition(anchor: Rect, tip: Size, side: TooltipSide, viewport: Size, gap = 6): Position {
  let top: number;
  let left: number;
  if (side === "right") {
    top = anchor.top + anchor.height / 2 - tip.height / 2;
    left = anchor.right + gap;
  } else {
    left = anchor.left + anchor.width / 2 - tip.width / 2;
    top = side === "top" ? anchor.top - tip.height - gap : anchor.bottom + gap;
    // No room on the chosen side: use the other one.
    if (side === "bottom" && top + tip.height > viewport.height) top = anchor.top - tip.height - gap;
    if (side === "top" && top < 0) top = anchor.bottom + gap;
  }
  const margin = 4;
  return {
    top: Math.round(Math.min(Math.max(margin, top), viewport.height - tip.height - margin)),
    left: Math.round(Math.min(Math.max(margin, left), viewport.width - tip.width - margin)),
  };
}

function tooltipDelay(): number {
  const raw = getComputedStyle(document.documentElement).getPropertyValue("--delay-tooltip");
  const ms = Number.parseFloat(raw);
  return Number.isFinite(ms) ? ms : 400;
}

interface TooltipProps {
  /** Empty: no tooltip. */
  content: string;
  /** e.g. "Ctrl+K"; shown as keys after the text. */
  shortcut?: string;
  side?: TooltipSide;
  children: ReactNode;
  className?: string;
}

export function Tooltip({ content, shortcut, side = "bottom", children, className }: TooltipProps) {
  const anchorRef = useRef<HTMLSpanElement>(null);
  const tipRef = useRef<HTMLSpanElement>(null);
  const timer = useRef<number | undefined>(undefined);
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<Position | null>(null);

  const clear = () => window.clearTimeout(timer.current);
  const show = (delay: number) => {
    clear();
    if (delay <= 0) setOpen(true);
    else timer.current = window.setTimeout(() => setOpen(true), delay);
  };
  const hide = () => {
    clear();
    setOpen(false);
    setPos(null);
  };
  useEffect(() => clear, []);

  useLayoutEffect(() => {
    if (!open) return;
    const anchor = anchorRef.current?.getBoundingClientRect();
    const tip = tipRef.current?.getBoundingClientRect();
    if (anchor && tip) setPos(tooltipPosition(anchor, tip, side, { width: window.innerWidth, height: window.innerHeight }));
  }, [open, side, content]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open]);

  return (
    <span
      ref={anchorRef}
      className={cx("tooltip-anchor", className)}
      onPointerEnter={(e) => e.pointerType === "mouse" && show(tooltipDelay())}
      onPointerLeave={hide}
      onFocus={(e) => (e.target as HTMLElement).matches(":focus-visible") && show(0)}
      onBlur={hide}
      onPointerDown={hide}
    >
      {children}
      {open && content && (
        <span ref={tipRef} className={cx("tooltip", pos && "is-placed")} aria-hidden style={pos ? { top: pos.top, left: pos.left } : undefined}>
          <span>{content}</span>
          {shortcut && <Kbd>{shortcut}</Kbd>}
        </span>
      )}
    </span>
  );
}
