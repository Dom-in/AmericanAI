/**
 * Windowing for long lists and tables without a dependency. Only the rows near the viewport are
 * rendered; gaps of the estimated height stand in for the rest so the scrollbar stays honest.
 * The row that holds keyboard focus is always rendered, so focus is not lost when it scrolls away.
 *
 * `content-visibility` cannot be used for tables: containment does not apply to table rows or
 * row groups, so the browser would still lay out every row.
 */
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type FocusEvent } from "react";

export interface WindowInput {
  count: number;
  /** Estimated or measured height of one row, in px. */
  rowHeight: number;
  /** Distance from the top of the list to the top of the viewport, in px. Negative while the list starts below the viewport top. */
  scrollOffset: number;
  /** Height of the visible area, in px. Zero or less means "not measured": every row is rendered. */
  viewportHeight: number;
  /** Rows rendered beyond each edge of the viewport. */
  overscan: number;
  /** Index of the row holding focus, kept rendered even when it is off screen. */
  focusIndex: number | null;
}

export type Slot = { kind: "row"; index: number } | { kind: "gap"; key: string; size: number };

export interface WindowResult {
  /** First rendered row of the contiguous window. */
  start: number;
  /** One past the last rendered row of the contiguous window. */
  end: number;
  /** What to render, in order: rows and the gaps between them. Gaps of zero size are left out. */
  slots: Slot[];
}

const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));

function rows(from: number, to: number): Slot[] {
  const out: Slot[] = [];
  for (let i = from; i < to; i++) out.push({ kind: "row", index: i });
  return out;
}

/** Which rows to render for a scroll position. Pure, so the index maths can be tested. */
export function computeWindow({ count, rowHeight, scrollOffset, viewportHeight, overscan, focusIndex }: WindowInput): WindowResult {
  if (count <= 0) return { start: 0, end: 0, slots: [] };
  if (!(viewportHeight > 0)) return { start: 0, end: count, slots: rows(0, count) };
  const h = Math.max(1, rowHeight);
  const pad = Math.max(0, Math.floor(overscan));
  const first = Math.floor(Math.max(0, scrollOffset) / h);
  const last = Math.max(first, Math.ceil((scrollOffset + viewportHeight) / h));
  const start = clamp(first - pad, 0, count);
  const end = clamp(last + pad, start, count);

  const slots: Slot[] = [];
  const gap = (key: string, n: number) => {
    if (n > 0) slots.push({ kind: "gap", key, size: n * h });
  };
  const focus = focusIndex != null && Number.isInteger(focusIndex) && focusIndex >= 0 && focusIndex < count ? focusIndex : null;

  if (focus != null && focus < start) {
    gap("gap-top", focus);
    slots.push({ kind: "row", index: focus });
    gap("gap-mid", start - focus - 1);
    slots.push(...rows(start, end));
    gap("gap-bottom", count - end);
  } else if (focus != null && focus >= end) {
    gap("gap-top", start);
    slots.push(...rows(start, end));
    gap("gap-mid", focus - end);
    slots.push({ kind: "row", index: focus });
    gap("gap-bottom", count - focus - 1);
  } else {
    gap("gap-top", start);
    slots.push(...rows(start, end));
    gap("gap-bottom", count - end);
  }
  return { start, end, slots };
}

/** The nearest ancestor that actually scrolls vertically, or the document. */
function scrollParent(el: HTMLElement): HTMLElement {
  for (let p = el.parentElement; p; p = p.parentElement) {
    const { overflowY } = getComputedStyle(p);
    if ((overflowY === "auto" || overflowY === "scroll") && p.scrollHeight > p.clientHeight + 1) return p;
  }
  return (document.scrollingElement as HTMLElement | null) ?? document.documentElement;
}

export interface WindowedListOptions {
  count: number;
  /** First guess at a row's height; replaced by the average of the rendered rows once measured. */
  estimatedRowHeight: number;
  overscan?: number;
  /** Lists this short are rendered whole. */
  threshold?: number;
}

/**
 * Attach `ref` to the element whose children are the rows (a `tbody` or list), give each row
 * `data-index={index}`, spread `focusProps` on the same element, and render `slots` in order.
 */
export function useWindowedList<E extends HTMLElement = HTMLTableSectionElement>({ count, estimatedRowHeight, overscan = 8, threshold = 100 }: WindowedListOptions) {
  const enabled = count > threshold;
  const ref = useRef<E | null>(null);
  const [rowHeight, setRowHeight] = useState(estimatedRowHeight);
  const [offset, setOffset] = useState(0);
  const [viewport, setViewport] = useState(() => (typeof window === "undefined" ? 0 : window.innerHeight));
  const [focusIndex, setFocusIndex] = useState<number | null>(null);

  // Follow the scroll container. State is quantised to whole rows so a scroll frame that does not
  // change the window does not re-render.
  useEffect(() => {
    const el = ref.current;
    if (!enabled || !el) return;
    const scroller = scrollParent(el);
    const isDoc = scroller === document.scrollingElement || scroller === document.documentElement;
    const target: HTMLElement | Window = isDoc ? window : scroller;
    let frame = 0;
    const measure = () => {
      frame = 0;
      const h = Math.max(1, rowHeight);
      const top = isDoc ? 0 : scroller.getBoundingClientRect().top;
      const height = isDoc ? window.innerHeight : scroller.clientHeight;
      setOffset(Math.floor((top - el.getBoundingClientRect().top) / h) * h);
      setViewport(Math.ceil(height / h) * h);
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(measure);
    };
    measure();
    target.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", schedule);
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(schedule);
    observer?.observe(scroller);
    return () => {
      if (frame) cancelAnimationFrame(frame);
      target.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
      observer?.disconnect();
    };
  }, [enabled, rowHeight]);

  const win = enabled ? computeWindow({ count, rowHeight, scrollOffset: offset, viewportHeight: viewport, overscan, focusIndex }) : { start: 0, end: count, slots: rows(0, count) };

  // Rows differ in height (a second line of detail, wrapping); use the average of what is on screen.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!enabled || !el) return;
    let total = 0;
    let n = 0;
    for (const child of Array.from(el.children)) {
      if (!(child instanceof HTMLElement) || child.dataset.index == null) continue;
      total += child.offsetHeight;
      n++;
    }
    if (n === 0 || total === 0) return;
    const avg = total / n;
    if (Math.abs(avg - rowHeight) > 1) setRowHeight(avg);
  }, [enabled, rowHeight, win.start, win.end]);

  const onFocus = useCallback((e: FocusEvent<E>) => {
    const row = (e.target as HTMLElement).closest<HTMLElement>("[data-index]");
    const index = row ? Number(row.dataset.index) : NaN;
    if (Number.isInteger(index)) setFocusIndex(index);
  }, []);
  const onBlur = useCallback((e: FocusEvent<E>) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setFocusIndex(null);
  }, []);

  return { ref, slots: win.slots, focusProps: { onFocus, onBlur } };
}
