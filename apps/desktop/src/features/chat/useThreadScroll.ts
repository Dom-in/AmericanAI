/**
 * Scrolling of a conversation: it opens at the end, follows new messages while the owner is
 * at the end, and stays where it was when older messages are added above.
 */
import { useCallback, useLayoutEffect, useRef, useState, type RefObject } from "react";

/** This close to the end counts as being there. */
const NEAR_END = 80;

/** `follow` false: opened in the middle, so it never moves to the end by itself. */
export function useThreadScroll(firstKey: string | undefined, contentKey: unknown, follow = true) {
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const [away, setAway] = useState(false);
  /** The first message in view, and where it stands. Changes above it must not move it. */
  const anchor = useRef<{ key: string; top: number } | null>(null);

  const toEnd = useCallback((smooth = false) => {
    const el = scroller.current;
    if (!el) return;
    stick.current = true;
    setAway(false);
    // Only a short way is glided. Rows far off screen get their real height as they come into
    // view, which would leave a long glide short of the end.
    const near = el.scrollHeight - el.scrollTop - el.clientHeight < 1.5 * el.clientHeight;
    el.scrollTo({ top: el.scrollHeight, behavior: smooth && near && !window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "smooth" : "instant" });
  }, []);

  const remember = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    const rows = el.querySelectorAll<HTMLElement>("[data-key]");
    const edge = el.getBoundingClientRect().top;
    let from = 0;
    let to = rows.length;
    while (from < to) {
      const mid = (from + to) >> 1;
      if (rows[mid]!.getBoundingClientRect().bottom <= edge) from = mid + 1;
      else to = mid;
    }
    const row = rows[from];
    anchor.current = row ? { key: row.dataset.key!, top: row.getBoundingClientRect().top - edge } : null;
  }, []);

  /** At the end: stay there. Elsewhere: keep the message in view where it was. */
  const hold = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    if (follow && stick.current) {
      el.scrollTop = el.scrollHeight;
      return;
    }
    const row = anchor.current && el.querySelector<HTMLElement>(`[data-key="${CSS.escape(anchor.current.key)}"]`);
    if (!row) return;
    const moved = row.getBoundingClientRect().top - el.getBoundingClientRect().top - anchor.current!.top;
    if (Math.abs(moved) >= 1) el.scrollTop += moved;
  }, [follow]);

  const onScroll = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < NEAR_END;
    setAway(!stick.current);
    remember();
  }, [remember]);

  useLayoutEffect(() => {
    hold();
    // What was the end may be the middle now.
    if (follow) remember();
    else onScroll();
  }, [firstKey, contentKey, follow, hold, remember, onScroll]);

  // Late changes of height: Markdown arriving, a card unfolding, the message box getting
  // taller, and rows above that get their real height when they are first drawn.
  useLayoutEffect(() => {
    const el = scroller.current;
    const inner = content.current;
    if (!el || !inner || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(hold);
    observer.observe(inner);
    observer.observe(el);
    return () => observer.disconnect();
  }, [hold]);

  return { scroller: scroller as RefObject<HTMLDivElement>, content: content as RefObject<HTMLDivElement>, away, atEnd: !away, onScroll, toEnd };
}
