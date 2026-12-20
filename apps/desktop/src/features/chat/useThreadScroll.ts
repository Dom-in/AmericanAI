/**
 * Scrolling of a conversation: it opens at the end, follows new messages while the owner is
 * at the end, and stays where it was when older messages are added above.
 */
import { useCallback, useLayoutEffect, useRef, useState, type RefObject } from "react";

/** This close to the end counts as being there. */
const NEAR_END = 80;

export function useThreadScroll(firstKey: string | undefined, contentKey: unknown) {
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const [away, setAway] = useState(false);
  /** The oldest message before an update, and where it stood. */
  const anchor = useRef<{ key: string; top: number } | null>(null);

  const toEnd = useCallback((smooth = false) => {
    const el = scroller.current;
    if (!el) return;
    stick.current = true;
    setAway(false);
    el.scrollTo({ top: el.scrollHeight, behavior: smooth && !window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "smooth" : "instant" });
  }, []);

  const remember = useCallback(() => {
    const el = scroller.current;
    const row = firstKey && el?.querySelector<HTMLElement>(`[data-key="${CSS.escape(firstKey)}"]`);
    anchor.current = el && row ? { key: firstKey, top: row.getBoundingClientRect().top - el.getBoundingClientRect().top } : null;
  }, [firstKey]);

  const onScroll = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < NEAR_END;
    setAway(!stick.current);
    remember();
  }, [remember]);

  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    if (stick.current) {
      el.scrollTop = el.scrollHeight;
    } else if (anchor.current && anchor.current.key !== firstKey) {
      const row = el.querySelector<HTMLElement>(`[data-key="${CSS.escape(anchor.current.key)}"]`);
      if (row) el.scrollTop += row.getBoundingClientRect().top - el.getBoundingClientRect().top - anchor.current.top;
    }
    remember();
  }, [firstKey, contentKey, remember]);

  // Late growth (Markdown arriving, a card unfolding, the message box getting taller) keeps the end in view.
  useLayoutEffect(() => {
    const el = scroller.current;
    const inner = content.current;
    if (!el || !inner || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      if (stick.current) el.scrollTop = el.scrollHeight;
    });
    observer.observe(inner);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  return { scroller: scroller as RefObject<HTMLDivElement>, content: content as RefObject<HTMLDivElement>, away, atEnd: !away, onScroll, toEnd };
}
